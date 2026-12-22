use crate::{SettingNamespace, SysError, SystemBackend};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// In-memory mock implementation of [`SystemBackend`] for unit and integration tests.
#[derive(Debug, Default)]
pub struct MockBackend {
    pub screen_on: RefCell<bool>,
    pub foreground_package: RefCell<Option<String>>,
    pub battery_temp_c: RefCell<f32>,
    pub settings: RefCell<BTreeMap<(String, String), String>>,
    pub installed_packages: RefCell<BTreeSet<String>>,
    pub disabled_packages: RefCell<BTreeSet<String>>,
    pub uninstalled_packages: RefCell<BTreeSet<String>>,
    pub fail_disable_packages: RefCell<BTreeSet<String>>,
    pub fail_uninstall_packages: RefCell<BTreeSet<String>>,
    pub suspended_packages: RefCell<BTreeSet<String>>,
    pub restricted_packages: RefCell<BTreeSet<String>>,
    pub props: RefCell<BTreeMap<String, String>>,
    pub force_stopped: RefCell<Vec<String>>,
    pub put_setting_calls: RefCell<Vec<(String, String, String)>>,
    pub disable_calls: RefCell<Vec<String>>,
    pub enable_calls: RefCell<Vec<String>>,
    pub uninstall_calls: RefCell<Vec<String>>,
    pub install_existing_calls: RefCell<Vec<String>>,
}

impl MockBackend {
    pub fn new() -> Self {
        Self {
            screen_on: RefCell::new(true),
            battery_temp_c: RefCell::new(34.0),
            ..Self::default()
        }
    }

    pub fn set_screen_on(&self, on: bool) {
        *self.screen_on.borrow_mut() = on;
    }

    pub fn set_foreground(&self, pkg: Option<&str>) {
        *self.foreground_package.borrow_mut() = pkg.map(str::to_string);
    }

    pub fn set_temp(&self, temp_c: f32) {
        *self.battery_temp_c.borrow_mut() = temp_c;
    }

    pub fn set_prop(&self, key: &str, value: &str) {
        self.props
            .borrow_mut()
            .insert(key.to_string(), value.to_string());
    }

    pub fn install_package(&self, pkg: &str) {
        self.installed_packages.borrow_mut().insert(pkg.to_string());
    }
}

impl SystemBackend for MockBackend {
    fn is_screen_on(&self) -> Result<bool, SysError> {
        Ok(*self.screen_on.borrow())
    }

    fn get_foreground_package(&self) -> Result<Option<String>, SysError> {
        Ok(self.foreground_package.borrow().clone())
    }

    fn get_battery_temp_c(&self) -> Result<f32, SysError> {
        Ok(*self.battery_temp_c.borrow())
    }

    fn get_setting(&self, ns: SettingNamespace, key: &str) -> Result<Option<String>, SysError> {
        Ok(self
            .settings
            .borrow()
            .get(&(ns.as_str().to_string(), key.to_string()))
            .cloned())
    }

    fn put_setting(&self, ns: SettingNamespace, key: &str, value: &str) -> Result<(), SysError> {
        self.settings
            .borrow_mut()
            .insert((ns.as_str().to_string(), key.to_string()), value.to_string());
        self.put_setting_calls.borrow_mut().push((
            ns.as_str().to_string(),
            key.to_string(),
            value.to_string(),
        ));
        Ok(())
    }

    fn delete_setting(&self, ns: SettingNamespace, key: &str) -> Result<(), SysError> {
        self.settings
            .borrow_mut()
            .remove(&(ns.as_str().to_string(), key.to_string()));
        Ok(())
    }

    fn force_stop(&self, package: &str) -> Result<(), SysError> {
        self.force_stopped.borrow_mut().push(package.to_string());
        Ok(())
    }

    fn list_disabled_packages(&self) -> Result<Vec<String>, SysError> {
        Ok(self.disabled_packages.borrow().iter().cloned().collect())
    }

    fn is_package_installed(&self, package: &str) -> Result<bool, SysError> {
        Ok(self.installed_packages.borrow().contains(package))
    }

    fn disable_package(&self, package: &str) -> Result<(), SysError> {
        if self.fail_disable_packages.borrow().contains(package) {
            return Err(SysError::NonZero {
                cmd: format!("pm disable-user --user 0 {package}"),
                status: Some(255),
                stderr: "java.lang.SecurityException: Cannot disable system packages.".to_string(),
            });
        }
        self.disabled_packages.borrow_mut().insert(package.to_string());
        self.disable_calls.borrow_mut().push(package.to_string());
        Ok(())
    }

    fn enable_package(&self, package: &str) -> Result<(), SysError> {
        self.disabled_packages.borrow_mut().remove(package);
        self.enable_calls.borrow_mut().push(package.to_string());
        Ok(())
    }

    fn uninstall_for_user(&self, package: &str) -> Result<(), SysError> {
        if self.fail_uninstall_packages.borrow().contains(package) {
            return Err(SysError::NonZero {
                cmd: format!("pm uninstall -k --user 0 {package}"),
                status: Some(1),
                stderr: "Failure [only root can delete system app for a particular user]"
                    .to_string(),
            });
        }
        self.installed_packages.borrow_mut().remove(package);
        self.uninstalled_packages.borrow_mut().insert(package.to_string());
        self.uninstall_calls.borrow_mut().push(package.to_string());
        Ok(())
    }

    fn install_existing_for_user(&self, package: &str) -> Result<(), SysError> {
        self.uninstalled_packages.borrow_mut().remove(package);
        self.installed_packages.borrow_mut().insert(package.to_string());
        self.install_existing_calls.borrow_mut().push(package.to_string());
        Ok(())
    }

    fn suspend_package(&self, package: &str) -> Result<(), SysError> {
        self.suspended_packages.borrow_mut().insert(package.to_string());
        Ok(())
    }

    fn unsuspend_package(&self, package: &str) -> Result<(), SysError> {
        self.suspended_packages.borrow_mut().remove(package);
        Ok(())
    }

    fn restrict_background(&self, package: &str) -> Result<(), SysError> {
        self.restricted_packages.borrow_mut().insert(package.to_string());
        Ok(())
    }

    fn allow_background(&self, package: &str) -> Result<(), SysError> {
        self.restricted_packages.borrow_mut().remove(package);
        Ok(())
    }

    fn get_prop(&self, key: &str) -> Result<String, SysError> {
        Ok(self.props.borrow().get(key).cloned().unwrap_or_default())
    }
}
