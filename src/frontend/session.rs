//! Desktop cartridge lifecycle and persistent storage.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use zerogb::cartridge::Cartridge;
use zerogb::emulator::Emulator;
use zerogb::model::Model;
use zerogb::save::SaveFile;

use std::io;

/// Tracks the identity of a configured save directory.
#[derive(PartialEq, Eq)]
struct SaveDirectoryGuard {
    path: PathBuf,
    canonical_path: PathBuf,

    #[cfg(unix)]
    device: u64,

    #[cfg(unix)]
    inode: u64,
}

impl SaveDirectoryGuard {
    /// Captures the identity of an available directory.
    fn capture(path: &Path) -> io::Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        let metadata = fs::metadata(path).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("Save directory unavailable: {}: {error}", path.display()),
            )
        })?;

        if !metadata.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Save destination is not a directory: {}", path.display()),
            ));
        }

        Ok(Self {
            path: path.to_path_buf(),

            canonical_path: fs::canonicalize(path)?,

            #[cfg(unix)]
            device: metadata.dev(),

            #[cfg(unix)]
            inode: metadata.ino(),
        })
    }

    /// Confirms that the original directory is still available.
    fn validate(&self) -> io::Result<()> {
        let current = Self::capture(&self.path)?;

        if &current != self {
            return Err(io::Error::other(format!(
                "Save directory identity changed: {}. \
                 Restore the original storage before saving.",
                self.path.display()
            )));
        }

        Ok(())
    }
}
/// Represents an actively loaded game.
pub(super) struct GameSession {
    pub(super) emulator: Emulator,
    pub(super) rom_path: PathBuf,
    pub(super) save_file: Option<SaveFile>,

    save_directory_guard: Option<SaveDirectoryGuard>,
}

impl GameSession {
    /// Loads a cartridge and restores persistent state.
    pub(super) fn load(
        rom_path: &Path,
        save_override: Option<&Path>,
        resolve_save_directory: impl FnOnce() -> std::io::Result<PathBuf>,
    ) -> Result<Self, Box<dyn Error>> {
        let rom_data = fs::read(rom_path)?;

        let mut cartridge = Cartridge::new(rom_data)?;

        let save_file = if cartridge.battery_ram().is_some() || cartridge.has_rtc() {
            let save = match save_override {
                Some(path) => SaveFile::new(std::path::absolute(path)?)?,

                None => {
                    let directory = resolve_save_directory()?;

                    SaveFile::for_rom(rom_path, cartridge.rom(), &directory)?
                }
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

            save_directory_guard: None,
        })
    }

    /// Returns the cartridge title.
    pub(super) fn title(&self) -> &str {
        &self.emulator.bus().cartridge().header().title
    }

    /// Protects the configured storage destination for this session.
    pub(super) fn protect_save_directory(&mut self) -> io::Result<()> {
        let Some(save_file) = &self.save_file else {
            return Ok(());
        };

        let directory = save_file.path().parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Save file has no parent directory",
            )
        })?;

        self.save_directory_guard = Some(SaveDirectoryGuard::capture(directory)?);

        Ok(())
    }

    /// Saves persistent cartridge state.
    pub(super) fn flush(&mut self) -> io::Result<()> {
        if let Some(guard) = &self.save_directory_guard {
            guard.validate()?;
        }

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

        let session =
            GameSession::load(&path, None, || Ok(directory.path().to_path_buf())).unwrap();

        assert_eq!(session.title(), "ZEROGB");
        assert_eq!(session.rom_path, path);
        assert!(session.save_file.is_none());
    }

    #[test]
    fn opens_battery_backed_cartridge() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("battery.gbc");

        fs::write(&path, create_test_rom(0x13, 0x03)).unwrap();

        let session =
            GameSession::load(&path, None, || Ok(directory.path().to_path_buf())).unwrap();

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

        let session =
            GameSession::load(&path, None, || Ok(directory.path().to_path_buf())).unwrap();

        let cartridge = session.emulator.bus().cartridge();

        assert_eq!(cartridge.battery_ram().unwrap(), data.as_slice());
    }

    #[test]
    fn rejects_missing_rom() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("missing.gbc");

        assert!(GameSession::load(&path, None, || Ok(directory.path().to_path_buf()),).is_err());
    }

    #[test]
    fn rejects_invalid_rom() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("invalid.gbc");

        fs::write(&path, [0u8; 16]).unwrap();

        assert!(GameSession::load(&path, None, || Ok(directory.path().to_path_buf()),).is_err());
    }

    #[test]
    fn prevents_using_rom_as_save_destination() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("rom.sav");

        let rom = create_test_rom(0x13, 0x03);

        fs::write(&path, &rom).unwrap();

        assert!(
            GameSession::load(&path, Some(&path), || Ok(directory.path().to_path_buf()),).is_err()
        );

        assert_eq!(fs::read(&path).unwrap(), rom);
    }

    #[test]
    fn resets_loaded_cartridge_without_rereading_rom() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("reset.gbc");

        fs::write(&path, create_test_rom(0x00, 0x00)).unwrap();

        let mut session =
            GameSession::load(&path, None, || Ok(directory.path().to_path_buf())).unwrap();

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

    #[test]
    fn rom_without_persistence_skips_directory_resolution() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("test.gbc");

        fs::write(&path, create_test_rom(0x00, 0x00)).unwrap();

        let session = GameSession::load(&path, None, || {
            panic!("Save directory should not be resolved")
        })
        .unwrap();

        assert!(session.save_file.is_none());
    }

    #[test]
    fn explicit_save_path_skips_directory_resolution() {
        let directory = tempfile::tempdir().unwrap();

        let rom_path = directory.path().join("battery.gbc");

        let save_path = directory.path().join("custom.sav");

        fs::write(&rom_path, create_test_rom(0x13, 0x03)).unwrap();

        let session = GameSession::load(&rom_path, Some(&save_path), || {
            panic!("Explicit save path should bypass directory resolution")
        })
        .unwrap();

        assert_eq!(session.save_file.as_ref().unwrap().path(), save_path);
    }

    #[test]
    fn changing_save_directory_does_not_redirect_existing_session() {
        use super::super::config::StorageSettings;

        let directory = tempfile::tempdir().unwrap();

        let first = directory.path().join("first");
        let second = directory.path().join("second");

        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();

        let rom_path = directory.path().join("battery.gbc");

        fs::write(&rom_path, create_test_rom(0x13, 0x03)).unwrap();

        let mut storage = StorageSettings {
            save_directory: Some(first.clone()),
            ..Default::default()
        };

        let original_session =
            GameSession::load(&rom_path, None, || storage.resolve_save_directory(None)).unwrap();

        storage.save_directory = Some(second.clone());

        let new_session =
            GameSession::load(&rom_path, None, || storage.resolve_save_directory(None)).unwrap();

        let original_save = original_session.save_file.as_ref().unwrap();

        let new_save = new_session.save_file.as_ref().unwrap();

        assert_eq!(original_save.path().parent(), Some(first.as_path()));

        assert_eq!(new_save.path().parent(), Some(second.as_path()));

        assert_eq!(
            original_save.path().file_name(),
            new_save.path().file_name()
        );

        assert_ne!(original_save.path(), new_save.path());
    }

    #[test]
    fn protected_save_directory_cannot_be_recreated_implicitly() {
        let directory = tempfile::tempdir().unwrap();

        let saves = directory.path().join("saves");
        let rom = directory.path().join("battery.gbc");

        fs::create_dir_all(&saves).unwrap();

        fs::write(&rom, create_test_rom(0x13, 0x03)).unwrap();

        let mut session = GameSession::load(&rom, None, || Ok(saves.clone())).unwrap();

        session.protect_save_directory().unwrap();

        fs::remove_dir(&saves).unwrap();

        let error = session.flush().unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);

        assert!(!saves.exists());
    }

    #[cfg(unix)]
    #[test]
    fn protected_save_directory_rejects_replacement() {
        let directory = tempfile::tempdir().unwrap();

        let saves = directory.path().join("saves");
        let original = directory.path().join("original");

        let rom = directory.path().join("battery.gbc");

        fs::create_dir_all(&saves).unwrap();

        fs::write(&rom, create_test_rom(0x13, 0x03)).unwrap();

        let mut session = GameSession::load(&rom, None, || Ok(saves.clone())).unwrap();

        session.protect_save_directory().unwrap();

        // Keep the original directory alive while replacing
        // its path with a different directory.
        fs::rename(&saves, &original).unwrap();

        fs::create_dir_all(&saves).unwrap();

        assert!(session.flush().is_err());

        assert_eq!(fs::read_dir(&saves).unwrap().count(), 0);
    }

    #[test]
    fn protected_save_directory_accepts_original_directory_restored() {
        let directory = tempfile::tempdir().unwrap();

        let saves = directory.path().join("saves");
        let relocated = directory.path().join("relocated");

        let rom = directory.path().join("battery.gbc");

        fs::create_dir_all(&saves).unwrap();

        fs::write(&rom, create_test_rom(0x13, 0x03)).unwrap();

        let mut session = GameSession::load(&rom, None, || Ok(saves.clone())).unwrap();

        session.protect_save_directory().unwrap();

        fs::rename(&saves, &relocated).unwrap();

        assert!(session.flush().is_err());

        fs::rename(&relocated, &saves).unwrap();

        assert!(session.flush().is_ok());
    }
}
