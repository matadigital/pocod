use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::SystemTime;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse TOML config {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("invalid configuration: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    #[default]
    Balanced,
    Gaming,
    Saver,
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Profile::Balanced => write!(f, "balanced"),
            Profile::Gaming => write!(f, "gaming"),
            Profile::Saver => write!(f, "saver"),
        }
    }
}

impl FromStr for Profile {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "balanced" => Ok(Profile::Balanced),
            "gaming" => Ok(Profile::Gaming),
            "saver" => Ok(Profile::Saver),
            other => Err(format!(
                "unknown profile '{other}' (expected: balanced, gaming, saver)"
            )),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: GeneralConfig,
    pub display: DisplayConfig,
    pub thermal: ThermalConfig,
    pub debloat: DebloatConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    pub poll_interval_screen_on_ms: u64,
    pub poll_interval_screen_off_ms: u64,
    pub socket_path: String,
    pub log_path: String,
    pub state_path: String,
    pub log_max_bytes: u64,
    pub default_profile: Profile,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            poll_interval_screen_on_ms: 2000,
            poll_interval_screen_off_ms: 15000,
            socket_path: "/data/local/tmp/pocod.sock".to_string(),
            log_path: "/data/local/tmp/pocod.log".to_string(),
            state_path: "/data/local/tmp/pocod.state.toml".to_string(),
            log_max_bytes: 2 * 1024 * 1024,
            default_profile: Profile::Balanced,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    pub enabled: bool,
    pub default_hz: u32,
    pub saver_hz: u32,
    pub debounce_ms: u64,
    pub manage_peak_refresh_rate: bool,
    pub low_hz_apps: Vec<String>,
    pub high_hz_apps: Vec<String>,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            default_hz: 120,
            saver_hz: 60,
            debounce_ms: 1500,
            manage_peak_refresh_rate: true,
            low_hz_apps: Vec::new(),
            high_hz_apps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ThermalConfig {
    pub enabled: bool,
    pub trigger_temp_c: f32,
    pub release_temp_c: f32,
    pub force_stop_cooldown_secs: u64,
    pub drop_hz_on_throttle: bool,
    pub protected_apps: Vec<String>,
    pub gaming_apps: Vec<String>,
    pub force_stop_candidates: Vec<String>,
}

impl Default for ThermalConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger_temp_c: 40.0,
            release_temp_c: 37.5,
            force_stop_cooldown_secs: 60,
            drop_hz_on_throttle: true,
            protected_apps: Vec::new(),
            gaming_apps: Vec::new(),
            force_stop_candidates: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DebloatConfig {
    pub enabled: bool,
    pub auto_recheck_on_ota: bool,
    pub disable_packages: Vec<String>,
}

impl Default for DebloatConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_recheck_on_ota: true,
            disable_packages: Vec::new(),
        }
    }
}

impl Config {
    pub fn load_from_path<P: AsRef<Path>>(path: P) -> Result<Self, ConfigError> {
        let path_buf = path.as_ref().to_path_buf();
        let raw = fs::read_to_string(&path_buf).map_err(|source| ConfigError::Io {
            path: path_buf.clone(),
            source,
        })?;
        let cfg: Config = toml::from_str(&raw).map_err(|source| ConfigError::Parse {
            path: path_buf,
            source,
        })?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.general.poll_interval_screen_on_ms < 250 {
            return Err(ConfigError::Validation(
                "general.poll_interval_screen_on_ms must be >= 250".to_string(),
            ));
        }
        if self.general.poll_interval_screen_off_ms < 1000 {
            return Err(ConfigError::Validation(
                "general.poll_interval_screen_off_ms must be >= 1000".to_string(),
            ));
        }
        if self.general.socket_path.trim().is_empty() {
            return Err(ConfigError::Validation(
                "general.socket_path must not be empty".to_string(),
            ));
        }
        if self.general.log_max_bytes < 64 * 1024 {
            return Err(ConfigError::Validation(
                "general.log_max_bytes must be >= 65536".to_string(),
            ));
        }

        if !(30..=144).contains(&self.display.default_hz) {
            return Err(ConfigError::Validation(
                "display.default_hz must be between 30 and 144".to_string(),
            ));
        }
        if !(30..=144).contains(&self.display.saver_hz) {
            return Err(ConfigError::Validation(
                "display.saver_hz must be between 30 and 144".to_string(),
            ));
        }
        if self.display.saver_hz > self.display.default_hz {
            return Err(ConfigError::Validation(
                "display.saver_hz must be <= display.default_hz".to_string(),
            ));
        }

        if self.thermal.trigger_temp_c <= self.thermal.release_temp_c {
            return Err(ConfigError::Validation(
                "thermal.trigger_temp_c must be greater than thermal.release_temp_c".to_string(),
            ));
        }
        if self.thermal.release_temp_c < 20.0 || self.thermal.trigger_temp_c > 65.0 {
            return Err(ConfigError::Validation(
                "thermal thresholds out of realistic range (20.0..=65.0 C)".to_string(),
            ));
        }

        Ok(())
    }
}

/// Tracks modification time of `config.toml` for lightweight hot-reload without external watcher crates.
pub struct ConfigWatcher {
    path: PathBuf,
    last_modified: Option<SystemTime>,
}

impl ConfigWatcher {
    pub fn new<P: AsRef<Path>>(path: P) -> Self {
        let path = path.as_ref().to_path_buf();
        let last_modified = fs::metadata(&path).and_then(|m| m.modified()).ok();
        Self {
            path,
            last_modified,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns `Some(Ok(config))` when the file has changed and loaded cleanly,
    /// `Some(Err(err))` when changed but invalid, or `None` when unchanged.
    pub fn check_reload(&mut self) -> Option<Result<Config, ConfigError>> {
        let current = fs::metadata(&self.path).and_then(|m| m.modified()).ok()?;
        if self.last_modified == Some(current) {
            return None;
        }
        self.last_modified = Some(current);
        Some(Config::load_from_path(&self.path))
    }

    /// Forces a reload regardless of modification time.
    pub fn force_reload(&mut self) -> Result<Config, ConfigError> {
        let cfg = Config::load_from_path(&self.path)?;
        self.last_modified = fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_example_config() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let path = Path::new(manifest_dir).join("../../config.example.toml");
        let cfg = Config::load_from_path(&path).expect("config.example.toml must be valid");
        assert_eq!(cfg.display.default_hz, 120);
        assert_eq!(cfg.display.saver_hz, 60);
        assert!(cfg.thermal.trigger_temp_c > cfg.thermal.release_temp_c);
        assert!(cfg
            .thermal
            .protected_apps
            .contains(&"com.btpn.dc".to_string()));
        assert!(cfg
            .debloat
            .disable_packages
            .contains(&"com.miui.msa.global".to_string()));
    }

    #[test]
    fn reject_inverted_hysteresis() {
        let mut cfg = Config::default();
        cfg.thermal.trigger_temp_c = 37.0;
        cfg.thermal.release_temp_c = 38.0;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn reject_saver_hz_above_default() {
        let mut cfg = Config::default();
        cfg.display.default_hz = 60;
        cfg.display.saver_hz = 120;
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn parse_profile_case_insensitive() {
        assert_eq!("GAMING".parse::<Profile>().unwrap(), Profile::Gaming);
        assert_eq!(" balanced ".parse::<Profile>().unwrap(), Profile::Balanced);
        assert_eq!("saver".parse::<Profile>().unwrap(), Profile::Saver);
        assert!("turbo".parse::<Profile>().is_err());
    }
}
