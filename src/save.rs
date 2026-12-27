//! Persistent storage for battery-backed cartridge RAM.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::cartridge::Cartridge;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

/// Manages a raw cartridge RAM save file.
#[derive(Debug)]
pub struct SaveFile {
    path: PathBuf,
}

impl SaveFile {
    /// Creates a save manager for an explicit file path.
    pub fn new(path: PathBuf) -> io::Result<Self> {
        let extension = path.extension().and_then(|value| value.to_str());

        if !matches!(extension, Some("sav" | "srm")) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Save files must use the .sav or .srm extension",
            ));
        }

        Ok(Self { path })
    }

    /// Creates a default save path using the ROM filename
    /// and a stable fingerprint of its complete contents.
    pub fn for_rom(rom_path: &Path, rom: &[u8], directory: &Path) -> io::Result<Self> {
        let stem = rom_path.file_stem().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "ROM filename has no usable stem",
            )
        })?;

        let mut filename = stem.to_os_string();

        filename.push(format!("-{:016x}.sav", rom_fingerprint(rom)));

        Self::new(directory.join(filename))
    }

    /// Returns the save file's location.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads an existing save into a cartridge.
    ///
    /// Returns false if no save exists.
    pub fn load(&self, cartridge: &mut Cartridge) -> io::Result<bool> {
        if cartridge.battery_ram().is_none() {
            return Ok(false);
        }

        let data = match fs::read(&self.path) {
            Ok(data) => data,

            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(false);
            }

            Err(error) => return Err(error),
        };

        cartridge
            .restore_battery_ram(&data)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;

        Ok(true)
    }

    /// Writes battery-backed RAM if its contents changed.
    ///
    /// Returns true if a save file was written.
    pub fn flush(&self, cartridge: &mut Cartridge) -> io::Result<bool> {
        if !cartridge.battery_ram_dirty() {
            return Ok(false);
        }

        let Some(ram) = cartridge.battery_ram() else {
            return Ok(false);
        };

        write_atomic(&self.path, ram)?;

        // Only clear the dirty flag after a successful write.
        cartridge.mark_battery_ram_clean();

        Ok(true)
    }
}

/// Calculates a deterministic FNV-1a fingerprint.
///
/// Used for save filename identification, not cryptography.
fn rom_fingerprint(rom: &[u8]) -> u64 {
    let mut hash = 0xCBF29CE484222325u64;

    for &byte in rom {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001B3);
    }

    hash
}

/// Writes data to a temporary file before replacing
/// the destination.
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    fs::create_dir_all(parent)?;

    let filename = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid save filename"))?;

    // Create a unique temporary file in the same directory.
    let (temporary_path, mut file) = loop {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);

        let mut temporary_name = filename.to_os_string();

        temporary_name.push(format!(".tmp-{}-{}", std::process::id(), id));

        let temporary_path = parent.join(temporary_name);

        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary_path)
        {
            Ok(file) => break (temporary_path, file),

            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                continue;
            }

            Err(error) => return Err(error),
        }
    };

    let result = (|| {
        file.write_all(data)?;

        file.sync_all()?;

        drop(file);

        fs::rename(&temporary_path, path)
    })();

    if result.is_err() {
        let _ = fs::remove_file(&temporary_path);
    }

    result
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(0);

    struct TestDirectory {
        path: std::path::PathBuf,
    }

    impl TestDirectory {
        fn new() -> Self {
            loop {
                let id = NEXT_TEST_ID.fetch_add(1, Ordering::Relaxed);

                let path = std::env::temp_dir().join(format!(
                    "zerogb-save-test-{}-{}",
                    std::process::id(),
                    id
                ));

                match std::fs::create_dir(&path) {
                    Ok(()) => return Self { path },
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                }
            }
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn create_test_cartridge() -> Cartridge {
        let mut rom = vec![0; 32 * 1024];

        rom[0x0143] = 0xC0;
        rom[0x0147] = 0x13;
        rom[0x0148] = 0x00;
        rom[0x0149] = 0x03;

        let mut checksum = 0u8;

        for &byte in &rom[0x0134..=0x014C] {
            checksum = checksum.wrapping_sub(byte).wrapping_sub(1);
        }

        rom[0x014D] = checksum;

        Cartridge::new(rom).unwrap()
    }

    #[test]
    fn missing_save_and_unchanged_ram_do_not_create_file() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("test.sav")).unwrap();

        let mut cartridge = create_test_cartridge();

        assert!(!save.load(&mut cartridge).unwrap());
        assert!(!save.flush(&mut cartridge).unwrap());
        assert!(!save.path().exists());
    }

    #[test]
    fn saves_reloads_and_replaces_cartridge_ram() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("test.sav")).unwrap();

        let mut cartridge = create_test_cartridge();

        cartridge.write_byte(0x0000, 0x0A);

        for bank in 0..4u8 {
            cartridge.write_byte(0x4000, bank);
            cartridge.write_byte(0xA000, bank + 0x10);
        }

        assert!(save.flush(&mut cartridge).unwrap());
        assert!(!cartridge.battery_ram_dirty());

        assert_eq!(std::fs::metadata(save.path()).unwrap().len(), 32768);

        // Simulate restarting the emulator.
        let mut restored = create_test_cartridge();

        assert!(save.load(&mut restored).unwrap());
        assert!(!restored.battery_ram_dirty());

        restored.write_byte(0x0000, 0x0A);

        for bank in 0..4u8 {
            restored.write_byte(0x4000, bank);

            assert_eq!(restored.read_byte(0xA000), bank + 0x10);
        }

        // Update an existing save.
        restored.write_byte(0x4000, 0);
        restored.write_byte(0xA000, 0x99);

        assert!(save.flush(&mut restored).unwrap());
        assert!(!save.flush(&mut restored).unwrap());

        let mut reloaded = create_test_cartridge();

        assert!(save.load(&mut reloaded).unwrap());

        reloaded.write_byte(0x0000, 0x0A);

        assert_eq!(reloaded.read_byte(0xA000), 0x99);
    }

    #[test]
    fn rejects_invalid_save_file_without_overwriting_it() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("test.sav")).unwrap();

        let invalid_data = vec![0x42; 1024];

        std::fs::write(save.path(), &invalid_data).unwrap();

        let mut cartridge = create_test_cartridge();

        let error = save.load(&mut cartridge).unwrap_err();

        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);

        assert!(!cartridge.battery_ram_dirty());

        assert!(!save.flush(&mut cartridge).unwrap());

        assert_eq!(std::fs::read(save.path()).unwrap(), invalid_data);
    }

    #[test]
    fn default_save_paths_distinguish_rom_contents() {
        let directory = TestDirectory::new();

        let cartridge = create_test_cartridge();

        let rom_a = cartridge.rom().to_vec();
        let mut rom_b = rom_a.clone();

        rom_b[0x0200] = 0x42;

        let rom_path = std::path::Path::new("game.gbc");

        let save_a = SaveFile::for_rom(rom_path, &rom_a, &directory.path).unwrap();

        let save_b = SaveFile::for_rom(rom_path, &rom_b, &directory.path).unwrap();

        assert_ne!(save_a.path(), save_b.path());

        assert_eq!(save_a.path().extension().unwrap(), "sav");
    }
}
