pub mod mock;
pub mod parser;

use std::process::Command;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SysError {
    #[error("failed to execute `{cmd}`: {source}")]
    Spawn {
        cmd: String,
        #[source]
        source: std::io::Error,
    },
    #[error("command `{cmd}` exited with status {status:?}: {stderr}")]
    NonZero {
        cmd: String,
        status: Option<i32>,
        stderr: String,
    },
    #[error("failed to parse output of `{cmd}`: {reason}")]
    Parse { cmd: String, reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingNamespace {
    System,
    Global,
    Secure,
}

impl SettingNamespace {
    pub fn as_str(self) -> &'static str {
        match self {
            SettingNamespace::System => "system",
            SettingNamespace::Global => "global",
            SettingNamespace::Secure => "secure",
        }
    }
}

/// Abstraction over Android non-root shell commands (uid 2000).
/// Allows deterministic host-side testing via [`mock::MockBackend`].
pub trait SystemBackend {
    fn is_screen_on(&self) -> Result<bool, SysError>;
    fn get_foreground_package(&self) -> Result<Option<String>, SysError>;
    fn get_battery_temp_c(&self) -> Result<f32, SysError>;

    fn get_setting(&self, ns: SettingNamespace, key: &str) -> Result<Option<String>, SysError>;
    fn put_setting(&self, ns: SettingNamespace, key: &str, value: &str) -> Result<(), SysError>;
    fn delete_setting(&self, ns: SettingNamespace, key: &str) -> Result<(), SysError>;

    fn force_stop(&self, package: &str) -> Result<(), SysError>;
    fn list_disabled_packages(&self) -> Result<Vec<String>, SysError>;
    fn is_package_installed(&self, package: &str) -> Result<bool, SysError>;
    fn disable_package(&self, package: &str) -> Result<(), SysError>;
    fn enable_package(&self, package: &str) -> Result<(), SysError>;
    fn uninstall_for_user(&self, package: &str) -> Result<(), SysError>;
    fn install_existing_for_user(&self, package: &str) -> Result<(), SysError>;
    fn suspend_package(&self, package: &str) -> Result<(), SysError>;
    fn unsuspend_package(&self, package: &str) -> Result<(), SysError>;
    fn restrict_background(&self, package: &str) -> Result<(), SysError>;
    fn allow_background(&self, package: &str) -> Result<(), SysError>;

    fn get_prop(&self, key: &str) -> Result<String, SysError>;
}

/// Executes real Android shell commands (`dumpsys`, `settings`, `am`, `pm`, `getprop`).
#[derive(Debug, Default, Clone)]
pub struct ShellBackend;

impl ShellBackend {
    pub fn new() -> Self {
        Self
    }

    fn run(&self, program: &str, args: &[&str]) -> Result<String, SysError> {
        let cmd_display = format!("{program} {}", args.join(" "));
        let output = Command::new(program)
            .args(args)
            .output()
            .map_err(|source| SysError::Spawn {
                cmd: cmd_display.clone(),
                source,
            })?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
            let detail = if !stderr.is_empty() { stderr } else { stdout };
            return Err(SysError::NonZero {
                cmd: cmd_display,
                status: output.status.code(),
                stderr: detail,
            });
        }

        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl SystemBackend for ShellBackend {
    fn is_screen_on(&self) -> Result<bool, SysError> {
        let out = self.run("dumpsys", &["power"])?;
        if let Some(on) = parser::parse_screen_on(&out) {
            return Ok(on);
        }
        let win_out = self.run("dumpsys", &["window", "displays"])?;
        parser::parse_screen_on(&win_out).ok_or_else(|| SysError::Parse {
            cmd: "dumpsys power".to_string(),
            reason: "could not determine screen state".to_string(),
        })
    }

    fn get_foreground_package(&self) -> Result<Option<String>, SysError> {
        let out = self.run("dumpsys", &["activity", "activities"])?;
        Ok(parser::parse_foreground_package(&out))
    }

    fn get_battery_temp_c(&self) -> Result<f32, SysError> {
        let out = self.run("dumpsys", &["battery"])?;
        parser::parse_battery_temp_c(&out).ok_or_else(|| SysError::Parse {
            cmd: "dumpsys battery".to_string(),
            reason: "missing `temperature` field".to_string(),
        })
    }

    fn get_setting(&self, ns: SettingNamespace, key: &str) -> Result<Option<String>, SysError> {
        let out = self.run("settings", &["get", ns.as_str(), key])?;
        let trimmed = out.trim();
        if trimmed.is_empty() || trimmed == "null" {
            Ok(None)
        } else {
            Ok(Some(trimmed.to_string()))
        }
    }

    fn put_setting(&self, ns: SettingNamespace, key: &str, value: &str) -> Result<(), SysError> {
        self.run("settings", &["put", ns.as_str(), key, value])?;
        Ok(())
    }

    fn delete_setting(&self, ns: SettingNamespace, key: &str) -> Result<(), SysError> {
        self.run("settings", &["delete", ns.as_str(), key])?;
        Ok(())
    }

    fn force_stop(&self, package: &str) -> Result<(), SysError> {
        self.run("am", &["force-stop", package])?;
        Ok(())
    }

    fn list_disabled_packages(&self) -> Result<Vec<String>, SysError> {
        let out = self.run("pm", &["list", "packages", "-d", "--user", "0"])?;
        Ok(parser::parse_package_list(&out))
    }

    fn is_package_installed(&self, package: &str) -> Result<bool, SysError> {
        let out = self.run("pm", &["list", "packages", "--user", "0", package])?;
        let target = format!("package:{package}");
        Ok(out.lines().any(|line| line.trim() == target))
    }

    fn disable_package(&self, package: &str) -> Result<(), SysError> {
        self.run("pm", &["disable-user", "--user", "0", package])?;
        Ok(())
    }

    fn enable_package(&self, package: &str) -> Result<(), SysError> {
        self.run("pm", &["enable", "--user", "0", package])?;
        Ok(())
    }

    fn uninstall_for_user(&self, package: &str) -> Result<(), SysError> {
        self.run("pm", &["uninstall", "-k", "--user", "0", package])?;
        Ok(())
    }

    fn install_existing_for_user(&self, package: &str) -> Result<(), SysError> {
        self.run("cmd", &["package", "install-existing", "--user", "0", package])?;
        Ok(())
    }

    fn suspend_package(&self, package: &str) -> Result<(), SysError> {
        self.run("pm", &["suspend", "--user", "0", package])?;
        Ok(())
    }

    fn unsuspend_package(&self, package: &str) -> Result<(), SysError> {
        self.run("pm", &["unsuspend", "--user", "0", package])?;
        Ok(())
    }

    fn restrict_background(&self, package: &str) -> Result<(), SysError> {
        self.run(
            "cmd",
            &["appops", "set", package, "RUN_ANY_IN_BACKGROUND", "ignore"],
        )?;
        let _ = self.run(
            "cmd",
            &["appops", "set", package, "RUN_IN_BACKGROUND", "ignore"],
        );
        Ok(())
    }

    fn allow_background(&self, package: &str) -> Result<(), SysError> {
        self.run(
            "cmd",
            &["appops", "set", package, "RUN_ANY_IN_BACKGROUND", "default"],
        )?;
        let _ = self.run(
            "cmd",
            &["appops", "set", package, "RUN_IN_BACKGROUND", "default"],
        );
        Ok(())
    }

    fn get_prop(&self, key: &str) -> Result<String, SysError> {
        let out = self.run("getprop", &[key])?;
        Ok(out.trim().to_string())
    }
}
