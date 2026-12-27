//! Desktop cartridge lifecycle and persistent storage.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use zerogb::cartridge::Cartridge;
use zerogb::emulator::Emulator;
use zerogb::model::Model;
use zerogb::save::SaveFile;

/// Represents an actively loaded game.
pub(super) struct GameSession {
    pub(super) emulator: Emulator,
    pub(super) rom_path: PathBuf,
    pub(super) save_file: Option<SaveFile>,
}

impl GameSession {
    /// Loads a cartridge and restores persistent state.
    pub(super) fn load(
        rom_path: &Path,
        save_override: Option<&Path>,
        save_directory: &Path,
    ) -> Result<Self, Box<dyn Error>> {
        let rom_data = fs::read(rom_path)?;

        let mut cartridge = Cartridge::new(rom_data)?;

        let save_file = if cartridge.battery_ram().is_some() || cartridge.has_rtc() {
            let save = match save_override {
                Some(path) => SaveFile::new(path.to_path_buf())?,

                None => SaveFile::for_rom(rom_path, cartridge.rom(), save_directory)?,
            };

            // Prevent persistent storage from replacing the ROM.
            let rom_target = fs::canonicalize(rom_path)?;

            if fs::canonicalize(save.path()).is_ok_and(|path| path == rom_target) {
                return Err("Save path cannot be the ROM path".into());
            }

            if cartridge.has_rtc()
                && fs::canonicalize(save.rtc_path()).is_ok_and(|path| path == rom_target)
            {
                return Err("RTC path cannot be the ROM path".into());
            }

            if cartridge.battery_ram().is_some() {
                println!("Save File: {}", save.path().display());

                let loaded = save.load(&mut cartridge)?;

                println!(
                    "Save Status: {}",
                    if loaded { "Loaded" } else { "No existing save" }
                );
            }

            if cartridge.has_rtc() {
                println!("RTC File: {}", save.rtc_path().display());

                let loaded = save.load_rtc(&mut cartridge)?;

                println!(
                    "RTC Status: {}",
                    if loaded { "Loaded" } else { "New clock" }
                );
            }

            Some(save)
        } else {
            None
        };

        println!("ROM Loaded: {}", rom_path.display());
        println!("Title: {}", cartridge.header().title);

        let mut emulator = Emulator::new(cartridge, Model::Cgb);

        let capture_serial = std::env::var("ZEROGB_SERIAL").is_ok_and(|value| value == "1");

        emulator.set_serial_capture(capture_serial);

        Ok(Self {
            emulator,
            rom_path: rom_path.to_path_buf(),
            save_file,
        })
    }

    /// Returns the cartridge title.
    pub(super) fn title(&self) -> &str {
        &self.emulator.bus().cartridge().header().title
    }

    /// Saves persistent cartridge state.
    pub(super) fn flush(&mut self) -> std::io::Result<()> {
        if let Some(save_file) = &self.save_file {
            if self.emulator.flush_save(save_file)? {
                println!("Game saved: {}", save_file.path().display());
            }

            self.emulator.flush_rtc(save_file)?;
        }

        Ok(())
    }

    /// Resets the active cartridge without unloading it.
    pub(super) fn reset(&mut self) -> std::io::Result<()> {
        // Persist dirty cartridge RAM before rebuilding hardware.
        self.flush()?;

        self.emulator.reset_hardware()?;

        // Restore host-side serial capture preferences.
        let capture_serial = std::env::var("ZEROGB_SERIAL").is_ok_and(|value| value == "1");

        self.emulator.set_serial_capture(capture_serial);

        println!("Cartridge reset: {}", self.title());

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_rom(cartridge_type: u8, ram_size: u8) -> Vec<u8> {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0134..0x013A].copy_from_slice(b"ZEROGB");

        rom[0x0143] = 0xC0;
        rom[0x0147] = cartridge_type;
        rom[0x0148] = 0x00;
        rom[0x0149] = ram_size;

        let mut checksum = 0u8;

        for &byte in &rom[0x0134..=0x014C] {
            checksum = checksum.wrapping_sub(byte).wrapping_sub(1);
        }

        rom[0x014D] = checksum;

        rom
    }

    #[test]
    fn opens_rom_without_persistent_storage() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("test.gbc");

        fs::write(&path, create_test_rom(0x00, 0x00)).unwrap();

        let session = GameSession::load(&path, None, directory.path()).unwrap();

        assert_eq!(session.title(), "ZEROGB");
        assert_eq!(session.rom_path, path);
        assert!(session.save_file.is_none());
    }

    #[test]
    fn opens_battery_backed_cartridge() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("battery.gbc");

        fs::write(&path, create_test_rom(0x13, 0x03)).unwrap();

        let session = GameSession::load(&path, None, directory.path()).unwrap();

        assert!(session.save_file.is_some());

        assert_eq!(
            session
                .save_file
                .as_ref()
                .unwrap()
                .path()
                .extension()
                .unwrap(),
            "sav"
        );
    }

    #[test]
    fn restores_existing_battery_save() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("battery.gbc");

        let rom = create_test_rom(0x13, 0x03);

        fs::write(&path, &rom).unwrap();

        let save_file = SaveFile::for_rom(&path, &rom, directory.path()).unwrap();

        let data = vec![0x42; 32 * 1024];

        fs::write(save_file.path(), &data).unwrap();

        let session = GameSession::load(&path, None, directory.path()).unwrap();

        let cartridge = session.emulator.bus().cartridge();

        assert_eq!(cartridge.battery_ram().unwrap(), data.as_slice());
    }

    #[test]
    fn rejects_missing_rom() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("missing.gbc");

        assert!(GameSession::load(&path, None, directory.path(),).is_err());
    }

    #[test]
    fn rejects_invalid_rom() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("invalid.gbc");

        fs::write(&path, [0u8; 16]).unwrap();

        assert!(GameSession::load(&path, None, directory.path(),).is_err());
    }

    #[test]
    fn prevents_using_rom_as_save_destination() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("rom.sav");

        let rom = create_test_rom(0x13, 0x03);

        fs::write(&path, &rom).unwrap();

        assert!(GameSession::load(&path, Some(&path), directory.path(),).is_err());

        assert_eq!(fs::read(&path).unwrap(), rom);
    }

    #[test]
    fn resets_loaded_cartridge_without_rereading_rom() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("reset.gbc");

        fs::write(&path, create_test_rom(0x00, 0x00)).unwrap();

        let mut session = GameSession::load(&path, None, directory.path()).unwrap();

        session.emulator.step().unwrap();

        assert_ne!(session.emulator.cpu().registers.pc, 0x0100);

        // Prove that resetting uses the ROM already in memory.
        fs::remove_file(&path).unwrap();

        session.reset().unwrap();

        assert_eq!(session.emulator.cpu().registers.pc, 0x0100);

        assert_eq!(session.emulator.bus().clock().total_dots(), 0);

        assert_eq!(session.title(), "ZEROGB");
        assert_eq!(session.rom_path, path);
    }
}
