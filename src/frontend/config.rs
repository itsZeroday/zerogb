//! Persistent configuration for the desktop frontend.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use std::time::{Duration, Instant};

use zerogb::clock::RunSpeed;

use super::display::MIN_WINDOW_SIZE;

const CONFIG_VERSION: u32 = 1;

const MAX_WINDOW_SIZE: f32 = 16_384.0;

/// Persistent display preferences.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct DisplaySettings {
    pub(super) window_size: [f32; 2],
    pub(super) integer_scaling: bool,
    pub(super) show_status_bar: bool,
}

impl Default for DisplaySettings {
    fn default() -> Self {
        Self {
            window_size: [800.0, 720.0],
            integer_scaling: true,
            show_status_bar: true,
        }
    }
}

impl DisplaySettings {
    /// Records valid normal-window dimensions.
    pub(super) fn remember_window_size(&mut self, size: [f32; 2]) {
        let size = size.map(f32::round);

        let valid = size
            .into_iter()
            .zip(MIN_WINDOW_SIZE)
            .all(|(value, minimum)| {
                value.is_finite() && (minimum..=MAX_WINDOW_SIZE).contains(&value)
            });

        if valid {
            self.window_size = size;
        }
    }
}

/// Persistent emulation preferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct EmulationSettings {
    pub(super) fast_forward_speed: u32,
}

impl Default for EmulationSettings {
    fn default() -> Self {
        Self {
            fast_forward_speed: 4,
        }
    }
}

impl EmulationSettings {
    /// Converts the configured multiplier into a run speed.
    pub(super) fn run_speed(&self) -> RunSpeed {
        match self.fast_forward_speed {
            2 => RunSpeed::X2,
            3 => RunSpeed::X3,
            4 => RunSpeed::X4,
            8 => RunSpeed::X8,
            _ => RunSpeed::X4,
        }
    }
}

/// Persistent host audio preferences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct AudioSettings {
    pub(super) volume: u8,
    pub(super) muted: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            volume: 5,
            muted: false,
        }
    }
}

/// Versioned application configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    version: u32,

    #[serde(default)]
    pub(super) display: DisplaySettings,

    #[serde(default)]
    pub(super) emulation: EmulationSettings,

    #[serde(default)]
    pub(super) audio: AudioSettings,
    #[serde(default)]
    pub(super) recent_roms: Vec<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,

            display: DisplaySettings::default(),

            emulation: EmulationSettings::default(),

            audio: AudioSettings::default(),
            recent_roms: Vec::new(),
        }
    }
}
impl Config {
    /// Validates configuration compatibility and values.
    fn validate(&self) -> io::Result<()> {
        if self.version != CONFIG_VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Unsupported configuration version: {}", self.version),
            ));
        }

        for (size, minimum) in self.display.window_size.into_iter().zip(MIN_WINDOW_SIZE) {
            if !size.is_finite() || !(minimum..=MAX_WINDOW_SIZE).contains(&size) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid configured window dimensions",
                ));
            }
        }
        if !matches!(self.emulation.fast_forward_speed, 2 | 3 | 4 | 8) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid fast-forward speed",
            ));
        }

        if self.audio.volume > 100 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Audio volume must be between 0 and 100",
            ));
        }
        Ok(())
    }

    /// Loads and validates an existing configuration.
    fn load(path: &Path) -> io::Result<Self> {
        let data = fs::read(path)?;

        let config: Self = serde_json::from_slice(&data)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;

        config.validate()?;

        Ok(config)
    }

    /// Creates a configuration without overwriting
    /// an existing configuration file.
    fn create_new(&self, path: &Path) -> io::Result<()> {
        self.validate()?;

        let directory = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        fs::create_dir_all(directory)?;

        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;

        serde_json::to_writer_pretty(&mut temporary, self).map_err(io::Error::other)?;

        writeln!(temporary)?;

        temporary.as_file().sync_all()?;

        temporary
            .persist_noclobber(path)
            .map_err(|error| error.error)?;

        Ok(())
    }
    /// Replaces a previously loaded configuration.
    ///
    /// Refuses to overwrite configuration whose settings
    /// have changed externally since they were loaded.
    fn replace_existing(&self, path: &Path, expected: &Self) -> io::Result<()> {
        self.validate()?;

        let directory = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;

        serde_json::to_writer_pretty(&mut temporary, self).map_err(io::Error::other)?;

        writeln!(temporary)?;

        temporary.as_file().sync_all()?;

        // Confirm that another process has not changed
        // or invalidated the configuration.
        let existing = Self::load(path)?;

        if &existing != expected {
            return Err(io::Error::other(
                "Configuration was modified outside ZeroGB",
            ));
        }

        temporary.persist(path).map_err(|error| error.error)?;

        Ok(())
    }

    /// Loads existing configuration or creates defaults.
    fn load_or_create_at(path: &Path) -> io::Result<Self> {
        match Self::load(path) {
            Ok(config) => Ok(config),

            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let config = Self::default();

                match config.create_new(path) {
                    Ok(()) => Ok(config),

                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Self::load(path),

                    Err(error) => Err(error),
                }
            }

            Err(error) => Err(error),
        }
    }
}
/// Returns an absolute path from an environment variable.
fn absolute_env_path(variable: &str) -> Option<PathBuf> {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

const CONFIG_SAVE_DELAY: Duration = Duration::from_millis(500);

/// Tracks persistent settings and deferred writes.
pub(super) struct ConfigStore {
    path: Option<PathBuf>,

    current: Config,

    saved: Config,

    changed_at: Option<Instant>,
}

impl ConfigStore {
    pub(super) fn new(path: Option<PathBuf>, config: Config) -> Self {
        Self {
            path,

            current: config.clone(),

            saved: config,

            changed_at: None,
        }
    }

    /// Returns the current configuration.
    pub(super) fn current(&self) -> &Config {
        &self.current
    }

    /// Records a new configuration if preferences changed.
    pub(super) fn observe(&mut self, config: Config, now: Instant) {
        if self.current != config {
            self.current = config;

            self.changed_at = if self.current == self.saved {
                None
            } else {
                Some(now)
            };
        }
    }

    /// Returns whether configuration has pending changes.
    pub(super) fn has_pending(&self) -> bool {
        self.path.is_some() && self.current != self.saved
    }

    /// Saves configuration after changes have settled.
    pub(super) fn flush_if_due(&mut self, now: Instant) -> io::Result<bool> {
        if !self.has_pending() {
            return Ok(false);
        }

        let Some(changed_at) = self.changed_at else {
            return Ok(false);
        };

        if now.saturating_duration_since(changed_at) < CONFIG_SAVE_DELAY {
            return Ok(false);
        }

        self.flush()
    }

    /// Immediately persists pending configuration changes.
    pub(super) fn flush(&mut self) -> io::Result<bool> {
        if !self.has_pending() {
            return Ok(false);
        }

        let Some(path) = self.path.as_ref() else {
            return Ok(false);
        };

        match self.current.replace_existing(path, &self.saved) {
            Ok(()) => {
                self.saved = self.current.clone();

                self.changed_at = None;

                Ok(true)
            }

            Err(error) => {
                // Prevent repeated failed writes or accidental
                // replacement of externally modified settings.
                self.path = None;

                Err(error)
            }
        }
    }
}

/// Returns the user's home directory.
#[cfg(not(target_os = "windows"))]
fn home_directory() -> io::Result<PathBuf> {
    absolute_env_path("HOME")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Cannot determine home directory"))
}

/// Returns the Windows configuration directory.
#[cfg(target_os = "windows")]
fn platform_config_directory() -> io::Result<PathBuf> {
    absolute_env_path("APPDATA")
        .map(|path| path.join("ZeroGB"))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Cannot determine APPDATA directory",
            )
        })
}

/// Returns the macOS configuration directory.
#[cfg(target_os = "macos")]
fn platform_config_directory() -> io::Result<PathBuf> {
    Ok(home_directory()?
        .join("Library")
        .join("Application Support")
        .join("ZeroGB"))
}

/// Returns the Linux and Unix configuration directory.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn platform_config_directory() -> io::Result<PathBuf> {
    let directory = match absolute_env_path("XDG_CONFIG_HOME") {
        Some(directory) => directory,

        None => home_directory()?.join(".config"),
    };

    Ok(directory.join("zerogb"))
}

/// Returns the effective configuration file location.
pub(super) fn config_path() -> io::Result<PathBuf> {
    if let Some(path) = env::var_os("ZEROGB_CONFIG_PATH").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(path));
    }

    Ok(platform_config_directory()?.join("config.json"))
}

/// Loads the application configuration.
///
/// Creates default configuration on first launch.
pub(super) fn load_or_create() -> io::Result<(PathBuf, Config)> {
    let path = config_path()?;

    let config = Config::load_or_create_at(&path)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;

    Ok((path, config))
}

/// Maximum number of ROMs retained in persistent history.
const MAX_RECENT_ROMS: usize = 10;

/// Produces a bounded, unique and serializable ROM history.
pub(super) fn normalize_recent_roms(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut recent = Vec::with_capacity(MAX_RECENT_ROMS);

    for path in paths {
        // JSON configuration requires valid Unicode paths.
        if path.as_os_str().is_empty() || path.to_str().is_none() {
            continue;
        }

        if recent.contains(path) {
            continue;
        }

        recent.push(path.clone());

        if recent.len() == MAX_RECENT_ROMS {
            break;
        }
    }

    recent
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_default_configuration() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("zerogb").join("config.json");

        let config = Config::load_or_create_at(&path).unwrap();

        assert_eq!(config, Config::default());
        assert!(path.is_file());
    }

    #[test]
    fn loads_existing_display_preferences() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        let mut config = Config::default();

        config.display.window_size = [960.0, 864.0];
        config.display.integer_scaling = false;
        config.display.show_status_bar = false;

        config.create_new(&path).unwrap();

        let loaded = Config::load_or_create_at(&path).unwrap();

        assert_eq!(loaded, config);
    }

    #[test]
    fn missing_display_fields_use_defaults() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        fs::write(
            &path,
            r#"{
                "version": 1,
                "display": {
                    "integer_scaling": false
                }
            }"#,
        )
        .unwrap();

        let config = Config::load(&path).unwrap();

        assert!(!config.display.integer_scaling);

        assert!(config.display.show_status_bar);

        assert_eq!(
            config.display.window_size,
            DisplaySettings::default().window_size,
        );
    }

    #[test]
    fn malformed_configuration_is_not_overwritten() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        let original = "not valid JSON";

        fs::write(&path, original).unwrap();

        let error = Config::load_or_create_at(&path).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData,);

        assert_eq!(fs::read_to_string(&path).unwrap(), original,);
    }

    #[test]
    fn rejects_unsupported_configuration_version() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        fs::write(&path, r#"{"version":999,"display":{}}"#).unwrap();

        let error = Config::load(&path).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData,);
    }

    #[test]
    fn rejects_invalid_window_dimensions() {
        let mut config = Config::default();

        config.display.window_size = [-100.0, 720.0];

        assert!(config.validate().is_err());

        config.display.window_size = [100_000.0, 720.0];

        assert!(config.validate().is_err());
    }

    #[test]
    fn configuration_creation_never_overwrites_existing_file() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        let original = "existing configuration";

        fs::write(&path, original).unwrap();

        let error = Config::default().create_new(&path).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists,);

        assert_eq!(fs::read_to_string(&path).unwrap(), original,);
    }

    #[test]
    fn rejects_unknown_configuration_fields() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        fs::write(
            &path,
            r#"{
                "version": 1,
                "unknown_setting": true
            }"#,
        )
        .unwrap();

        assert!(Config::load(&path).is_err());
    }
}
#[cfg(test)]
mod persistence_tests {
    use super::*;

    #[test]
    fn extended_preferences_round_trip() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        let mut config = Config::default();

        config.emulation.fast_forward_speed = 8;
        config.audio.volume = 3;
        config.audio.muted = true;

        config.create_new(&path).unwrap();

        let loaded = Config::load(&path).unwrap();

        assert_eq!(config, loaded);
        assert_eq!(loaded.emulation.run_speed(), RunSpeed::X8,);
    }

    #[test]
    fn rejects_invalid_preferences() {
        let mut config = Config::default();

        config.emulation.fast_forward_speed = 5;

        assert!(config.validate().is_err());

        config.emulation.fast_forward_speed = 4;
        config.audio.volume = 101;

        assert!(config.validate().is_err());
    }

    #[test]
    fn ignores_invalid_window_measurements() {
        let mut display = DisplaySettings::default();

        display.remember_window_size([0.0, 0.0]);

        assert_eq!(display.window_size, [800.0, 720.0]);

        display.remember_window_size([960.2, 864.1]);

        assert_eq!(display.window_size, [960.0, 864.0]);
    }

    #[test]
    fn configuration_writes_are_debounced() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        let original = Config::default();

        original.create_new(&path).unwrap();

        let mut store = ConfigStore::new(Some(path.clone()), original.clone());

        let now = Instant::now();

        let mut changed = original.clone();

        changed.audio.volume = 12;

        store.observe(changed.clone(), now);

        assert!(store.has_pending());

        assert!(
            !store
                .flush_if_due(now + Duration::from_millis(499),)
                .unwrap()
        );

        assert_eq!(Config::load(&path).unwrap(), original,);

        assert!(
            store
                .flush_if_due(now + Duration::from_millis(500),)
                .unwrap()
        );

        assert_eq!(Config::load(&path).unwrap(), changed,);

        assert!(!store.has_pending());
    }

    #[test]
    fn reverting_preferences_avoids_disk_write() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        let original = Config::default();

        original.create_new(&path).unwrap();

        let mut store = ConfigStore::new(Some(path), original.clone());

        let now = Instant::now();

        let mut changed = original.clone();

        changed.audio.volume = 25;

        store.observe(changed, now);

        assert!(store.has_pending());

        store.observe(original, now);

        assert!(!store.has_pending());
        assert!(!store.flush().unwrap());
    }

    #[test]
    fn protects_externally_modified_configuration() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        let original = Config::default();

        original.create_new(&path).unwrap();

        let mut store = ConfigStore::new(Some(path.clone()), original.clone());

        let mut external = original.clone();

        external.audio.volume = 20;

        external.replace_existing(&path, &original).unwrap();

        let mut changed = original;

        changed.audio.volume = 30;

        store.observe(changed, Instant::now());

        assert!(store.flush().is_err());

        assert_eq!(Config::load(&path).unwrap(), external,);

        assert!(!store.has_pending());
    }

    #[test]
    fn protects_configuration_that_became_invalid() {
        let directory = tempfile::tempdir().unwrap();

        let path = directory.path().join("config.json");

        let original = Config::default();

        original.create_new(&path).unwrap();

        let mut store = ConfigStore::new(Some(path.clone()), original.clone());

        fs::write(&path, "invalid configuration").unwrap();

        let mut changed = original;

        changed.audio.muted = true;

        store.observe(changed, Instant::now());

        assert!(store.flush().is_err());

        assert_eq!(fs::read_to_string(&path).unwrap(), "invalid configuration",);
    }

    #[test]
    fn disabled_configuration_store_never_writes() {
        let original = Config::default();

        let mut store = ConfigStore::new(None, original.clone());

        let mut changed = original;

        changed.audio.volume = 50;

        store.observe(changed, Instant::now());

        assert!(!store.has_pending());
        assert!(!store.flush().unwrap());

        assert_eq!(store.current().audio.volume, 50,);
    }
}
#[cfg(test)]
mod recent_rom_tests {
    use super::*;

    #[test]
    fn recent_history_is_empty_by_default() {
        let configuration = Config::default();

        assert!(configuration.recent_roms.is_empty());
    }

    #[test]
    fn older_configuration_without_history_is_supported() {
        let configuration: Config = serde_json::from_value(serde_json::json!({
            "version": 1,
            "display": {
                "window_size": [800.0, 720.0],
                "integer_scaling": true,
                "show_status_bar": true
            },
            "emulation": {
                "fast_forward_speed": 4
            },
            "audio": {
                "volume": 5,
                "muted": false
            }
        }))
        .unwrap();

        assert!(configuration.recent_roms.is_empty());
    }

    #[test]
    fn recent_history_survives_serialization() {
        let mut configuration = Config::default();

        configuration
            .recent_roms
            .extend([PathBuf::from("game1.gbc"), PathBuf::from("game2.gb")]);

        let encoded = serde_json::to_string(&configuration).unwrap();

        let decoded: Config = serde_json::from_str(&encoded).unwrap();

        assert_eq!(decoded.recent_roms, configuration.recent_roms);
    }

    #[test]
    fn recent_history_removes_duplicate_paths() {
        let paths = vec![
            PathBuf::from("game1.gbc"),
            PathBuf::from("game2.gbc"),
            PathBuf::from("game1.gbc"),
        ];

        let normalized = normalize_recent_roms(&paths);

        assert_eq!(
            normalized,
            vec![PathBuf::from("game1.gbc"), PathBuf::from("game2.gbc"),]
        );
    }

    #[test]
    fn recent_history_is_limited_to_ten_entries() {
        let paths: Vec<PathBuf> = (0..20)
            .map(|index| PathBuf::from(format!("game{index}.gbc")))
            .collect();

        let normalized = normalize_recent_roms(&paths);

        assert_eq!(normalized.len(), 10);

        assert_eq!(normalized.first(), Some(&PathBuf::from("game0.gbc")));

        assert_eq!(normalized.last(), Some(&PathBuf::from("game9.gbc")));
    }

    #[test]
    fn recent_history_preserves_unavailable_paths() {
        let paths = vec![PathBuf::from("/unavailable-storage/collection/game.gbc")];

        assert_eq!(normalize_recent_roms(&paths), paths);
    }

    #[test]
    fn recent_history_ignores_empty_paths() {
        let paths = vec![PathBuf::new(), PathBuf::from("game.gbc")];

        assert_eq!(
            normalize_recent_roms(&paths),
            vec![PathBuf::from("game.gbc")]
        );
    }

    #[test]
    fn clearing_history_survives_serialization() {
        let mut configuration = Config::default();

        configuration.recent_roms.push(PathBuf::from("game.gbc"));

        configuration.recent_roms.clear();

        let encoded = serde_json::to_string(&configuration).unwrap();

        let decoded: Config = serde_json::from_str(&encoded).unwrap();

        assert!(decoded.recent_roms.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn recent_history_ignores_non_unicode_paths() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let invalid = PathBuf::from(OsString::from_vec(vec![0xFF]));

        let paths = vec![invalid, PathBuf::from("game.gbc")];

        assert_eq!(
            normalize_recent_roms(&paths),
            vec![PathBuf::from("game.gbc")]
        );
    }
}
