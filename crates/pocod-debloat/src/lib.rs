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
    #[serde(default)]
    pub disabled_by_pocod: Vec<String>,
    #[serde(default)]
    pub uninstalled_by_pocod: Vec<String>,
    #[serde(default)]
    pub restricted_by_pocod: Vec<String>,
}

impl DebloatState {
    pub fn managed_count(&self) -> usize {
        self.disabled_by_pocod.len()
            + self.uninstalled_by_pocod.len()
            + self.restricted_by_pocod.len()
    }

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
    UninstalledForUser,
    RestrictedBg,
    WouldDisable,
    AlreadyDisabled,
    NotInstalled,
    ReEnabled,
    ReInstalled,
    Unrestricted,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageReport {
    pub package: String,
    pub status: PackageStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DebloatReport {
    pub dry_run: bool,
    pub build_incremental: String,
    pub ota_detected: bool,
    pub items: Vec<PackageReport>,
}

fn is_cannot_disable_system_error(err: &SysError) -> bool {
    let msg = err.to_string();
    msg.contains("Cannot disable system packages") || msg.contains("SecurityException")
}

fn short_error_detail(err: &SysError) -> String {
    let raw = match err {
        SysError::NonZero { stderr, .. } if !stderr.is_empty() => stderr.as_str(),
        _ => return err.to_string().chars().take(140).collect(),
    };
    raw.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("at "))
        .unwrap_or(raw)
        .chars()
        .take(140)
        .collect()
}

/// Applies non-root fallback when HyperOS blocks both `pm disable-user` and `pm uninstall --user 0`:
/// suspends the package, ignores background execution via `appops`, and force-stops it.
fn apply_restrict_fallback<B: SystemBackend>(backend: &B, pkg: &str) -> Result<String, SysError> {
    let mut actions = Vec::new();
    let suspend_res = backend.suspend_package(pkg);
    if suspend_res.is_ok() {
        actions.push("suspend");
    }
    let appops_res = backend.restrict_background(pkg);
    if appops_res.is_ok() {
        actions.push("appops");
    }
    if backend.force_stop(pkg).is_ok() {
        actions.push("force-stop");
    }

    if actions.contains(&"suspend") || actions.contains(&"appops") {
        Ok(actions.join("+"))
    } else if let Err(err) = appops_res {
        Err(err)
    } else if let Err(err) = suspend_res {
        Err(err)
    } else {
        Ok("force-stop".to_string())
    }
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
    let mut managed_disabled: BTreeSet<String> = state.disabled_by_pocod.iter().cloned().collect();
    let mut managed_uninstalled: BTreeSet<String> =
        state.uninstalled_by_pocod.iter().cloned().collect();
    let mut managed_restricted: BTreeSet<String> =
        state.restricted_by_pocod.iter().cloned().collect();
    let mut items = Vec::with_capacity(cfg.disable_packages.len());

    for pkg in &cfg.disable_packages {
        if disabled_set.contains(pkg) {
            items.push(PackageReport {
                package: pkg.clone(),
                status: PackageStatus::AlreadyDisabled,
                detail: None,
            });
            continue;
        }
        if !backend.is_package_installed(pkg)? {
            items.push(PackageReport {
                package: pkg.clone(),
                status: PackageStatus::NotInstalled,
                detail: None,
            });
            continue;
        }

        if dry_run {
            items.push(PackageReport {
                package: pkg.clone(),
                status: PackageStatus::WouldDisable,
                detail: None,
            });
            continue;
        }

        match backend.disable_package(pkg) {
            Ok(()) => {
                managed_disabled.insert(pkg.clone());
                items.push(PackageReport {
                    package: pkg.clone(),
                    status: PackageStatus::DisabledNow,
                    detail: None,
                });
            }
            Err(err) if is_cannot_disable_system_error(&err) => {
                // Tier 2: Try `pm uninstall -k --user 0` (reversible via `install-existing`).
                match backend.uninstall_for_user(pkg) {
                    Ok(()) => {
                        managed_uninstalled.insert(pkg.clone());
                        items.push(PackageReport {
                            package: pkg.clone(),
                            status: PackageStatus::UninstalledForUser,
                            detail: None,
                        });
                    }
                    Err(uerr) => {
                        // Tier 3 (HyperOS 4): `pm suspend` + `appops ignore` + `am force-stop`.
                        match apply_restrict_fallback(backend, pkg) {
                            Ok(mode) => {
                                managed_restricted.insert(pkg.clone());
                                items.push(PackageReport {
                                    package: pkg.clone(),
                                    status: PackageStatus::RestrictedBg,
                                    detail: Some(mode),
                                });
                            }
                            Err(_) => {
                                items.push(PackageReport {
                                    package: pkg.clone(),
                                    status: PackageStatus::Failed,
                                    detail: Some(short_error_detail(&uerr)),
                                });
                            }
                        }
                    }
                }
            }
            Err(err) => {
                items.push(PackageReport {
                    package: pkg.clone(),
                    status: PackageStatus::Failed,
                    detail: Some(short_error_detail(&err)),
                });
            }
        }
    }

    if !dry_run {
        if !current_build.is_empty() {
            state.last_build_incremental = Some(current_build.clone());
        }
        state.disabled_by_pocod = managed_disabled.into_iter().collect();
        state.uninstalled_by_pocod = managed_uninstalled.into_iter().collect();
        state.restricted_by_pocod = managed_restricted.into_iter().collect();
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

/// Re-enables / re-installs / unrestricts only packages recorded as modified by `pocod`.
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
            detail: None,
        });
    }
    for pkg in state.uninstalled_by_pocod.drain(..) {
        backend.install_existing_for_user(&pkg)?;
        restored.push(PackageReport {
            package: pkg,
            status: PackageStatus::ReInstalled,
            detail: None,
        });
    }
    for pkg in state.restricted_by_pocod.drain(..) {
        let _ = backend.unsuspend_package(&pkg);
        let _ = backend.allow_background(&pkg);
        restored.push(PackageReport {
            package: pkg,
            status: PackageStatus::Unrestricted,
            detail: None,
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

        assert!(check_ota_and_reapply(&backend, &cfg, &mut state)
            .unwrap()
            .is_none());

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

        let restored = restore_managed(&backend, &mut state).unwrap();
        assert_eq!(restored.len(), 2);
        assert!(backend
            .disabled_packages
            .borrow()
            .contains("com.user.disabled"));
        assert!(state.disabled_by_pocod.is_empty());
    }

    #[test]
    fn falls_back_through_uninstall_and_suspend_appops_on_hyperos4() {
        let backend = MockBackend::new();
        backend.set_prop(PROP_BUILD_INCREMENTAL, "OS4.0.1.0.XOJIDXM");
        backend.install_package("com.miui.msa.global");
        backend.install_package("com.miui.analytics");
        backend.install_package("com.miui.android.fashiongallery");

        // msa: blocks disable AND uninstall -> must fall back to suspend+appops+force-stop
        backend
            .fail_disable_packages
            .borrow_mut()
            .insert("com.miui.msa.global".to_string());
        backend
            .fail_uninstall_packages
            .borrow_mut()
            .insert("com.miui.msa.global".to_string());

        // analytics: blocks disable only -> must fall back to uninstall_for_user
        backend
            .fail_disable_packages
            .borrow_mut()
            .insert("com.miui.analytics".to_string());

        let cfg = DebloatConfig {
            enabled: true,
            auto_recheck_on_ota: true,
            disable_packages: vec![
                "com.miui.msa.global".to_string(),
                "com.miui.analytics".to_string(),
                "com.miui.android.fashiongallery".to_string(),
            ],
        };

        let mut state = DebloatState::default();
        let report = audit_and_apply(&backend, &cfg, &mut state, false).unwrap();
        assert_eq!(report.items[0].status, PackageStatus::RestrictedBg);
        assert_eq!(
            report.items[0].detail.as_deref(),
            Some("suspend+appops+force-stop")
        );
        assert_eq!(report.items[1].status, PackageStatus::UninstalledForUser);
        assert_eq!(report.items[2].status, PackageStatus::DisabledNow);
        assert_eq!(state.managed_count(), 3);
        assert!(backend
            .suspended_packages
            .borrow()
            .contains("com.miui.msa.global"));
        assert!(backend
            .restricted_packages
            .borrow()
            .contains("com.miui.msa.global"));

        let restored = restore_managed(&backend, &mut state).unwrap();
        assert_eq!(restored.len(), 3);
        assert_eq!(state.managed_count(), 0);
        assert!(!backend
            .suspended_packages
            .borrow()
            .contains("com.miui.msa.global"));
        assert!(!backend
            .restricted_packages
            .borrow()
            .contains("com.miui.msa.global"));
        assert_eq!(
            backend.install_existing_calls.borrow().as_slice(),
            &["com.miui.analytics".to_string()]
        );
        assert_eq!(
            backend.enable_calls.borrow().as_slice(),
            &["com.miui.android.fashiongallery".to_string()]
        );
    }
}
