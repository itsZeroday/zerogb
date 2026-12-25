use std::env;
use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;

use serde::{Deserialize, de::IgnoredAny};

use super::{Cpu, StepKind};
use crate::bus::Bus;
use crate::cartridge::Cartridge;

/// Processor and memory state from an external reference test.
#[derive(Debug, Deserialize)]
struct ReferenceState {
    a: u8,
    b: u8,
    c: u8,
    d: u8,
    e: u8,
    f: u8,
    h: u8,
    l: u8,

    pc: u16,
    sp: u16,

    ram: Vec<(u16, u8)>,
}

/// A complete single-instruction reference test.
#[derive(Debug, Deserialize)]
struct ReferenceCase {
    name: String,

    initial: ReferenceState,

    #[serde(rename = "final")]
    final_state: ReferenceState,

    cycles: Vec<IgnoredAny>,
}

fn create_reference_bus() -> Bus {
    let mut rom = vec![0; 32 * 1024];

    rom[0x014D] = 0xE7;

    let cartridge = Cartridge::new(rom).unwrap();

    let mut bus = Bus::new(cartridge);

    bus.enable_flat_test_memory();

    bus
}

fn load_reference_state(cpu: &mut Cpu, bus: &mut Bus, state: &ReferenceState) {
    // Clear memory from the previous reference case.
    bus.enable_flat_test_memory();

    // Restore the reference register values.
    cpu.registers.a = state.a;
    cpu.registers.b = state.b;
    cpu.registers.c = state.c;
    cpu.registers.d = state.d;
    cpu.registers.e = state.e;
    cpu.registers.h = state.h;
    cpu.registers.l = state.l;

    cpu.registers.set_f(state.f);

    cpu.registers.pc = state.pc;
    cpu.registers.sp = state.sp;

    // Restore the reference memory contents.
    for &(address, value) in &state.ram {
        bus.write_byte(address, value);
    }
}

fn validate_reference_case(bus: &mut Bus, case: &ReferenceCase) -> Result<(), String> {
    // A fresh CPU starts with empty execution state.
    let mut cpu = Cpu::new();

    let expected = &case.final_state;

    // The lower four bits of F must always be zero.
    if case.initial.f & 0x0F != 0 || expected.f & 0x0F != 0 {
        return Err(format!(
            "Invalid reference F values: initial={:02X}, final={:02X}",
            case.initial.f, expected.f
        ));
    }

    load_reference_state(&mut cpu, bus, &case.initial);

    // Execute exactly one instruction.
    let step = cpu
        .step_event(bus)
        .map_err(|error| format!("CPU error: {error:?}"))?;

    let mut errors = Vec::new();

    // Compare the complete register state.
    let registers = [
        ("A", u16::from(cpu.registers.a), u16::from(expected.a)),
        ("B", u16::from(cpu.registers.b), u16::from(expected.b)),
        ("C", u16::from(cpu.registers.c), u16::from(expected.c)),
        ("D", u16::from(cpu.registers.d), u16::from(expected.d)),
        ("E", u16::from(cpu.registers.e), u16::from(expected.e)),
        ("F", u16::from(cpu.registers.f()), u16::from(expected.f)),
        ("H", u16::from(cpu.registers.h), u16::from(expected.h)),
        ("L", u16::from(cpu.registers.l), u16::from(expected.l)),
        ("PC", cpu.registers.pc, expected.pc),
        ("SP", cpu.registers.sp, expected.sp),
    ];

    for (register, actual, expected_value) in registers {
        if actual != expected_value {
            errors.push(format!(
                "{register}: expected {expected_value:04X}, got {actual:04X}"
            ));
        }
    }

    // Compare all final memory values supplied by the fixture.
    for &(address, expected_value) in &expected.ram {
        let actual = bus.read_byte(address);

        if actual != expected_value {
            errors.push(format!(
                "Memory {address:04X}: expected {expected_value:02X}, got {actual:02X}"
            ));
        }
    }

    // Reference timing is expressed in machine cycles.
    let expected_cycles = case.cycles.len() as u32 * 4;

    if step.cycles != expected_cycles {
        errors.push(format!(
            "Cycles: expected {expected_cycles}, got {}",
            step.cycles
        ));
    }

    if cpu.total_cycles() != u64::from(expected_cycles) {
        errors.push(format!(
            "Total cycles: expected {expected_cycles}, got {}",
            cpu.total_cycles()
        ));
    }

    if step.kind != StepKind::Instruction {
        errors.push(format!("Unexpected CPU step kind: {:?}", step.kind));
    }

    // Verify independent hardware clock synchronization.
    let clock = bus.clock();

    if clock.total_cpu_t_cycles() != u64::from(expected_cycles) {
        errors.push(format!(
            "Hardware CPU cycles: expected {expected_cycles}, got {}",
            clock.total_cpu_t_cycles()
        ));
    }

    let expected_machine_cycles = case.cycles.len() as u64;

    if clock.total_machine_cycles() != expected_machine_cycles {
        errors.push(format!(
            "Hardware machine cycles: expected {expected_machine_cycles}, got {}",
            clock.total_machine_cycles()
        ));
    }

    // Reference tests currently execute at normal CPU speed.
    if clock.total_dots() != u64::from(expected_cycles) {
        errors.push(format!(
            "Hardware dots: expected {expected_cycles}, got {}",
            clock.total_dots()
        ));
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Returns the opcodes included in isolated reference validation.
fn reference_opcodes() -> Vec<String> {
    let mut opcodes = Vec::with_capacity(495);

    for opcode in 0u8..=u8::MAX {
        match opcode {
            // CPU control instructions deferred for this pass.
            0x10 | 0x76 | 0xD9 | 0xF3 | 0xFB => continue,

            // CB prefix is represented by extended opcode files.
            0xCB => continue,

            // Undefined primary opcodes.
            0xD3 | 0xDB | 0xDD | 0xE3 | 0xE4 | 0xEB | 0xEC | 0xED | 0xF4 | 0xFC | 0xFD => continue,

            _ => {
                opcodes.push(format!("{opcode:02x}"));
            }
        }
    }

    // All extended instructions.
    for opcode in 0u8..=u8::MAX {
        opcodes.push(format!("cb{opcode:02x}"));
    }

    opcodes
}

fn selected_reference_opcodes() -> Vec<String> {
    let available = reference_opcodes();

    assert_eq!(available.len(), 495);

    match env::var("SM83_OPCODES") {
        Ok(selection) => {
            let mut selected: Vec<String> = selection
                .split(',')
                .map(|opcode| opcode.trim().to_ascii_lowercase().replace(' ', ""))
                .collect();

            for opcode in &selected {
                assert!(
                    available.contains(opcode),
                    "Unsupported reference selection: {opcode}"
                );
            }

            selected.sort();
            selected.dedup();

            selected
        }

        Err(_) => available,
    }
}

#[test]
#[ignore = "requires the external SM83 reference test suite"]
fn sm83_reference_validation() {
    let root = PathBuf::from(
        env::var_os("SM83_REFERENCE_DIR")
            .expect("Set SM83_REFERENCE_DIR to the reference v1 directory"),
    );

    assert!(
        root.is_dir(),
        "Reference directory not found: {}",
        root.display()
    );

    let case_limit = env::var("SM83_CASE_LIMIT").map_or(1000, |value| {
        value
            .parse::<usize>()
            .expect("SM83_CASE_LIMIT must be an integer")
    });

    assert!(
        (1..=1000).contains(&case_limit),
        "SM83_CASE_LIMIT must be between 1 and 1000"
    );

    let opcodes = selected_reference_opcodes();

    assert!(!opcodes.is_empty());

    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut failed_opcodes = 0usize;

    let mut bus = create_reference_bus();

    println!("SM83 independent reference validation");
    println!("Reference directory: {}", root.display());
    println!("Opcode files: {}", opcodes.len());
    println!("Cases per opcode: {case_limit}");
    println!();

    for opcode in &opcodes {
        // Primary file names: 00.json, 01.json, etc.
        // Extended file names: cb 00.json, cb 01.json, etc.
        let filename = match opcode.strip_prefix("cb") {
            Some(suffix) => format!("cb {suffix}.json"),

            None => format!("{opcode}.json"),
        };

        let path = root.join(filename);

        let file = File::open(&path)
            .unwrap_or_else(|error| panic!("Failed to open {}: {error}", path.display()));

        let reader = BufReader::new(file);

        let cases: Vec<ReferenceCase> = serde_json::from_reader(reader)
            .unwrap_or_else(|error| panic!("Failed to parse {}: {error}", path.display()));

        assert_eq!(
            cases.len(),
            1000,
            "Unexpected case count in {}",
            path.display()
        );

        let mut opcode_failures = 0usize;

        for case in cases.iter().take(case_limit) {
            match validate_reference_case(&mut bus, case) {
                Ok(()) => {
                    passed += 1;
                }

                Err(error) => {
                    failed += 1;
                    opcode_failures += 1;

                    // Limit detailed messages to prevent
                    // flooding the terminal with output.
                    if failed <= 20 {
                        println!("FAIL {}: {}", case.name, error);
                    }
                }
            }
        }

        if opcode_failures > 0 {
            failed_opcodes += 1;

            println!("Opcode {opcode}: {opcode_failures}/{case_limit} failed");
        }
    }

    println!();
    println!("Reference validation summary");
    println!("----------------------------");
    println!("Opcode files tested: {}", opcodes.len());
    println!("Total cases:         {}", passed + failed);
    println!("Passed:              {passed}");
    println!("Failed:              {failed}");
    println!("Failed opcodes:      {failed_opcodes}");

    assert_eq!(passed + failed, opcodes.len() * case_limit);

    assert_eq!(failed, 0, "Independent SM83 reference validation failed");
}
