//! On-disk user configuration.

use camino::{Utf8Path, Utf8PathBuf};
use directories::{ProjectDirs, UserDirs};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub store_root: Utf8PathBuf,
    #[serde(default = "default_mountpoint")]
    pub mountpoint: Utf8PathBuf,
    /// Mount layout: `<app name>/<depot id>/<game version>` instead of
    /// `<app id>/<depot id>/<manifest id>`.
    #[serde(default = "default_mount_by_name")]
    pub mount_by_name: bool,
    /// Root for manifest exports; each export gets its own subdirectory below it.
    #[serde(default = "default_export_dir")]
    pub export_dir: Utf8PathBuf,
    /// Windows-only backdrop effect for the native window.
    #[serde(default = "default_vibrancy_effect")]
    pub vibrancy_effect: VibrancyEffect,
    /// Darkening overlay behind the content, 0–100 %, applied on top of the effect.
    #[serde(default = "default_vibrancy_tint")]
    pub vibrancy_tint: u8,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            store_root: default_store_root(),
            mountpoint: default_mountpoint(),
            mount_by_name: default_mount_by_name(),
            export_dir: default_export_dir(),
            vibrancy_effect: default_vibrancy_effect(),
            vibrancy_tint: default_vibrancy_tint(),
        }
    }
}

fn default_mount_by_name() -> bool {
    true
}

fn default_vibrancy_effect() -> VibrancyEffect {
    VibrancyEffect::Mica
}

fn default_vibrancy_tint() -> u8 {
    50
}

/// Backdrop material for the native window (Windows only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum VibrancyEffect {
    #[default]
    None,
    Mica,
    Acrylic,
}

impl Config {
    pub fn load_or_default() -> Result<Self, ConfigError> {
        let path = config_path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(&path)?;
        let cfg = serde_json::from_str(&raw)?;
        Ok(cfg)
    }

    pub fn save(&self) -> Result<(), ConfigError> {
        let path = config_path()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let raw = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, raw)?;
        Ok(())
    }
}

pub fn config_path() -> Result<Utf8PathBuf, ConfigError> {
    let dirs =
        ProjectDirs::from("", "", "steam-multiversion-viewer").ok_or(ConfigError::NoProjectDirs)?;
    let path = Utf8Path::from_path(dirs.config_dir())
        .ok_or_else(|| ConfigError::NonUtf8Path(dirs.config_dir().display().to_string()))?
        .to_path_buf();
    Ok(path.join("config.json"))
}

fn default_store_root() -> Utf8PathBuf {
    ProjectDirs::from("", "", "steam-multiversion-viewer")
        .and_then(|d| Utf8Path::from_path(d.data_dir()).map(|p| p.to_path_buf()))
        .map(|p| p.join("store"))
        .unwrap_or_else(|| Utf8PathBuf::from("store"))
}

fn default_mountpoint() -> Utf8PathBuf {
    // $XDG_DATA_HOME/steam-multiversion-viewer/mount — persists across
    // sessions and is spec-compliant for application data. Falls back
    // to /tmp if ProjectDirs can't resolve a data dir or it's non-utf8.
    ProjectDirs::from("", "", "steam-multiversion-viewer")
        .and_then(|d| Utf8Path::from_path(d.data_dir()).map(|p| p.to_path_buf()))
        .map(|p| p.join("mount"))
        .unwrap_or_else(|| Utf8PathBuf::from("/tmp/steam-multiversion-viewer"))
}

fn default_export_dir() -> Utf8PathBuf {
    UserDirs::new()
        .and_then(|d| {
            d.download_dir()
                .and_then(Utf8Path::from_path)
                .map(Utf8Path::to_path_buf)
        })
        .unwrap_or_else(|| default_store_root().join("exports"))
}

#[derive(Debug)]
pub enum ConfigError {
    Io(std::io::Error),
    Json(serde_json::Error),
    NoProjectDirs,
    NonUtf8Path(String),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io error: {e}"),
            Self::Json(e) => write!(f, "json error: {e}"),
            Self::NoProjectDirs => f.write_str("project directories unavailable on this platform"),
            Self::NonUtf8Path(p) => write!(f, "non-utf8 path: {p}"),
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Json(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ConfigError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<serde_json::Error> for ConfigError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}
