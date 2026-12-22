use pocod_config::DebloatConfig;
use pocod_sys::{SysError, SystemBackend};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use thiserror::Error;

const PROP_BUILD_INCREMENTAL: &str = "ro.build.version.incremental";

#[derive(Debug, Error)]
pub enum DebloatError {
    #[error(transparent)]
    Sys(#[from] SysError),
    #[error("state file error: {0}")]
    StateIo(#[from] std::io::Error),
    #[error("state serialize error: {0}")]
    StateSer(#[from] toml::ser::Error),
    #[error("state parse error: {0}")]
    StateDe(#[from] toml::de::Error),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DebloatState {
    pub last_build_incremental: Option<String>,
    pub disabled_by_pocod: Vec<String>,
}

impl DebloatState {
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self, DebloatError> {
        let p = path.as_ref();
        if !p.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(p)?;
        let state = toml::from_str(&raw)?;
        Ok(state)
    }

    pub fn save<P: AsRef<Path>>(&self, path: P) -> Result<(), DebloatError> {
        let p = path.as_ref();
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let raw = toml::to_string_pretty(self)?;
        fs::write(p, raw)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageStatus {
    DisabledNow,
    WouldDisable,
    AlreadyDisabled,
    NotInstalled,
    ReEnabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageReport {
    pub package: String,
    pub status: PackageStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DebloatReport {
    pub dry_run: bool,
    pub build_incremental: String,
    pub ota_detected: bool,
    pub items: Vec<PackageReport>,
}

pub fn audit_and_apply<B: SystemBackend>(
    backend: &B,
    cfg: &DebloatConfig,
    state: &mut DebloatState,
    dry_run: bool,
) -> Result<DebloatReport, DebloatError> {
    let current_build = backend.get_prop(PROP_BUILD_INCREMENTAL).unwrap_or_default();
    let ota_detected = !current_build.is_empty()
        && state
            .last_build_incremental
            .as_deref()
            .is_some_and(|prev| prev != current_build);

    let disabled_set: BTreeSet<String> = backend.list_disabled_packages()?.into_iter().collect();
    let mut managed_set: BTreeSet<String> = state.disabled_by_pocod.iter().cloned().collect();
    let mut items = Vec::with_capacity(cfg.disable_packages.len());

    for pkg in &cfg.disable_packages {
        if disabled_set.contains(pkg) {
            items.push(PackageReport {
                package: pkg.clone(),
                status: PackageStatus::AlreadyDisabled,
            });
            continue;
        }
        if !backend.is_package_installed(pkg)? {
            items.push(PackageReport {
                package: pkg.clone(),
                status: PackageStatus::NotInstalled,
            });
            continue;
        }

        if dry_run {
            items.push(PackageReport {
                package: pkg.clone(),
                status: PackageStatus::WouldDisable,
            });
        } else {
            backend.disable_package(pkg)?;
            managed_set.insert(pkg.clone());
            items.push(PackageReport {
                package: pkg.clone(),
                status: PackageStatus::DisabledNow,
            });
        }
    }

    if !dry_run {
        if !current_build.is_empty() {
            state.last_build_incremental = Some(current_build.clone());
        }
        state.disabled_by_pocod = managed_set.into_iter().collect();
    }

    Ok(DebloatReport {
        dry_run,
        build_incremental: current_build,
        ota_detected,
        items,
    })
}

/// Checks whether HyperOS build incremental changed since last run and re-audits if enabled.
pub fn check_ota_and_reapply<B: SystemBackend>(
    backend: &B,
    cfg: &DebloatConfig,
    state: &mut DebloatState,
) -> Result<Option<DebloatReport>, DebloatError> {
    if !cfg.enabled || !cfg.auto_recheck_on_ota {
        return Ok(None);
    }
    let current_build = backend.get_prop(PROP_BUILD_INCREMENTAL).unwrap_or_default();
    if current_build.is_empty() {
        return Ok(None);
    }
    if state.last_build_incremental.as_deref() == Some(current_build.as_str()) {
        return Ok(None);
    }
    let report = audit_and_apply(backend, cfg, state, false)?;
    Ok(Some(report))
}

/// Re-enables only packages recorded as disabled by `pocod`.
pub fn restore_managed<B: SystemBackend>(
    backend: &B,
    state: &mut DebloatState,
) -> Result<Vec<PackageReport>, DebloatError> {
    let mut restored = Vec::new();
    for pkg in state.disabled_by_pocod.drain(..) {
        backend.enable_package(&pkg)?;
        restored.push(PackageReport {
            package: pkg,
            status: PackageStatus::ReEnabled,
        });
    }
    Ok(restored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pocod_sys::mock::MockBackend;

    #[test]
    fn dry_run_does_not_disable_and_restore_only_managed() {
        let backend = MockBackend::new();
        backend.set_prop(PROP_BUILD_INCREMENTAL, "OS2.0.100.0");
        backend.install_package("com.miui.msa.global");
        backend.install_package("com.miui.analytics");
        // Manually disabled by user before pocod ran
        backend
            .disabled_packages
            .borrow_mut()
            .insert("com.user.disabled".to_string());

        let cfg = DebloatConfig {
            enabled: true,
            auto_recheck_on_ota: true,
            disable_packages: vec![
                "com.miui.msa.global".to_string(),
                "com.miui.analytics".to_string(),
                "com.missing.app".to_string(),
            ],
        };

        let mut state = DebloatState::default();
        let dry = audit_and_apply(&backend, &cfg, &mut state, true).unwrap();
        assert!(dry.dry_run);
        assert!(backend.disable_calls.borrow().is_empty());
        assert_eq!(dry.items[0].status, PackageStatus::WouldDisable);
        assert_eq!(dry.items[2].status, PackageStatus::NotInstalled);

        let real = audit_and_apply(&backend, &cfg, &mut state, false).unwrap();
        assert!(!real.dry_run);
        assert_eq!(state.disabled_by_pocod.len(), 2);
        assert_eq!(
            state.last_build_incremental.as_deref(),
            Some("OS2.0.100.0")
        );

        // Same build -> no OTA re-audit
        assert!(check_ota_and_reapply(&backend, &cfg, &mut state)
            .unwrap()
            .is_none());

        // Simulated OTA build change re-enables msa -> check_ota_and_reapply catches it
        backend.set_prop(PROP_BUILD_INCREMENTAL, "OS2.0.105.0");
        backend.enable_package("com.miui.msa.global").unwrap();
        let ota_report = check_ota_and_reapply(&backend, &cfg, &mut state)
            .unwrap()
            .expect("OTA report expected");
        assert!(ota_report.ota_detected);
        assert!(backend
            .disabled_packages
            .borrow()
            .contains("com.miui.msa.global"));

        // Restore re-enables only pocod-managed packages, preserving user's manual disable
        let restored = restore_managed(&backend, &mut state).unwrap();
        assert_eq!(restored.len(), 2);
        assert!(backend
            .disabled_packages
            .borrow()
            .contains("com.user.disabled"));
        assert!(state.disabled_by_pocod.is_empty());
    }
}
