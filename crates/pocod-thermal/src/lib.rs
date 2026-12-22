use pocod_config::ThermalConfig;
use pocod_sys::{SysError, SystemBackend};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThermalState {
    Normal,
    Throttled,
}

impl ThermalState {
    pub fn as_str(self) -> &'static str {
        match self {
            ThermalState::Normal => "normal",
            ThermalState::Throttled => "throttled",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ThermalAction {
    pub state: Option<ThermalState>,
    pub transitioned: bool,
    pub drop_hz: bool,
    pub stopped_packages: Vec<String>,
}

#[derive(Debug)]
pub struct ThermalGuard {
    state: ThermalState,
    last_force_stop_at: Option<Instant>,
}

impl Default for ThermalGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl ThermalGuard {
    pub fn new() -> Self {
        Self {
            state: ThermalState::Normal,
            last_force_stop_at: None,
        }
    }

    pub fn state(&self) -> ThermalState {
        self.state
    }

    /// Evaluates battery temperature using two-threshold hysteresis.
    /// When throttled, force-stops non-protected background candidates (respecting cooldown)
    /// and recommends dropping refresh rate unless foreground app is in `gaming_apps`.
    pub fn evaluate<B: SystemBackend>(
        &mut self,
        backend: &B,
        cfg: &ThermalConfig,
        temp_c: f32,
        foreground_pkg: Option<&str>,
        now: Instant,
    ) -> Result<ThermalAction, SysError> {
        if !cfg.enabled {
            return Ok(ThermalAction {
                state: Some(ThermalState::Normal),
                transitioned: false,
                drop_hz: false,
                stopped_packages: Vec::new(),
            });
        }

        let prev = self.state;
        match self.state {
            ThermalState::Normal if temp_c >= cfg.trigger_temp_c => {
                self.state = ThermalState::Throttled;
            }
            ThermalState::Throttled if temp_c <= cfg.release_temp_c => {
                self.state = ThermalState::Normal;
            }
            _ => {}
        }

        let transitioned = self.state != prev;
        let mut stopped_packages = Vec::new();
        let mut drop_hz = false;

        if self.state == ThermalState::Throttled {
            let fg_is_gaming = foreground_pkg
                .map(|fg| cfg.gaming_apps.iter().any(|g| g == fg))
                .unwrap_or(false);
            drop_hz = cfg.drop_hz_on_throttle && !fg_is_gaming;

            let cooldown = Duration::from_secs(cfg.force_stop_cooldown_secs);
            let cooldown_ok = self
                .last_force_stop_at
                .map(|last| now.saturating_duration_since(last) >= cooldown)
                .unwrap_or(true);

            if transitioned || cooldown_ok {
                for pkg in &cfg.force_stop_candidates {
                    let is_protected = cfg.protected_apps.iter().any(|p| p == pkg);
                    let is_foreground = foreground_pkg == Some(pkg.as_str());
                    if is_protected || is_foreground {
                        continue;
                    }
                    backend.force_stop(pkg)?;
                    stopped_packages.push(pkg.clone());
                }
                if !stopped_packages.is_empty() {
                    self.last_force_stop_at = Some(now);
                }
            }
        }

        Ok(ThermalAction {
            state: Some(self.state),
            transitioned,
            drop_hz,
            stopped_packages,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pocod_sys::mock::MockBackend;

    fn test_cfg() -> ThermalConfig {
        ThermalConfig {
            enabled: true,
            trigger_temp_c: 40.0,
            release_temp_c: 37.5,
            force_stop_cooldown_secs: 60,
            drop_hz_on_throttle: true,
            protected_apps: vec!["com.btpn.dc".to_string(), "com.whatsapp".to_string()],
            gaming_apps: vec!["com.mobile.legends".to_string()],
            force_stop_candidates: vec![
                "com.btpn.dc".to_string(), // must never be stopped (protected)
                "com.facebook.katana".to_string(),
                "com.shopee.id".to_string(),
            ],
        }
    }

    #[test]
    fn hysteresis_protects_bank_and_gaming_apps() {
        let backend = MockBackend::new();
        let cfg = test_cfg();
        let mut guard = ThermalGuard::new();
        let t0 = Instant::now();

        // Below trigger
        let a1 = guard
            .evaluate(&backend, &cfg, 39.5, Some("com.whatsapp"), t0)
            .unwrap();
        assert_eq!(guard.state(), ThermalState::Normal);
        assert!(!a1.drop_hz);
        assert!(a1.stopped_packages.is_empty());

        // Cross trigger while Shopee is foreground -> Shopee and protected Jenius skipped
        let a2 = guard
            .evaluate(&backend, &cfg, 40.2, Some("com.shopee.id"), t0 + Duration::from_secs(5))
            .unwrap();
        assert_eq!(guard.state(), ThermalState::Throttled);
        assert!(a2.transitioned);
        assert!(a2.drop_hz);
        assert_eq!(a2.stopped_packages, vec!["com.facebook.katana"]);

        // Stay throttled in deadband (38.5 C) while gaming -> do not drop Hz
        let a3 = guard
            .evaluate(
                &backend,
                &cfg,
                38.5,
                Some("com.mobile.legends"),
                t0 + Duration::from_secs(10),
            )
            .unwrap();
        assert_eq!(guard.state(), ThermalState::Throttled);
        assert!(!a3.transitioned);
        assert!(!a3.drop_hz);
        // Cooldown prevents re-stopping immediately
        assert!(a3.stopped_packages.is_empty());

        // Drop below release threshold -> return to Normal
        let a4 = guard
            .evaluate(&backend, &cfg, 37.5, Some("com.whatsapp"), t0 + Duration::from_secs(20))
            .unwrap();
        assert_eq!(guard.state(), ThermalState::Normal);
        assert!(a4.transitioned);
        assert!(!a4.drop_hz);
    }
}
