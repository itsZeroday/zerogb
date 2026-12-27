use std::env;
use std::error::Error;
use std::fs;

use zerogb::cartridge::Cartridge;
use zerogb::cpu::registers::Flag;
use zerogb::emulator::{Emulator, StopReason};
use zerogb::model::Model;

#[cfg(feature = "desktop")]
mod frontend;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().collect();

    let ui_requested =
        (args.len() == 2 && args[1] == "--ui") || (args.len() == 3 && args[2] == "--ui");

    // With the new graphical frontend enabled, launching
    // without arguments opens the empty application.
    if ui_requested || (args.len() == 1 && cfg!(feature = "desktop-ui")) {
        #[cfg(feature = "desktop-ui")]
        {
            let initial_rom = if args.len() == 3 {
                Some(std::path::Path::new(&args[1]))
            } else {
                None
            };

            return frontend::run_ui(initial_rom);
        }

        #[cfg(not(feature = "desktop-ui"))]
        {
            return Err("Build with --features desktop-ui \
                to use the new interface."
                .into());
        }
    }

    if args.len() < 2 || args.len() > 3 {
        eprintln!(
            "Usage: zerogb <rom_path> \
            [instruction_limit | --gui | --ui]"
        );

        eprintln!("       zerogb --ui");

        std::process::exit(1);
    }

    let rom_path = &args[1];

    let graphical = args.get(2).is_some_and(|value| value == "--gui");

    let instruction_limit: u64 = match args.get(2) {
        Some(value) if !graphical => value.parse()?,
        _ => 100,
    };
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

    if graphical {
        #[cfg(feature = "desktop")]
        {
            use std::path::{Path, PathBuf};
            use zerogb::save::SaveFile;

            let mut cartridge = cartridge;

            let save_file = if cartridge.battery_ram().is_some() || cartridge.has_rtc() {
                let save = match env::var_os("ZEROGB_SAVE_PATH") {
                    Some(path) => SaveFile::new(PathBuf::from(path))?,

                    None => {
                        let directory = env::var_os("ZEROGB_SAVE_DIR")
                            .map_or_else(|| PathBuf::from("saves"), PathBuf::from);

                        SaveFile::for_rom(Path::new(rom_path), cartridge.rom(), &directory)?
                    }
                };

                // Prevent accidentally using the ROM itself
                // as a persistent storage destination.
                let rom_target = fs::canonicalize(rom_path)?;

                if let Ok(existing_path) = fs::canonicalize(save.path())
                    && existing_path == rom_target
                {
                    return Err("Save path cannot be the ROM path".into());
                }

                if cartridge.has_rtc()
                    && let Ok(existing_path) = fs::canonicalize(save.rtc_path())
                    && existing_path == rom_target
                {
                    return Err("RTC path cannot be the ROM path".into());
                }

                // Load battery-backed cartridge RAM.
                if cartridge.battery_ram().is_some() {
                    println!("Save File:     {}", save.path().display());

                    if save.load(&mut cartridge)? {
                        println!("Save Status:   Loaded");
                    } else {
                        println!("Save Status:   No existing save");
                    }
                }

                // Load the cartridge's persistent clock.
                if cartridge.has_rtc() {
                    println!("RTC File:      {}", save.rtc_path().display());

                    if save.load_rtc(&mut cartridge)? {
                        println!("RTC Status:    Loaded");
                    } else {
                        println!("RTC Status:    New clock");
                    }
                }

                Some(save)
            } else {
                println!("Save Status:   No persistent cartridge storage");

                None
            };

            let mut emulator = Emulator::new(cartridge, Model::Cgb);

            // Optionally capture serial diagnostic output.
            let capture_serial = env::var("ZEROGB_SERIAL").is_ok_and(|value| value == "1");

            emulator.set_serial_capture(capture_serial);

            let frontend_result = frontend::run(&mut emulator, save_file.as_ref());

            // Persist remaining cartridge state on normal shutdown.
            if let Some(save) = save_file.as_ref() {
                if emulator.flush_save(save)? {
                    println!("Game saved on shutdown: {}", save.path().display());
                }

                if emulator.flush_rtc(save)? {
                    println!("RTC saved on shutdown: {}", save.rtc_path().display());
                }
            }
            frontend_result?;

            return Ok(());
        }

        #[cfg(not(feature = "desktop"))]
        {
            return Err("Graphical support is not enabled. \
                Build with --features desktop."
                .into());
        }
    }

    // Preserve the existing headless execution path.
    let mut emulator = Emulator::new(cartridge, Model::Cgb);

    println!("\nCartridge Entry Point");
    println!("--------------------------------");

    for address in 0x0100u16..=0x0103 {
        println!(
            "{:#06X}: {:#04X}",
            address,
            emulator.bus().read_byte(address)
        );
    }

    println!("\nHardware Status");
    println!("--------------------------------");
    println!("Memory Bus:          Initialized");

    println!(
        "Interrupt Enable:    {:#04X}",
        emulator.bus().read_byte(0xFFFF)
    );

    println!(
        "Interrupt Flags:     {:#04X}",
        emulator.bus().read_byte(0xFF0F)
    );

    println!(
        "Pending Interrupts:  {:#04X}",
        emulator.bus().pending_interrupts()
    );

    println!("Hardware Model:      {:?}", emulator.model());

    println!("Boot ROM:            Skipped");
    println!("CPU:                 Post-boot registers initialized");

    println!("\nExecution");
    println!("--------------------------------");
    println!("CPU Step Limit: {}", instruction_limit);

    // Enable optional serial diagnostic capture.
    let capture_serial = env::var("ZEROGB_SERIAL").is_ok_and(|value| value == "1");

    emulator.set_serial_capture(capture_serial);

    let result = emulator.run(instruction_limit);

    if capture_serial {
        let (output, dropped) = emulator.take_serial_output();

        println!();
        println!("Serial Output");
        println!("--------------------------------");

        if output.is_empty() {
            println!("No completed serial transfers.");
        } else {
            // Display printable text without allowing raw
            // control bytes to affect the host terminal.
            let text: String = output
                .iter()
                .map(|&byte| match byte {
                    b'\n' => '\n',
                    b'\t' => '\t',
                    b'\r' => '\r',
                    0x20..=0x7E => char::from(byte),
                    _ => '.',
                })
                .collect();

            println!("{}", text);
            println!("Captured bytes: {}", output.len());
        }

        if dropped > 0 {
            println!("Discarded bytes: {}", dropped);
        }

        println!("--------------------------------");
    }

    match &result.stop_reason {
        StopReason::InstructionLimit => {
            println!("Execution stopped: Instruction limit reached");
        }

        StopReason::CpuError(error) => {
            println!("Execution stopped: {}", error);
        }
    }

    println!("Instructions Executed: {}", result.instructions);
    println!("Run Cycles:            {}", result.cycles);
    println!("Total CPU Cycles:      {}", emulator.cpu().total_cycles());
    println!(
        "Hardware Dots:        {}",
        emulator.bus().clock().total_dots()
    );

    println!(
        "CPU Machine Cycles:   {}",
        emulator.bus().clock().total_machine_cycles()
    );

    let ppu = emulator.bus().ppu();

    println!();
    println!("Final PPU Status");
    println!("--------------------------------");

    println!("LCD Enabled:          {}", ppu.lcd_enabled());

    println!("LCD Control:          0x{:02X}", ppu.lcdc());

    println!("Physical Scanline:    {}", ppu.scanline());

    println!("LY Register:          {}", ppu.ly());

    println!("Current Dot:          {}", ppu.dot());

    println!("PPU Mode:             {:?}", ppu.mode());

    println!("PPU Mode Number:      {}", ppu.mode() as u8);

    println!("VBlank Entries:       {}", ppu.vblank_count());

    println!("Completed Frames:     {}", ppu.completed_frames());

    println!("LCD Status:           0x{:02X}", ppu.stat());

    println!("LY Compare:           {}", ppu.lyc());

    println!("LYC Coincidence:      {}", ppu.lyc_match());

    println!("STAT IRQ Line:        {}", ppu.stat_irq_line());

    println!("STAT Interrupts:      {}", ppu.stat_interrupt_count());

    println!("Scroll X:             {}", ppu.read_register(0xFF43));

    println!("Scroll Y:             {}", ppu.read_register(0xFF42));

    println!("Window X:             {}", ppu.read_register(0xFF4B));

    println!("Window Y:             {}", ppu.read_register(0xFF4A));

    println!("BG Palette:           0x{:02X}", ppu.read_register(0xFF47));

    println!("OBJ Palette 0:        0x{:02X}", ppu.read_register(0xFF48));

    println!("OBJ Palette 1:        0x{:02X}", ppu.read_register(0xFF49));

    let timer = emulator.bus().timer();

    println!();
    println!("Final Timer Status");
    println!("--------------------------------");

    println!("Internal Divider:     0x{:04X}", timer.divider());

    println!("DIV Register:         0x{:02X}", timer.div());

    println!("TIMA Register:        0x{:02X}", timer.tima());

    println!("TMA Register:         0x{:02X}", timer.tma());

    println!("TAC Register:         0x{:02X}", timer.tac());

    println!("Timer Enabled:        {}", timer.enabled());

    println!("Timer Period:         {} CPU cycles", timer.period());

    println!("Pending Reload:       {:?}", timer.pending_reload_cycles());

    println!("Timer Interrupts:     {}", timer.interrupt_count());
    let registers = &emulator.cpu().registers;

    println!("\nFinal CPU Registers");
    println!("--------------------------------");
    println!("A:  {:#04X}", registers.a);
    println!("F:  {:#04X}", registers.f());
    println!("B:  {:#04X}", registers.b);
    println!("C:  {:#04X}", registers.c);
    println!("D:  {:#04X}", registers.d);
    println!("E:  {:#04X}", registers.e);
    println!("H:  {:#04X}", registers.h);
    println!("L:  {:#04X}", registers.l);
    println!("SP: {:#06X}", registers.sp);
    println!("PC: {:#06X}", registers.pc);

    println!("\nFinal CPU Register Pairs");
    println!("--------------------------------");
    println!("AF: {:#06X}", registers.af());
    println!("BC: {:#06X}", registers.bc());
    println!("DE: {:#06X}", registers.de());
    println!("HL: {:#06X}", registers.hl());

    println!("\nFinal CPU Flags");
    println!("--------------------------------");
    println!("Zero (Z):       {}", registers.flag(Flag::Zero));
    println!("Subtract (N):   {}", registers.flag(Flag::Subtract));
    println!("Half Carry (H): {}", registers.flag(Flag::HalfCarry));
    println!("Carry (C):      {}", registers.flag(Flag::Carry));

    println!("\nNext Instruction Bytes");
    println!("--------------------------------");

    for offset in 0u16..4 {
        let address = registers.pc.wrapping_add(offset);

        println!(
            "{:#06X}: {:#04X}",
            address,
            emulator.bus().read_byte(address)
        );
    }

    println!("CPU Speed:            {:?}", emulator.bus().cpu_speed());

    println!("CPU Execution State:  {:?}", emulator.cpu().state());

    println!(
        "CGB Features Enabled: {}",
        emulator.bus().cgb_features_enabled()
    );

    println!(
        "KEY1 Register:        0x{:02X}",
        emulator.bus().read_byte(0xFF4D)
    );

    println!(
        "Speed Switch Armed:   {}",
        emulator.bus().speed_switch_armed()
    );

    println!(
        "Selected ROM Bank:    {} (0x{:02X})",
        emulator.bus().cartridge().selected_rom_bank(),
        emulator.bus().cartridge().selected_rom_bank()
    );

    let video_ppu = emulator.bus().ppu();

    let vram_bank_zero_used = video_ppu
        .vram_bank(0)
        .unwrap()
        .iter()
        .filter(|&&byte| byte != 0)
        .count();

    let vram_bank_one_used = video_ppu
        .vram_bank(1)
        .unwrap()
        .iter()
        .filter(|&&byte| byte != 0)
        .count();

    let oam_used = video_ppu
        .oam_bytes()
        .iter()
        .filter(|&&byte| byte != 0)
        .count();

    println!();
    println!("Final Video Memory Status");
    println!("--------------------------------");

    println!("Selected VRAM Bank:    {}", video_ppu.selected_vram_bank());

    println!(
        "VBK Register:          0x{:02X}",
        emulator.bus().read_byte(0xFF4F)
    );

    println!("VRAM Bank 0 Nonzero:   {} / 8192", vram_bank_zero_used);

    println!("VRAM Bank 1 Nonzero:   {} / 8192", vram_bank_one_used);

    println!("OAM Nonzero Bytes:     {} / 160", oam_used);

    println!("CPU VRAM Access:       {}", video_ppu.cpu_can_access_vram());

    println!("CPU OAM Access:        {}", video_ppu.cpu_can_access_oam());

    println!(
        "Published Frames:      {}",
        emulator.bus().ppu().published_frames()
    );

    if let Some(path) = std::env::var_os("ZEROGB_FRAMEBUFFER") {
        let path = std::path::PathBuf::from(path);

        let ppu = emulator.bus().ppu();

        if ppu.published_frames() == 0 {
            eprintln!("No framebuffer has been published yet.");
        } else {
            match write_framebuffer_ppm(&path, ppu) {
                Ok(()) => {
                    println!("Framebuffer exported: {}", path.display());
                }

                Err(error) => {
                    eprintln!("Framebuffer export failed: {}", error);
                }
            }
        }
    }
    Ok(())
}
/// Exports the latest framebuffer as a binary PPM image.
fn write_framebuffer_ppm(
    path: impl AsRef<std::path::Path>,
    ppu: &zerogb::ppu::Ppu,
) -> std::io::Result<()> {
    use std::fs::File;
    use std::io::{BufWriter, Write};

    use zerogb::ppu::{SCREEN_HEIGHT, SCREEN_WIDTH};

    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);

    write!(writer, "P6\n{} {}\n255\n", SCREEN_WIDTH, SCREEN_HEIGHT,)?;

    for &pixel in ppu.framebuffer() {
        let red = ((pixel >> 16) & 0xFF) as u8;
        let green = ((pixel >> 8) & 0xFF) as u8;
        let blue = (pixel & 0xFF) as u8;

        writer.write_all(&[red, green, blue])?;
    }

    writer.flush()
}
