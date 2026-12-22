use crate::logger::RotatingLogger;
use crate::signal;
use pocod_config::{Config, ConfigWatcher, Profile};
use pocod_debloat::{audit_and_apply, check_ota_and_reapply, restore_managed, DebloatState};
use pocod_display::DisplayController;
use pocod_ipc::{DaemonStatus, IpcServer, Request, Response};
use pocod_sys::SystemBackend;
use pocod_thermal::ThermalGuard;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

const IPC_SLICE_MS: u64 = 200;
const OTA_CHECK_INTERVAL_SECS: u64 = 3600;

pub struct Daemon<B: SystemBackend> {
    backend: B,
    config: Config,
    watcher: ConfigWatcher,
    logger: RotatingLogger,
    display: DisplayController,
    thermal: ThermalGuard,
    debloat_state: DebloatState,
    profile: Profile,
    started_at: Instant,
    last_ota_check: Instant,
    last_screen_on: bool,
    last_foreground: Option<String>,
    last_temp_c: Option<f32>,
}

impl<B: SystemBackend> Daemon<B> {
    pub fn new(backend: B, config_path: PathBuf) -> Result<Self, String> {
        let config = Config::load_from_path(&config_path).map_err(|e| e.to_string())?;
        let watcher = ConfigWatcher::new(&config_path);
        let logger = RotatingLogger::new(&config.general.log_path, config.general.log_max_bytes);
        let debloat_state = DebloatState::load(&config.general.state_path).unwrap_or_default();
        let profile = config.general.default_profile;

        let mut display = DisplayController::new();
        if let Err(err) = display.capture_snapshot(&backend) {
            logger.warn(&format!("failed to capture initial display snapshot: {err}"));
        }

        Ok(Self {
            backend,
            config,
            watcher,
            logger,
            display,
            thermal: ThermalGuard::new(),
            debloat_state,
            profile,
            started_at: Instant::now(),
            last_ota_check: Instant::now(),
            last_screen_on: true,
            last_foreground: None,
            last_temp_c: None,
        })
    }

    pub fn run(&mut self) -> Result<(), String> {
        signal::install_handlers();
        let socket_path = self.config.general.socket_path.clone();
        let ipc = IpcServer::bind(&socket_path).map_err(|e| format!("bind ipc failed: {e}"))?;
        self.logger.info(&format!(
            "pocod started (profile={}, socket={})",
            self.profile,
            ipc.bound_target()
        ));

        self.run_ota_check("startup");

        let mut next_poll = Instant::now();
        while !signal::shutdown_requested() {
            let now = Instant::now();

            // Service any pending IPC connections promptly
            while let Ok(Some(mut conn)) = ipc.try_accept() {
                let req = match conn.read_request() {
                    Ok(r) => r,
                    Err(err) => {
                        let _ = conn.write_response(&Response::Error {
                            message: format!("invalid request: {err}"),
                        });
                        continue;
                    }
                };
                let resp = self.handle_request(req);
                let _ = conn.write_response(&resp);
            }

            if signal::shutdown_requested() {
                break;
            }

            if now >= next_poll {
                self.check_config_reload();
                self.tick(now);

                if now.saturating_duration_since(self.last_ota_check)
                    >= Duration::from_secs(OTA_CHECK_INTERVAL_SECS)
                {
                    self.run_ota_check("periodic");
                    self.last_ota_check = now;
                }

                let interval_ms = if self.last_screen_on {
                    self.config.general.poll_interval_screen_on_ms
                } else {
                    self.config.general.poll_interval_screen_off_ms
                };
                next_poll = Instant::now() + Duration::from_millis(interval_ms);
            }

            let wait = next_poll
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(IPC_SLICE_MS));
            if wait > Duration::ZERO {
                thread::sleep(wait);
            }
        }

        self.shutdown();
        Ok(())
    }

    fn tick(&mut self, now: Instant) {
        let screen_on = match self.backend.is_screen_on() {
            Ok(on) => on,
            Err(err) => {
                self.logger.warn(&format!("screen state read failed: {err}"));
                self.last_screen_on
            }
        };
        self.last_screen_on = screen_on;

        // Avoid expensive dumpsys polling while screen is off
        if !screen_on {
            return;
        }

        let foreground = match self.backend.get_foreground_package() {
            Ok(pkg) => pkg,
            Err(err) => {
                self.logger.warn(&format!("foreground read failed: {err}"));
                self.last_foreground.clone()
            }
        };
        self.last_foreground = foreground.clone();

        let mut thermal_drop_hz = false;
        if let Ok(temp_c) = self.backend.get_battery_temp_c() {
            self.last_temp_c = Some(temp_c);
            match self.thermal.evaluate(
                &self.backend,
                &self.config.thermal,
                temp_c,
                foreground.as_deref(),
                now,
            ) {
                Ok(action) => {
                    thermal_drop_hz = action.drop_hz;
                    if action.transitioned {
                        self.logger.info(&format!(
                            "thermal state -> {} ({temp_c:.1} C)",
                            self.thermal.state().as_str()
                        ));
                    }
                    if !action.stopped_packages.is_empty() {
                        self.logger.info(&format!(
                            "thermal force-stopped: {}",
                            action.stopped_packages.join(", ")
                        ));
                    }
                }
                Err(err) => {
                    self.logger.warn(&format!("thermal evaluation error: {err}"));
                }
            }
        }

        match self.display.update(
            &self.backend,
            &self.config.display,
            self.profile,
            foreground.as_deref(),
            thermal_drop_hz,
            now,
        ) {
            Ok(Some(new_hz)) => {
                self.logger.info(&format!(
                    "refresh rate -> {new_hz}Hz (profile={}, app={})",
                    self.profile,
                    foreground.as_deref().unwrap_or("unknown")
                ));
            }
            Ok(None) => {}
            Err(err) => {
                self.logger.warn(&format!("display update error: {err}"));
            }
        }
    }

    fn run_ota_check(&mut self, reason: &str) {
        match check_ota_and_reapply(
            &self.backend,
            &self.config.debloat,
            &mut self.debloat_state,
        ) {
            Ok(Some(report)) => {
                if let Err(err) = self.debloat_state.save(&self.config.general.state_path) {
                    self.logger.warn(&format!("failed to save debloat state: {err}"));
                }
                self.logger.info(&format!(
                    "debloat audit ({reason}, build={}, ota={}): {} items checked",
                    report.build_incremental,
                    report.ota_detected,
                    report.items.len()
                ));
            }
            Ok(None) => {}
            Err(err) => {
                self.logger.warn(&format!("debloat OTA check ({reason}) failed: {err}"));
            }
        }
    }

    fn check_config_reload(&mut self) {
        if let Some(result) = self.watcher.check_reload() {
            match result {
                Ok(new_cfg) => {
                    self.logger
                        .update_config(&new_cfg.general.log_path, new_cfg.general.log_max_bytes);
                    self.config = new_cfg;
                    self.logger.info("config reloaded (file changed)");
                }
                Err(err) => {
                    self.logger.warn(&format!("config reload ignored: {err}"));
                }
            }
        }
    }

    fn handle_request(&mut self, req: Request) -> Response {
        match req {
            Request::Status => Response::Status(DaemonStatus {
                profile: self.profile,
                screen_on: self.last_screen_on,
                foreground_package: self.last_foreground.clone(),
                battery_temp_c: self.last_temp_c,
                thermal_state: self.thermal.state().as_str().to_string(),
                applied_hz: self.display.applied_hz(),
                build_incremental: self.debloat_state.last_build_incremental.clone(),
                managed_disabled_count: self.debloat_state.disabled_by_pocod.len(),
                uptime_secs: self.started_at.elapsed().as_secs(),
            }),
            Request::SetProfile { profile } => {
                self.profile = profile;
                self.logger
                    .info(&format!("profile changed via IPC -> {profile}"));
                Response::Message {
                    message: format!("profile set to {profile}"),
                }
            }
            Request::ReloadConfig => match self.watcher.force_reload() {
                Ok(new_cfg) => {
                    self.logger
                        .update_config(&new_cfg.general.log_path, new_cfg.general.log_max_bytes);
                    self.config = new_cfg;
                    self.logger.info("config reloaded via IPC");
                    Response::Message {
                        message: "config reloaded".to_string(),
                    }
                }
                Err(err) => Response::Error {
                    message: format!("reload failed: {err}"),
                },
            },
            Request::Debloat { dry_run } => match audit_and_apply(
                &self.backend,
                &self.config.debloat,
                &mut self.debloat_state,
                dry_run,
            ) {
                Ok(report) => {
                    if !dry_run {
                        let _ = self.debloat_state.save(&self.config.general.state_path);
                    }
                    Response::Debloat(report)
                }
                Err(err) => Response::Error {
                    message: format!("debloat failed: {err}"),
                },
            },
            Request::Restore => {
                let mut err_msgs = Vec::new();
                if let Err(err) = self.display.restore(&self.backend, &self.config.display) {
                    err_msgs.push(format!("display restore: {err}"));
                }
                let restored = match restore_managed(&self.backend, &mut self.debloat_state) {
                    Ok(items) => {
                        let _ = self.debloat_state.save(&self.config.general.state_path);
                        items
                    }
                    Err(err) => {
                        err_msgs.push(format!("debloat restore: {err}"));
                        Vec::new()
                    }
                };
                if err_msgs.is_empty() {
                    self.logger
                        .info(&format!("restored display and {} packages", restored.len()));
                    Response::Restored { items: restored }
                } else {
                    Response::Error {
                        message: err_msgs.join("; "),
                    }
                }
            }
            Request::Stop => {
                self.logger.info("stop requested via IPC");
                signal::request_shutdown();
                Response::Message {
                    message: "pocod shutting down".to_string(),
                }
            }
        }
    }

    fn shutdown(&mut self) {
        if let Err(err) = self.display.restore(&self.backend, &self.config.display) {
            self.logger
                .warn(&format!("failed to restore display on shutdown: {err}"));
        }
        self.logger.info("pocod stopped cleanly");
    }
}
