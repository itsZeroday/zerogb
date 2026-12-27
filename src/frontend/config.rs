//! Persistent configuration for the desktop frontend.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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

/// Versioned application configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Config {
    version: u32,

    #[serde(default)]
    pub(super) display: DisplaySettings,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            display: DisplaySettings::default(),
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
