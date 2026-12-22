use pocod_config::{DisplayConfig, Profile};
use pocod_sys::{SettingNamespace, SysError, SystemBackend};
use std::time::{Duration, Instant};

const KEY_MIN_HZ: &str = "min_refresh_rate";
const KEY_USER_HZ: &str = "user_refresh_rate";
const KEY_PEAK_HZ: &str = "peak_refresh_rate";

#[derive(Debug, Clone, Default)]
pub struct DisplaySnapshot {
    pub min_refresh_rate: Option<String>,
    pub user_refresh_rate: Option<String>,
    pub peak_refresh_rate: Option<String>,
}

impl DisplaySnapshot {
    pub fn capture<B: SystemBackend>(backend: &B) -> Result<Self, SysError> {
        Ok(Self {
            min_refresh_rate: backend.get_setting(SettingNamespace::System, KEY_MIN_HZ)?,
            user_refresh_rate: backend.get_setting(SettingNamespace::System, KEY_USER_HZ)?,
            peak_refresh_rate: backend.get_setting(SettingNamespace::System, KEY_PEAK_HZ)?,
        })
    }

    pub fn restore<B: SystemBackend>(
        &self,
        backend: &B,
        manage_peak: bool,
    ) -> Result<(), SysError> {
        restore_key(backend, KEY_MIN_HZ, self.min_refresh_rate.as_deref())?;
        restore_key(backend, KEY_USER_HZ, self.user_refresh_rate.as_deref())?;
        if manage_peak {
            restore_key(backend, KEY_PEAK_HZ, self.peak_refresh_rate.as_deref())?;
        }
        Ok(())
    }
}

fn restore_key<B: SystemBackend>(
    backend: &B,
    key: &str,
    original: Option<&str>,
) -> Result<(), SysError> {
    match original {
        Some(val) => backend.put_setting(SettingNamespace::System, key, val),
        None => backend.delete_setting(SettingNamespace::System, key),
    }
}

#[derive(Debug)]
pub struct DisplayController {
    snapshot: Option<DisplaySnapshot>,
    applied_hz: Option<u32>,
    pending_hz: Option<u32>,
    pending_since: Option<Instant>,
}

impl Default for DisplayController {
    fn default() -> Self {
        Self::new()
    }
}

impl DisplayController {
    pub fn new() -> Self {
        Self {
            snapshot: None,
            applied_hz: None,
            pending_hz: None,
            pending_since: None,
        }
    }

    pub fn capture_snapshot<B: SystemBackend>(&mut self, backend: &B) -> Result<(), SysError> {
        if self.snapshot.is_none() {
            self.snapshot = Some(DisplaySnapshot::capture(backend)?);
        }
        Ok(())
    }

    pub fn applied_hz(&self) -> Option<u32> {
        self.applied_hz
    }

    pub fn desired_hz(
        &self,
        cfg: &DisplayConfig,
        profile: Profile,
        foreground_pkg: Option<&str>,
        thermal_drop_hz: bool,
    ) -> u32 {
        match profile {
            Profile::Gaming => cfg.default_hz,
            Profile::Saver => cfg.saver_hz,
            Profile::Balanced => {
                if thermal_drop_hz {
                    return cfg.saver_hz;
                }
                if let Some(pkg) = foreground_pkg {
                    if cfg.high_hz_apps.iter().any(|p| p == pkg) {
                        return cfg.default_hz;
                    }
                    if cfg.low_hz_apps.iter().any(|p| p == pkg) {
                        return cfg.saver_hz;
                    }
                }
                cfg.default_hz
            }
        }
    }

    /// Evaluates the target refresh rate and applies it after `cfg.debounce_ms` stability.
    /// Returns `Ok(Some(new_hz))` when a setting change was written.
    pub fn update<B: SystemBackend>(
        &mut self,
        backend: &B,
        cfg: &DisplayConfig,
        profile: Profile,
        foreground_pkg: Option<&str>,
        thermal_drop_hz: bool,
        now: Instant,
    ) -> Result<Option<u32>, SysError> {
        if !cfg.enabled {
            return Ok(None);
        }

        let target = self.desired_hz(cfg, profile, foreground_pkg, thermal_drop_hz);
        if self.applied_hz == Some(target) {
            self.pending_hz = None;
            self.pending_since = None;
            return Ok(None);
        }

        let debounce = Duration::from_millis(cfg.debounce_ms);
        if self.pending_hz != Some(target) {
            self.pending_hz = Some(target);
            self.pending_since = Some(now);
            if debounce > Duration::ZERO {
                return Ok(None);
            }
        }

        let elapsed = self
            .pending_since
            .map(|t| now.saturating_duration_since(t))
            .unwrap_or_default();

        if elapsed < debounce {
            return Ok(None);
        }

        self.apply_hz(backend, target, cfg.manage_peak_refresh_rate)?;
        self.applied_hz = Some(target);
        self.pending_hz = None;
        self.pending_since = None;
        Ok(Some(target))
    }

    fn apply_hz<B: SystemBackend>(
        &self,
        backend: &B,
        hz: u32,
        manage_peak: bool,
    ) -> Result<(), SysError> {
        let hz_str = hz.to_string();
        backend.put_setting(SettingNamespace::System, KEY_MIN_HZ, &hz_str)?;
        backend.put_setting(SettingNamespace::System, KEY_USER_HZ, &hz_str)?;
        if manage_peak {
            backend.put_setting(SettingNamespace::System, KEY_PEAK_HZ, &hz_str)?;
        }
        Ok(())
    }

    pub fn restore<B: SystemBackend>(
        &mut self,
        backend: &B,
        cfg: &DisplayConfig,
    ) -> Result<(), SysError> {
        if let Some(ref snap) = self.snapshot {
            snap.restore(backend, cfg.manage_peak_refresh_rate)?;
        } else {
            self.apply_hz(backend, cfg.default_hz, cfg.manage_peak_refresh_rate)?;
        }
        self.applied_hz = None;
        self.pending_hz = None;
        self.pending_since = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pocod_sys::mock::MockBackend;

    fn test_cfg() -> DisplayConfig {
        DisplayConfig {
            enabled: true,
            default_hz: 120,
            saver_hz: 60,
            debounce_ms: 1500,
            manage_peak_refresh_rate: true,
            low_hz_apps: vec!["com.whatsapp".to_string()],
            high_hz_apps: vec!["com.instagram.android".to_string()],
        }
    }

    #[test]
    fn debounce_prevents_flicker_and_applies_when_stable() {
        let backend = MockBackend::new();
        let cfg = test_cfg();
        let mut ctrl = DisplayController::new();
        ctrl.capture_snapshot(&backend).unwrap();

        let t0 = Instant::now();
        assert_eq!(
            ctrl.update(
                &backend,
                &cfg,
                Profile::Balanced,
                Some("com.whatsapp"),
                false,
                t0
            )
            .unwrap(),
            None
        );
        assert!(backend.put_setting_calls.borrow().is_empty());

        // Before debounce completes
        let t1 = t0 + Duration::from_millis(1000);
        assert_eq!(
            ctrl.update(
                &backend,
                &cfg,
                Profile::Balanced,
                Some("com.whatsapp"),
                false,
                t1
            )
            .unwrap(),
            None
        );

        // After debounce completes
        let t2 = t0 + Duration::from_millis(1600);
        assert_eq!(
            ctrl.update(
                &backend,
                &cfg,
                Profile::Balanced,
                Some("com.whatsapp"),
                false,
                t2
            )
            .unwrap(),
            Some(60)
        );
        assert_eq!(
            backend
                .get_setting(SettingNamespace::System, KEY_USER_HZ)
                .unwrap()
                .as_deref(),
            Some("60")
        );
        assert_eq!(
            backend
                .get_setting(SettingNamespace::System, KEY_PEAK_HZ)
                .unwrap()
                .as_deref(),
            Some("60")
        );

        // Repeating same target should not write again
        let calls_before = backend.put_setting_calls.borrow().len();
        assert_eq!(
            ctrl.update(
                &backend,
                &cfg,
                Profile::Balanced,
                Some("com.whatsapp"),
                false,
                t2 + Duration::from_secs(5)
            )
            .unwrap(),
            None
        );
        assert_eq!(backend.put_setting_calls.borrow().len(), calls_before);
    }

    #[test]
    fn restore_reverts_original_snapshot() {
        let backend = MockBackend::new();
        backend
            .put_setting(SettingNamespace::System, KEY_MIN_HZ, "60")
            .unwrap();
        backend
            .put_setting(SettingNamespace::System, KEY_USER_HZ, "120")
            .unwrap();

        let cfg = test_cfg();
        let mut ctrl = DisplayController::new();
        ctrl.capture_snapshot(&backend).unwrap();

        let t0 = Instant::now();
        ctrl.update(
            &backend,
            &cfg,
            Profile::Saver,
            Some("com.whatsapp"),
            false,
            t0,
        )
        .unwrap();
        ctrl.update(
            &backend,
            &cfg,
            Profile::Saver,
            Some("com.whatsapp"),
            false,
            t0 + Duration::from_secs(2),
        )
        .unwrap();
        assert_eq!(
            backend
                .get_setting(SettingNamespace::System, KEY_USER_HZ)
                .unwrap()
                .as_deref(),
            Some("60")
        );

        ctrl.restore(&backend, &cfg).unwrap();
        assert_eq!(
            backend
                .get_setting(SettingNamespace::System, KEY_USER_HZ)
                .unwrap()
                .as_deref(),
            Some("120")
        );
        // peak_refresh_rate was unset originally, so restore deletes it
        assert_eq!(
            backend
                .get_setting(SettingNamespace::System, KEY_PEAK_HZ)
                .unwrap(),
            None
        );
    }
}
