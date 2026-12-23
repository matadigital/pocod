mod daemon;
mod logger;
mod signal;

use daemon::Daemon;
use pocod_config::{Config, Profile};
use pocod_debloat::{audit_and_apply, restore_managed, DebloatState};
use pocod_display::DisplayController;
use pocod_ipc::{send_request, Request, Response};
use pocod_sys::ShellBackend;
use std::env;
use std::path::PathBuf;
use std::process;

const DEFAULT_CONFIG_PATH: &str = "/data/local/tmp/config.toml";
const DEFAULT_SOCKET_PATH: &str = "/data/local/tmp/pocod.sock";

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        print_usage();
        return;
    }

    let result = match args[0].as_str() {
        "daemon" => run_daemon(&args[1..]),
        "status" => run_ipc_command(&args[1..], Request::Status),
        "profile" => run_profile(&args[1..]),
        "reload" => run_ipc_command(&args[1..], Request::ReloadConfig),
        "debloat" => run_debloat(&args[1..]),
        "restore" => run_restore(&args[1..]),
        "stop" => run_ipc_command(&args[1..], Request::Stop),
        other => Err(format!("unknown command '{other}'\n")),
    };

    if let Err(err) = result {
        eprintln!("error: {err}");
        print_usage();
        process::exit(1);
    }
}

fn run_daemon(args: &[String]) -> Result<(), String> {
    let config_path = find_flag_value(args, "--config")
        .unwrap_or_else(|| DEFAULT_CONFIG_PATH.to_string());
    let mut daemon = Daemon::new(ShellBackend::new(), PathBuf::from(config_path))?;
    daemon.run()
}

fn run_profile(args: &[String]) -> Result<(), String> {
    let profile_arg = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .ok_or_else(|| "missing profile name (expected: balanced, gaming, saver)".to_string())?;
    let profile: Profile = profile_arg.parse()?;
    run_ipc_command(args, Request::SetProfile { profile })
}

fn run_debloat(args: &[String]) -> Result<(), String> {
    let dry_run = args.iter().any(|a| a == "--dry-run");
    let socket = find_flag_value(args, "--socket")
        .unwrap_or_else(|| DEFAULT_SOCKET_PATH.to_string());

    if let Ok(resp) = send_request(&socket, &Request::Debloat { dry_run }) {
        print_response(&resp);
        return Ok(());
    }

    // Fallback to standalone execution when daemon is not running
    let config_path = find_flag_value(args, "--config")
        .unwrap_or_else(|| DEFAULT_CONFIG_PATH.to_string());
    let cfg = Config::load_from_path(&config_path).map_err(|e| e.to_string())?;
    let mut state = DebloatState::load(&cfg.general.state_path).unwrap_or_default();
    let backend = ShellBackend::new();
    let report = audit_and_apply(&backend, &cfg.debloat, &mut state, dry_run)
        .map_err(|e| e.to_string())?;
    if !dry_run {
        state
            .save(&cfg.general.state_path)
            .map_err(|e| e.to_string())?;
    }
    print_response(&Response::Debloat(report));
    Ok(())
}

fn run_restore(args: &[String]) -> Result<(), String> {
    let socket = find_flag_value(args, "--socket")
        .unwrap_or_else(|| DEFAULT_SOCKET_PATH.to_string());

    if let Ok(resp) = send_request(&socket, &Request::Restore) {
        print_response(&resp);
        return Ok(());
    }

    // Fallback to standalone restore when daemon is not running
    let config_path = find_flag_value(args, "--config")
        .unwrap_or_else(|| DEFAULT_CONFIG_PATH.to_string());
    let cfg = Config::load_from_path(&config_path).map_err(|e| e.to_string())?;
    let mut state = DebloatState::load(&cfg.general.state_path).unwrap_or_default();
    let backend = ShellBackend::new();
    let mut display = DisplayController::new();
    if let Err(err) = display.restore(&backend, &cfg.display) {
        eprintln!("warning: display restore skipped: {err}");
    }
    let items = restore_managed(&backend, &mut state).map_err(|e| e.to_string())?;
    state
        .save(&cfg.general.state_path)
        .map_err(|e| e.to_string())?;
    print_response(&Response::Restored { items });
    Ok(())
}

fn run_ipc_command(args: &[String], req: Request) -> Result<(), String> {
    let socket = find_flag_value(args, "--socket")
        .unwrap_or_else(|| DEFAULT_SOCKET_PATH.to_string());
    let resp = send_request(&socket, &req).map_err(|e| format!("failed to contact daemon at {socket}: {e}"))?;
    print_response(&resp);
    Ok(())
}

fn print_response(resp: &Response) {
    match serde_json::to_string_pretty(resp) {
        Ok(json) => println!("{json}"),
        Err(_) => println!("{resp:?}"),
    }
}

fn find_flag_value(args: &[String], flag: &str) -> Option<String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            return iter.next().cloned();
        }
        if let Some(val) = arg.strip_prefix(&format!("{flag}=")) {
            return Some(val.to_string());
        }
    }
    None
}

fn print_usage() {
    eprintln!(
        "\
pocod - POCO X7 Pro non-root background optimizer

USAGE:
  pocod daemon [--config <path>]
  pocod status [--socket <path>]
  pocod profile <balanced|gaming|saver> [--socket <path>]
  pocod reload [--socket <path>]
  pocod debloat [--dry-run] [--config <path>] [--socket <path>]
  pocod restore [--config <path>] [--socket <path>]
  pocod stop [--socket <path>]"
    );
}
