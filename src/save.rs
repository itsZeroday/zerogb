//! Persistent storage for battery-backed cartridge RAM.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::cartridge::Cartridge;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

const RTC_MAGIC: &[u8; 8] = b"ZGBRTC01";
const RTC_FILE_SIZE: usize = 33;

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

    /// Discovers other battery save files whose filenames
    /// contain the fingerprint of the supplied ROM.
    ///
    /// Matching filenames identify candidates, not proven
    /// compatible save contents.
    pub fn find_matching_saves(&self, rom: &[u8]) -> io::Result<Vec<PathBuf>> {
        let directory = self
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,

            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Vec::new());
            }

            Err(error) => return Err(error),
        };

        let current_name = self
            .path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid save filename"))?;

        let suffix = format!("-{:016x}", rom_fingerprint(rom));

        let mut matches = Vec::new();

        for entry in entries {
            let entry = entry?;

            // Ignore the current save destination.
            if entry.file_name().as_os_str() == current_name {
                continue;
            }

            // Only consider regular files.
            // Directory entries and symbolic links are excluded.
            if !entry.file_type()?.is_file() {
                continue;
            }

            let path = entry.path();

            if !matches!(
                path.extension().and_then(|value| value.to_str()),
                Some("sav" | "srm")
            ) {
                continue;
            }

            if path
                .file_stem()
                .is_some_and(|stem| stem.as_encoded_bytes().ends_with(suffix.as_bytes()))
            {
                matches.push(path);
            }
        }

        // Filesystem enumeration order is not guaranteed.
        matches.sort();

        Ok(matches)
    }

    /// Copies a discovered matching save into this destination.
    ///
    /// Original files remain unchanged and existing destination
    /// files are never overwritten.
    pub fn migrate_from(&self, source: &Path, cartridge: &Cartridge) -> io::Result<()> {
        let source = Self::new(source.to_path_buf())?;

        let candidates = self.find_matching_saves(cartridge.rom())?;

        if !candidates
            .iter()
            .any(|candidate| candidate.as_path() == source.path())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Migration source is not a matching save candidate",
            ));
        }

        // Validate battery RAM before creating any destination.
        let ram = source.read_import(cartridge)?;

        // Refuse both existing files and symbolic links.
        let require_absent = |path: &Path| -> io::Result<()> {
            match fs::symlink_metadata(path) {
                Ok(_) => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("Migration destination exists: {}", path.display()),
                )),

                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),

                Err(error) => Err(error),
            }
        };

        require_absent(&self.path)?;
        require_absent(&self.rtc_path())?;

        // Read and validate RTC data without modifying the
        // active cartridge or changing the stored timestamp.
        let rtc_data = if cartridge.has_rtc() {
            source.read_migration_rtc(cartridge)?
        } else {
            None
        };

        // Publish the RTC first, then the battery save.
        // The battery save is the final migration step.
        if let Some(data) = &rtc_data {
            write_atomic_with_mode(&self.rtc_path(), data, WriteMode::CreateNew)?;
        }

        write_atomic_with_mode(
            &self.path,
            &ram,
            WriteMode::CreateNew,
        )
        .map_err(|error| {
            if rtc_data.is_some() {
                io::Error::new(
                    error.kind(),
                    format!(
                        "Battery migration failed: {error}.                          An RTC destination may have been created: {}",
                        self.rtc_path().display()
                    ),
                )
            } else {
                error
            }
        })?;

        Ok(())
    }

    /// Reads and validates an optional RTC migration companion.
    fn read_migration_rtc(&self, cartridge: &Cartridge) -> io::Result<Option<Vec<u8>>> {
        let path = self.rtc_path();

        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,

            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(None);
            }

            Err(error) => return Err(error),
        };

        if !metadata.is_file() || metadata.len() != RTC_FILE_SIZE as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid RTC migration file",
            ));
        }

        let file = fs::File::open(path)?;
        let mut data = Vec::with_capacity(RTC_FILE_SIZE);

        file.take(RTC_FILE_SIZE as u64 + 1).read_to_end(&mut data)?;

        if data.len() != RTC_FILE_SIZE || &data[..8] != RTC_MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid RTC migration format",
            ));
        }

        let fingerprint = u64::from_le_bytes(data[8..16].try_into().unwrap());

        if fingerprint != rom_fingerprint(cartridge.rom()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "RTC migration file belongs to a different ROM",
            ));
        }

        let snapshot: [u8; 9] = data[24..33].try_into().unwrap();

        // Validate the RTC against a temporary cartridge.
        let mut validation = Cartridge::new(cartridge.rom().to_vec()).map_err(io::Error::other)?;

        if !validation.restore_rtc_snapshot(&snapshot, 0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid RTC migration register state",
            ));
        }

        Ok(Some(data))
    }

    /// Returns the save file's location.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns the RTC companion file's location.
    pub fn rtc_path(&self) -> PathBuf {
        self.path.with_extension("rtc")
    }

    /// Loads an existing save into a cartridge.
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

    /// Loads persistent RTC state and advances offline time.
    pub fn load_rtc(&self, cartridge: &mut Cartridge) -> io::Result<bool> {
        if !cartridge.has_rtc() {
            return Ok(false);
        }

        self.load_rtc_at(cartridge, unix_timestamp_ms()?)
    }

    /// Loads RTC state using an explicit timestamp.
    fn load_rtc_at(&self, cartridge: &mut Cartridge, now: u64) -> io::Result<bool> {
        if !cartridge.has_rtc() {
            return Ok(false);
        }

        let data = match fs::read(self.rtc_path()) {
            Ok(data) => data,

            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(false);
            }

            Err(error) => return Err(error),
        };

        if data.len() != RTC_FILE_SIZE || &data[..8] != RTC_MAGIC {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid or unsupported RTC file format",
            ));
        }

        let fingerprint = u64::from_le_bytes(data[8..16].try_into().unwrap());

        if fingerprint != rom_fingerprint(cartridge.rom()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "RTC file belongs to a different ROM",
            ));
        }

        let saved_at = u64::from_le_bytes(data[16..24].try_into().unwrap());

        let snapshot: [u8; 9] = data[24..33].try_into().unwrap();

        let elapsed_ms = now.saturating_sub(saved_at);

        if !cartridge.restore_rtc_snapshot(&snapshot, elapsed_ms) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid RTC register state",
            ));
        }

        Ok(true)
    }

    /// Exports the current battery-backed RAM to a new file.
    ///
    /// Exporting does not modify cartridge state or clear
    /// the dirty flag used by normal battery persistence.
    pub fn export(&self, cartridge: &Cartridge) -> io::Result<()> {
        let ram = cartridge.battery_ram().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Cartridge has no battery-backed RAM",
            )
        })?;

        write_atomic_with_mode(&self.path, ram, WriteMode::CreateNew)
    }

    /// Reads and validates a raw battery save without
    /// modifying the active cartridge.
    pub fn read_import(&self, cartridge: &Cartridge) -> io::Result<Vec<u8>> {
        let expected = cartridge
            .battery_ram()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Cartridge has no battery-backed RAM",
                )
            })?
            .len();

        let metadata = fs::metadata(&self.path)?;

        if !metadata.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Import source must be a regular file",
            ));
        }

        if metadata.len() != expected as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Invalid save size: expected {} bytes, found {} bytes",
                    expected,
                    metadata.len()
                ),
            ));
        }

        let file = fs::File::open(&self.path)?;

        let mut data = Vec::with_capacity(expected);

        file.take(expected as u64 + 1).read_to_end(&mut data)?;

        if data.len() != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "Invalid save size: expected {} bytes, read {} bytes",
                    expected,
                    data.len()
                ),
            ));
        }

        Ok(data)
    }

    /// Persists prepared imported battery RAM.
    ///
    /// Unlike normal autosaving, this writes even when the
    /// cartridge RAM is marked clean.
    ///
    /// The caller must complete the required backups before
    /// invoking this operation.
    pub fn persist_imported_ram(&self, cartridge: &Cartridge) -> io::Result<()> {
        let ram = cartridge.battery_ram().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "Cartridge has no battery-backed RAM",
            )
        })?;

        write_atomic(&self.path, ram)
    }

    /// Backs up live cartridge state and existing persistent
    /// files before importing replacement battery RAM.
    pub fn backup_before_import(&self, cartridge: &Cartridge) -> io::Result<PathBuf> {
        if cartridge.battery_ram().is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Cartridge has no battery-backed RAM",
            ));
        }

        let parent = self
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        fs::create_dir_all(parent)?;

        // Allocate a unique backup directory without
        // replacing any existing backup.
        let directory = loop {
            let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);

            let directory = parent.join(format!(
                "zerogb-import-backup-{}-{}",
                std::process::id(),
                id
            ));

            match fs::create_dir(&directory) {
                Ok(()) => break directory,

                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    continue;
                }

                Err(error) => return Err(error),
            }
        };

        // Back up the live cartridge state.
        let live = Self::new(directory.join("live.sav"))?;

        live.export(cartridge)?;
        live.flush_rtc(cartridge)?;

        // Preserve the existing on-disk state independently.
        copy_existing_file(&self.path, &directory.join("previous.sav"))?;

        copy_existing_file(&self.rtc_path(), &directory.join("previous.rtc"))?;

        Ok(directory)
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

    /// Persists the cartridge's real-time clock.
    ///
    /// Returns false when the cartridge has no RTC.
    pub fn flush_rtc(&self, cartridge: &Cartridge) -> io::Result<bool> {
        if !cartridge.has_rtc() {
            return Ok(false);
        }

        self.flush_rtc_at(cartridge, unix_timestamp_ms()?)
    }

    /// Writes RTC state using an explicit timestamp.
    fn flush_rtc_at(&self, cartridge: &Cartridge, now: u64) -> io::Result<bool> {
        let Some(snapshot) = cartridge.rtc_snapshot() else {
            return Ok(false);
        };

        let fingerprint = rom_fingerprint(cartridge.rom());

        let mut data = [0; RTC_FILE_SIZE];

        data[..8].copy_from_slice(RTC_MAGIC);
        data[8..16].copy_from_slice(&fingerprint.to_le_bytes());
        data[16..24].copy_from_slice(&now.to_le_bytes());
        data[24..33].copy_from_slice(&snapshot);

        write_atomic(&self.rtc_path(), &data)?;

        Ok(true)
    }
}

/// Returns the current Unix timestamp in milliseconds.
fn unix_timestamp_ms() -> io::Result<u64> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?;

    u64::try_from(elapsed.as_millis()).map_err(io::Error::other)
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

/// Controls how an atomic write publishes its destination.
#[derive(Clone, Copy)]
enum WriteMode {
    Replace,
    CreateNew,
}

/// Writes data atomically, replacing an existing destination.
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    write_atomic_with_mode(path, data, WriteMode::Replace)
}

/// Copies an existing persistent file without replacing
/// an existing backup destination.
fn copy_existing_file(source: &Path, destination: &Path) -> io::Result<()> {
    let metadata = match fs::metadata(source) {
        Ok(metadata) => metadata,

        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(());
        }

        Err(error) => return Err(error),
    };

    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Backup source must be a regular file",
        ));
    }

    let mut input = fs::File::open(source)?;

    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)?;

    io::copy(&mut input, &mut output)?;

    output.sync_all()?;

    Ok(())
}

/// Writes data through a temporary file before publishing
/// it according to the selected destination policy.
fn write_atomic_with_mode(path: &Path, data: &[u8], mode: WriteMode) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    // Preserve automatic directory creation for normal
    // persistence. Export destinations must already exist.
    if matches!(mode, WriteMode::Replace) {
        fs::create_dir_all(parent)?;
    }

    let filename = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Invalid save filename"))?;

    // Create a unique temporary file in the destination directory.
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

        match mode {
            WriteMode::Replace => fs::rename(&temporary_path, path),

            WriteMode::CreateNew => fs::hard_link(&temporary_path, path),
        }
    })();

    // A successful hard link leaves the temporary filename
    // in place. Remove it after publishing the destination.
    if result.is_err() || matches!(mode, WriteMode::CreateNew) {
        let _ = fs::remove_file(&temporary_path);
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_TEST_ID: AtomicU64 = AtomicU64::new(0);
    use crate::emulator::Emulator;
    use crate::model::Model;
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

    fn create_rtc_cartridge(rtc_only: bool) -> Cartridge {
        let mut rom = create_test_cartridge().rom().to_vec();

        if rtc_only {
            rom[0x0147] = 0x0F;
            rom[0x0149] = 0x00;
        } else {
            rom[0x0147] = 0x10;
        }

        let mut checksum = 0u8;

        for &byte in &rom[0x0134..=0x014C] {
            checksum = checksum.wrapping_sub(byte).wrapping_sub(1);
        }

        rom[0x014D] = checksum;

        Cartridge::new(rom).unwrap()
    }

    #[test]
    fn rtc_restores_elapsed_offline_time() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("test.sav")).unwrap();

        let mut cartridge = create_rtc_cartridge(false);

        cartridge.write_byte(0x0000, 0x0A);
        cartridge.write_byte(0x4000, 0x08);
        cartridge.write_byte(0xA000, 42);

        // Advance half an emulated second.
        cartridge.advance_rtc(2_097_152);

        assert!(save.flush_rtc_at(&cartridge, 1000).unwrap());

        assert_eq!(fs::metadata(save.rtc_path()).unwrap().len(), 33);

        let mut restored = create_rtc_cartridge(false);

        // Simulate 2.5 seconds of offline time.
        assert!(save.load_rtc_at(&mut restored, 3500).unwrap());

        restored.write_byte(0x0000, 0x0A);
        restored.write_byte(0x4000, 0x08);

        restored.write_byte(0x6000, 0);
        restored.write_byte(0x6000, 1);

        // 42 seconds + 0.5 saved + 2.5 offline.
        assert_eq!(restored.read_byte(0xA000), 45);
    }
    #[test]
    fn rtc_preserves_halted_clock_across_sessions() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("test.sav")).unwrap();

        let mut cartridge = create_rtc_cartridge(false);

        cartridge.write_byte(0x0000, 0x0A);

        // Set seconds.
        cartridge.write_byte(0x4000, 0x08);
        cartridge.write_byte(0xA000, 42);

        // Halt the RTC.
        cartridge.write_byte(0x4000, 0x0C);
        cartridge.write_byte(0xA000, 0x40);

        assert!(save.flush_rtc_at(&cartridge, 1000).unwrap());

        let mut restored = create_rtc_cartridge(false);

        // Reopen one hour later.
        assert!(save.load_rtc_at(&mut restored, 3_601_000).unwrap());

        restored.write_byte(0x0000, 0x0A);

        restored.write_byte(0x6000, 0);
        restored.write_byte(0x6000, 1);

        restored.write_byte(0x4000, 0x08);
        assert_eq!(restored.read_byte(0xA000), 42);

        restored.write_byte(0x4000, 0x0C);
        assert_eq!(restored.read_byte(0xA000), 0x40);
    }
    #[test]
    fn rtc_does_not_reverse_when_host_clock_changes() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("test.sav")).unwrap();

        let mut cartridge = create_rtc_cartridge(false);

        cartridge.advance_rtc(4_194_304 * 10);

        assert!(save.flush_rtc_at(&cartridge, 10000).unwrap());

        let mut restored = create_rtc_cartridge(false);

        // The host clock was moved backwards.
        assert!(save.load_rtc_at(&mut restored, 5000).unwrap());

        assert_eq!(restored.rtc_snapshot(), cartridge.rtc_snapshot());
    }
    #[test]
    fn rejects_invalid_rtc_file_without_modifying_clock() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("test.sav")).unwrap();

        let invalid = vec![0xFF; 10];

        fs::write(save.rtc_path(), &invalid).unwrap();

        let mut cartridge = create_rtc_cartridge(false);

        let original = cartridge.rtc_snapshot();

        let error = save.load_rtc_at(&mut cartridge, 1000).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);

        assert_eq!(cartridge.rtc_snapshot(), original);

        assert_eq!(fs::read(save.rtc_path()).unwrap(), invalid);
    }
    #[test]
    fn rejects_rtc_file_from_different_rom() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("test.sav")).unwrap();

        let cartridge = create_rtc_cartridge(false);

        assert!(save.flush_rtc_at(&cartridge, 1000).unwrap());

        let mut different_rom = cartridge.rom().to_vec();

        different_rom[0x0200] = 0x42;

        let mut other = Cartridge::new(different_rom).unwrap();

        let error = save.load_rtc_at(&mut other, 2000).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
    #[test]
    fn persists_rtc_without_creating_sram_file() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("test.sav")).unwrap();

        let mut cartridge = create_rtc_cartridge(true);

        assert!(cartridge.has_rtc());
        assert!(cartridge.battery_ram().is_none());

        assert!(!save.flush(&mut cartridge).unwrap());

        assert!(save.flush_rtc_at(&cartridge, 1000).unwrap());

        assert!(!save.path().exists());
        assert!(save.rtc_path().exists());
    }

    #[test]
    fn exports_live_battery_ram_without_clearing_dirty_flag() {
        let directory = TestDirectory::new();

        let export = SaveFile::new(directory.path.join("export.sav")).unwrap();

        let mut cartridge = create_test_cartridge();

        cartridge.write_byte(0x0000, 0x0A);
        cartridge.write_byte(0x4000, 0);
        cartridge.write_byte(0xA000, 0x42);

        assert!(cartridge.battery_ram_dirty());

        export.export(&cartridge).unwrap();

        let data = fs::read(export.path()).unwrap();

        assert_eq!(data.len(), 32768);

        assert_eq!(data.as_slice(), cartridge.battery_ram().unwrap());

        assert_eq!(data[0], 0x42);

        assert!(cartridge.battery_ram_dirty());
    }

    #[test]
    fn exports_clean_battery_ram() {
        let directory = TestDirectory::new();

        let export = SaveFile::new(directory.path.join("export.srm")).unwrap();

        let cartridge = create_test_cartridge();

        assert!(!cartridge.battery_ram_dirty());

        export.export(&cartridge).unwrap();

        assert_eq!(
            fs::read(export.path()).unwrap().as_slice(),
            cartridge.battery_ram().unwrap()
        );

        assert!(!cartridge.battery_ram_dirty());
    }

    #[test]
    fn export_never_overwrites_existing_destination() {
        let directory = TestDirectory::new();

        let export = SaveFile::new(directory.path.join("existing.sav")).unwrap();

        let original = vec![0xAB; 32768];

        fs::write(export.path(), &original).unwrap();

        let cartridge = create_test_cartridge();

        let error = export.export(&cartridge).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);

        assert_eq!(fs::read(export.path()).unwrap(), original);

        // The rejected export must not leave a temporary file.
        assert_eq!(fs::read_dir(&directory.path).unwrap().count(), 1);
    }

    #[test]
    fn rejects_export_without_battery_ram() {
        let directory = TestDirectory::new();

        let export = SaveFile::new(directory.path.join("export.sav")).unwrap();

        let cartridge = create_rtc_cartridge(true);

        assert!(cartridge.battery_ram().is_none());

        let error = export.export(&cartridge).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);

        assert!(!export.path().exists());
    }

    #[test]
    fn export_does_not_create_missing_parent_directory() {
        let directory = TestDirectory::new();

        let missing = directory.path.join("missing");

        let export = SaveFile::new(missing.join("export.sav")).unwrap();

        let cartridge = create_test_cartridge();

        let error = export.export(&cartridge).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);

        assert!(!missing.exists());
    }

    #[test]
    fn raw_battery_export_does_not_modify_rtc() {
        let directory = TestDirectory::new();

        let export = SaveFile::new(directory.path.join("export.sav")).unwrap();

        let mut cartridge = create_rtc_cartridge(false);

        cartridge.advance_rtc(4_194_304 * 10);

        let original = cartridge.rtc_snapshot();

        export.export(&cartridge).unwrap();

        assert_eq!(cartridge.rtc_snapshot(), original);

        assert!(!export.rtc_path().exists());
    }

    #[test]
    fn reads_valid_import_without_modifying_cartridge() {
        let directory = TestDirectory::new();

        let import = SaveFile::new(directory.path.join("import.sav")).unwrap();

        let data = vec![0x42; 32768];

        fs::write(import.path(), &data).unwrap();

        let cartridge = create_test_cartridge();

        let original = cartridge.battery_ram().unwrap().to_vec();

        let imported = import.read_import(&cartridge).unwrap();

        assert_eq!(imported, data);

        assert_eq!(cartridge.battery_ram().unwrap(), original.as_slice());

        assert!(!cartridge.battery_ram_dirty());
    }

    #[test]
    fn rejects_undersized_import() {
        let directory = TestDirectory::new();

        let import = SaveFile::new(directory.path.join("import.sav")).unwrap();

        fs::write(import.path(), vec![0x42; 1024]).unwrap();

        let cartridge = create_test_cartridge();

        let error = import.read_import(&cartridge).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn rejects_oversized_import() {
        let directory = TestDirectory::new();

        let import = SaveFile::new(directory.path.join("import.srm")).unwrap();

        fs::write(import.path(), vec![0x42; 65536]).unwrap();

        let cartridge = create_test_cartridge();

        let error = import.read_import(&cartridge).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn rejects_missing_import_file() {
        let directory = TestDirectory::new();

        let import = SaveFile::new(directory.path.join("missing.sav")).unwrap();

        let cartridge = create_test_cartridge();

        let error = import.read_import(&cartridge).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn rejects_import_for_cartridge_without_battery_ram() {
        let directory = TestDirectory::new();

        let import = SaveFile::new(directory.path.join("import.sav")).unwrap();

        fs::write(import.path(), vec![0x42; 32768]).unwrap();

        let cartridge = create_rtc_cartridge(true);

        let error = import.read_import(&cartridge).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn rejects_import_source_that_is_a_directory() {
        let directory = TestDirectory::new();

        let path = directory.path.join("import.sav");

        fs::create_dir(&path).unwrap();

        let import = SaveFile::new(path).unwrap();

        let cartridge = create_test_cartridge();

        let error = import.read_import(&cartridge).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn prepares_hardware_with_imported_battery_ram() {
        let directory = TestDirectory::new();

        let import = SaveFile::new(directory.path.join("import.sav")).unwrap();

        let data = vec![0x42; 32768];

        fs::write(import.path(), &data).unwrap();

        let mut cartridge = create_test_cartridge();

        cartridge.write_byte(0x0000, 0x0A);
        cartridge.write_byte(0x4000, 0);
        cartridge.write_byte(0xA000, 0x99);

        let emulator = Emulator::new(cartridge, Model::Cgb);

        let imported = import.read_import(emulator.bus().cartridge()).unwrap();

        let replacement = emulator.prepare_battery_import(&imported).unwrap();

        let original = emulator.bus().cartridge();

        assert_eq!(original.battery_ram().unwrap()[0], 0x99);

        assert!(original.battery_ram_dirty());

        let prepared = replacement.bus().cartridge();

        assert_eq!(prepared.battery_ram().unwrap(), data.as_slice());

        assert_eq!(prepared.rom(), original.rom());

        assert!(!prepared.battery_ram_dirty());

        assert_eq!(replacement.cpu().registers.pc, 0x0100);
    }
    #[test]
    fn invalid_battery_import_preserves_original_emulator() {
        let mut cartridge = create_test_cartridge();

        cartridge.write_byte(0x0000, 0x0A);
        cartridge.write_byte(0x4000, 0);
        cartridge.write_byte(0xA000, 0x99);

        let emulator = Emulator::new(cartridge, Model::Cgb);

        let invalid = vec![0x42; 1024];

        assert!(emulator.prepare_battery_import(&invalid).is_err());

        let original = emulator.bus().cartridge();

        assert_eq!(original.battery_ram().unwrap()[0], 0x99);

        assert!(original.battery_ram_dirty());
    }
    #[test]
    fn battery_import_preserves_cartridge_rtc() {
        let mut cartridge = create_rtc_cartridge(false);

        cartridge.advance_rtc(4_194_304 * 10);

        let emulator = Emulator::new(cartridge, Model::Cgb);

        let original_rtc = emulator.bus().cartridge().rtc_snapshot();

        let data = vec![0x42; 32768];

        let replacement = emulator.prepare_battery_import(&data).unwrap();

        assert_eq!(replacement.bus().cartridge().rtc_snapshot(), original_rtc);

        assert_eq!(emulator.bus().cartridge().rtc_snapshot(), original_rtc);
    }
    #[test]
    fn hardware_import_requires_battery_ram() {
        let cartridge = create_rtc_cartridge(true);

        let emulator = Emulator::new(cartridge, Model::Cgb);

        let data = vec![0x42; 32768];

        assert!(emulator.prepare_battery_import(&data).is_err());
    }
    #[test]
    fn import_backup_preserves_live_and_previous_state() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("game.sav")).unwrap();

        let previous = vec![0x11; 32768];

        fs::write(save.path(), &previous).unwrap();

        let mut cartridge = create_rtc_cartridge(false);

        // Establish the previous persisted RTC state.
        save.flush_rtc_at(&cartridge, 1000).unwrap();

        let previous_rtc = fs::read(save.rtc_path()).unwrap();

        // Modify the live cartridge.
        cartridge.write_byte(0x0000, 0x0A);
        cartridge.write_byte(0x4000, 0);
        cartridge.write_byte(0xA000, 0x42);

        cartridge.advance_rtc(4_194_304 * 10);

        let backup = save.backup_before_import(&cartridge).unwrap();

        assert_eq!(
            fs::read(backup.join("live.sav")).unwrap().as_slice(),
            cartridge.battery_ram().unwrap()
        );

        assert_eq!(fs::read(backup.join("previous.sav")).unwrap(), previous);

        assert_eq!(fs::read(backup.join("previous.rtc")).unwrap(), previous_rtc);

        let live_rtc = fs::read(backup.join("live.rtc")).unwrap();

        assert_eq!(live_rtc.len(), 33);

        assert_eq!(
            &live_rtc[24..33],
            cartridge.rtc_snapshot().unwrap().as_slice()
        );

        assert!(cartridge.battery_ram_dirty());

        // Backup creation does not overwrite existing saves.
        assert_eq!(fs::read(save.path()).unwrap(), previous);

        assert_eq!(fs::read(save.rtc_path()).unwrap(), previous_rtc);
    }
    #[test]
    fn import_backup_supports_missing_previous_save() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("game.sav")).unwrap();

        let cartridge = create_test_cartridge();

        let backup = save.backup_before_import(&cartridge).unwrap();

        assert!(backup.join("live.sav").is_file());

        assert!(!backup.join("live.rtc").exists());
        assert!(!backup.join("previous.sav").exists());
        assert!(!backup.join("previous.rtc").exists());

        assert!(!save.path().exists());
    }
    #[test]
    fn repeated_import_backups_use_unique_directories() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("game.sav")).unwrap();

        let cartridge = create_test_cartridge();

        let first = save.backup_before_import(&cartridge).unwrap();

        let second = save.backup_before_import(&cartridge).unwrap();

        assert_ne!(first, second);

        assert!(first.join("live.sav").is_file());
        assert!(second.join("live.sav").is_file());
    }
    #[test]
    fn imported_ram_persistence_preserves_backup() {
        let directory = TestDirectory::new();

        let save = SaveFile::new(directory.path.join("game.sav")).unwrap();

        let original = vec![0x11; 32768];

        fs::write(save.path(), &original).unwrap();

        let mut cartridge = create_test_cartridge();

        save.load(&mut cartridge).unwrap();

        let emulator = Emulator::new(cartridge, Model::Cgb);

        let imported = vec![0x42; 32768];

        let replacement = emulator.prepare_battery_import(&imported).unwrap();

        let backup = save
            .backup_before_import(emulator.bus().cartridge())
            .unwrap();

        assert!(!replacement.bus().cartridge().battery_ram_dirty());

        save.persist_imported_ram(replacement.bus().cartridge())
            .unwrap();

        assert_eq!(fs::read(save.path()).unwrap(), imported);

        assert_eq!(fs::read(backup.join("live.sav")).unwrap(), original);

        assert_eq!(fs::read(backup.join("previous.sav")).unwrap(), original);
    }

    #[test]
    fn discovers_save_for_renamed_rom() {
        let directory = TestDirectory::new();
        let cartridge = create_test_cartridge();

        let original =
            SaveFile::for_rom(Path::new("original.gbc"), cartridge.rom(), &directory.path).unwrap();

        let renamed =
            SaveFile::for_rom(Path::new("renamed.gbc"), cartridge.rom(), &directory.path).unwrap();

        fs::write(original.path(), vec![0x42; 32768]).unwrap();

        let candidates = renamed.find_matching_saves(cartridge.rom()).unwrap();

        assert_eq!(candidates, vec![original.path().to_path_buf()]);

        assert!(!renamed.path().exists());
    }

    #[test]
    fn matching_save_discovery_rejects_different_fingerprint() {
        let directory = TestDirectory::new();
        let cartridge = create_test_cartridge();

        let mut different_rom = cartridge.rom().to_vec();
        different_rom[0x0200] = 0x42;

        let different =
            SaveFile::for_rom(Path::new("different.gbc"), &different_rom, &directory.path).unwrap();

        let current =
            SaveFile::for_rom(Path::new("current.gbc"), cartridge.rom(), &directory.path).unwrap();

        fs::write(different.path(), vec![0x42; 32768]).unwrap();

        assert!(
            current
                .find_matching_saves(cartridge.rom())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn matching_save_discovery_excludes_current_destination() {
        let directory = TestDirectory::new();
        let cartridge = create_test_cartridge();

        let save =
            SaveFile::for_rom(Path::new("game.gbc"), cartridge.rom(), &directory.path).unwrap();

        fs::write(save.path(), vec![0x42; 32768]).unwrap();

        assert!(
            save.find_matching_saves(cartridge.rom())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn matching_save_discovery_returns_all_candidates_in_order() {
        let directory = TestDirectory::new();
        let cartridge = create_test_cartridge();

        let first =
            SaveFile::for_rom(Path::new("aaa.gbc"), cartridge.rom(), &directory.path).unwrap();

        let second =
            SaveFile::for_rom(Path::new("zzz.gbc"), cartridge.rom(), &directory.path).unwrap();

        let second_path = second.path().with_extension("srm");

        let current =
            SaveFile::for_rom(Path::new("current.gbc"), cartridge.rom(), &directory.path).unwrap();

        fs::write(&second_path, vec![0x22; 32768]).unwrap();
        fs::write(first.path(), vec![0x11; 32768]).unwrap();

        assert_eq!(
            current.find_matching_saves(cartridge.rom()).unwrap(),
            vec![first.path().to_path_buf(), second_path]
        );
    }

    #[test]
    fn matching_save_discovery_ignores_directories_and_rtc_files() {
        let directory = TestDirectory::new();
        let cartridge = create_test_cartridge();

        let other =
            SaveFile::for_rom(Path::new("other.gbc"), cartridge.rom(), &directory.path).unwrap();

        let current =
            SaveFile::for_rom(Path::new("current.gbc"), cartridge.rom(), &directory.path).unwrap();

        fs::create_dir(other.path()).unwrap();
        fs::write(other.rtc_path(), b"rtc").unwrap();

        assert!(
            current
                .find_matching_saves(cartridge.rom())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn matching_save_discovery_does_not_create_missing_directory() {
        let directory = TestDirectory::new();
        let cartridge = create_test_cartridge();

        let missing = directory.path.join("missing");

        let save = SaveFile::for_rom(Path::new("game.gbc"), cartridge.rom(), &missing).unwrap();

        assert!(
            save.find_matching_saves(cartridge.rom())
                .unwrap()
                .is_empty()
        );

        assert!(!missing.exists());
    }

    #[test]
    fn migrates_battery_ram_and_rtc_without_changing_source() {
        let directory = TestDirectory::new();
        let cartridge = create_rtc_cartridge(false);

        let original =
            SaveFile::for_rom(Path::new("original.gbc"), cartridge.rom(), &directory.path).unwrap();

        let renamed =
            SaveFile::for_rom(Path::new("renamed.gbc"), cartridge.rom(), &directory.path).unwrap();

        let data = vec![0x42; 32768];

        fs::write(original.path(), &data).unwrap();
        original.flush_rtc_at(&cartridge, 1000).unwrap();

        let rtc = fs::read(original.rtc_path()).unwrap();

        renamed.migrate_from(original.path(), &cartridge).unwrap();

        assert_eq!(fs::read(renamed.path()).unwrap(), data);
        assert_eq!(fs::read(original.path()).unwrap(), data);

        assert_eq!(fs::read(renamed.rtc_path()).unwrap(), rtc);

        assert_eq!(fs::read(original.rtc_path()).unwrap(), rtc);

        let mut restored = create_rtc_cartridge(false);

        assert!(renamed.load(&mut restored).unwrap());

        assert!(renamed.load_rtc_at(&mut restored, 1000).unwrap());

        assert_eq!(restored.battery_ram().unwrap(), data.as_slice());
    }

    #[test]
    fn migrates_battery_save_without_rtc_companion() {
        let directory = TestDirectory::new();
        let cartridge = create_test_cartridge();

        let original =
            SaveFile::for_rom(Path::new("original.gbc"), cartridge.rom(), &directory.path).unwrap();

        let renamed =
            SaveFile::for_rom(Path::new("renamed.gbc"), cartridge.rom(), &directory.path).unwrap();

        let data = vec![0x42; 32768];

        fs::write(original.path(), &data).unwrap();

        renamed.migrate_from(original.path(), &cartridge).unwrap();

        assert_eq!(fs::read(renamed.path()).unwrap(), data);
        assert!(!renamed.rtc_path().exists());
    }

    #[test]
    fn migration_rejects_different_rom_fingerprint() {
        let directory = TestDirectory::new();
        let cartridge = create_test_cartridge();

        let mut different_rom = cartridge.rom().to_vec();
        different_rom[0x0200] = 0x42;

        let original =
            SaveFile::for_rom(Path::new("original.gbc"), &different_rom, &directory.path).unwrap();

        let renamed =
            SaveFile::for_rom(Path::new("renamed.gbc"), cartridge.rom(), &directory.path).unwrap();

        fs::write(original.path(), vec![0x42; 32768]).unwrap();

        assert!(renamed.migrate_from(original.path(), &cartridge).is_err());

        assert!(!renamed.path().exists());
    }

    #[test]
    fn migration_rejects_invalid_battery_save_size() {
        let directory = TestDirectory::new();
        let cartridge = create_test_cartridge();

        let original =
            SaveFile::for_rom(Path::new("original.gbc"), cartridge.rom(), &directory.path).unwrap();

        let renamed =
            SaveFile::for_rom(Path::new("renamed.gbc"), cartridge.rom(), &directory.path).unwrap();

        fs::write(original.path(), vec![0x42; 1024]).unwrap();

        assert!(renamed.migrate_from(original.path(), &cartridge).is_err());

        assert!(!renamed.path().exists());
        assert!(!renamed.rtc_path().exists());
    }

    #[test]
    fn migration_rejects_invalid_rtc_before_creating_destination() {
        let directory = TestDirectory::new();
        let cartridge = create_rtc_cartridge(false);

        let original =
            SaveFile::for_rom(Path::new("original.gbc"), cartridge.rom(), &directory.path).unwrap();

        let renamed =
            SaveFile::for_rom(Path::new("renamed.gbc"), cartridge.rom(), &directory.path).unwrap();

        fs::write(original.path(), vec![0x42; 32768]).unwrap();
        fs::write(original.rtc_path(), vec![0xFF; 10]).unwrap();

        assert!(renamed.migrate_from(original.path(), &cartridge).is_err());

        assert!(!renamed.path().exists());
        assert!(!renamed.rtc_path().exists());
    }

    #[test]
    fn migration_never_overwrites_existing_destinations() {
        let directory = TestDirectory::new();
        let cartridge = create_rtc_cartridge(false);

        let original =
            SaveFile::for_rom(Path::new("original.gbc"), cartridge.rom(), &directory.path).unwrap();

        let renamed =
            SaveFile::for_rom(Path::new("renamed.gbc"), cartridge.rom(), &directory.path).unwrap();

        fs::write(original.path(), vec![0x42; 32768]).unwrap();

        let existing = vec![0x11; 32768];

        // An existing battery save must not be replaced.
        fs::write(renamed.path(), &existing).unwrap();

        assert!(renamed.migrate_from(original.path(), &cartridge).is_err());

        assert_eq!(fs::read(renamed.path()).unwrap(), existing);

        fs::remove_file(renamed.path()).unwrap();

        // An existing RTC companion must not be replaced.
        let existing_rtc = vec![0x22; 33];

        fs::write(renamed.rtc_path(), &existing_rtc).unwrap();

        assert!(renamed.migrate_from(original.path(), &cartridge).is_err());

        assert!(!renamed.path().exists());

        assert_eq!(fs::read(renamed.rtc_path()).unwrap(), existing_rtc);
    }
}
