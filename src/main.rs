use std::env;
use std::error::Error;
use std::fs;
use zerogb::model::Model;

use zerogb::bus::Bus;
use zerogb::cartridge::Cartridge;
use zerogb::cpu::Cpu;
use zerogb::cpu::registers::Flag;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().collect();

    if args.len() != 2 {
        eprintln!("Usage: zerogb <rom_path>");
        std::process::exit(1);
    }

    let rom_path = &args[1];
    let rom_data = fs::read(rom_path)?;

    let cartridge = Cartridge::new(rom_data)?;
    let header = cartridge.header();

    println!("================================");
    println!("          ZeroGB Emulator");
    println!("================================");

    println!("\nCartridge Information");
    println!("--------------------------------");
    println!("ROM:           {}", rom_path);
    println!("Title:         {}", header.title);
    println!("Cartridge:     {:?}", header.cartridge_type);
    println!("ROM Size:      {} KB", header.rom_size / 1024);
    println!("RAM Size:      {} KB", header.ram_size / 1024);
    println!("CGB Support:   {:?}", header.cgb_support);

    println!("Stored Checksum:     {:#04X}", header.header_checksum);
    println!("Calculated Checksum: {:#04X}", header.calculated_checksum);
    println!("Loaded ROM Bytes:    {}", cartridge.rom().len());

    println!(
        "Checksum Status:     {}",
        if header.checksum_valid {
            "Valid"
        } else {
            "Invalid"
        }
    );

    let model = Model::Cgb;
    let mut cpu = Cpu::post_boot(model, header.header_checksum);
    let mut bus = Bus::new(cartridge);

    println!("\nCartridge Entry Point");
    println!("--------------------------------");

    for address in 0x0100u16..=0x0103 {
        println!("{:#06X}: {:#04X}", address, bus.read_byte(address));
    }

    println!("\nHardware Status");
    println!("--------------------------------");
    println!("Memory Bus:          Initialized");
    println!("Interrupt Enable:    {:#04X}", bus.read_byte(0xFFFF));
    println!("Interrupt Flags:     {:#04X}", bus.read_byte(0xFF0F));
    println!("Pending Interrupts:  {:#04X}", bus.pending_interrupts());
    println!("Hardware Model:      {:?}", model);
    println!("Boot ROM:            Skipped");
    println!("CPU:                 Post-boot registers initialized");

    println!("\nCPU Registers");
    println!("--------------------------------");

    println!("A:  {:#04X}", cpu.registers.a);
    println!("F:  {:#04X}", cpu.registers.f());
    println!("B:  {:#04X}", cpu.registers.b);
    println!("C:  {:#04X}", cpu.registers.c);
    println!("D:  {:#04X}", cpu.registers.d);
    println!("E:  {:#04X}", cpu.registers.e);
    println!("H:  {:#04X}", cpu.registers.h);
    println!("L:  {:#04X}", cpu.registers.l);

    println!("SP: {:#06X}", cpu.registers.sp);
    println!("PC: {:#06X}", cpu.registers.pc);
    println!("\nCPU Register Pairs");
    println!("--------------------------------");

    println!("AF: {:#06X}", cpu.registers.af());
    println!("BC: {:#06X}", cpu.registers.bc());
    println!("DE: {:#06X}", cpu.registers.de());
    println!("HL: {:#06X}", cpu.registers.hl());
    println!("\nCPU Flags");
    println!("--------------------------------");

    println!("Zero (Z):       {}", cpu.registers.flag(Flag::Zero));
    println!("Subtract (N):   {}", cpu.registers.flag(Flag::Subtract));
    println!("Half Carry (H): {}", cpu.registers.flag(Flag::HalfCarry));
    println!("Carry (C):      {}", cpu.registers.flag(Flag::Carry));
    println!("\nInstruction Execution Diagnostic");
    println!("--------------------------------");

    for _ in 0..2 {
        let address = cpu.registers.pc;
        let opcode = bus.read_byte(address);

        match cpu.step(&mut bus) {
            Ok(cycles) => {
                println!("{:#06X}: Opcode {:#04X} executed", address, opcode);

                println!("  Cycles: {}", cycles);
                println!("  Next PC: {:#06X}", cpu.registers.pc);
            }

            Err(error) => {
                println!("Execution stopped: {}", error);
                break;
            }
        }
    }

    println!("Final PC:     {:#06X}", cpu.registers.pc);
    println!("Total Cycles: {}", cpu.total_cycles());

    Ok(())
}
