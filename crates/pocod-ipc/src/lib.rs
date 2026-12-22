use pocod_config::Profile;
use pocod_debloat::{DebloatReport, PackageReport};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;

#[cfg(target_os = "android")]
use std::os::android::net::SocketAddrExt;
#[cfg(target_os = "linux")]
use std::os::linux::net::SocketAddrExt;

/// Abstract namespace fallback used when SELinux blocks filesystem sockets
/// in `/data/local/tmp/` (e.g., HyperOS 4 / Android 16+).
pub const DEFAULT_ABSTRACT_NAME: &str = "pocod.sock";

#[derive(Debug, Error)]
pub enum IpcError {
    #[error("ipc io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("ipc json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("daemon returned error: {0}")]
    Remote(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Status,
    SetProfile { profile: Profile },
    ReloadConfig,
    Debloat { dry_run: bool },
    Restore,
    Stop,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonStatus {
    pub profile: Profile,
    pub screen_on: bool,
    pub foreground_package: Option<String>,
    pub battery_temp_c: Option<f32>,
    pub thermal_state: String,
    pub applied_hz: Option<u32>,
    pub build_incremental: Option<String>,
    pub managed_disabled_count: usize,
    pub uptime_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Status(DaemonStatus),
    Message { message: String },
    Debloat(DebloatReport),
    Restored { items: Vec<PackageReport> },
    Error { message: String },
}

pub struct IpcServer {
    path: Option<PathBuf>,
    bound_target: String,
    listener: UnixListener,
}

impl IpcServer {
    pub fn bind<P: AsRef<Path>>(path: P) -> Result<Self, IpcError> {
        let raw = path.as_ref().to_string_lossy().to_string();
        if let Some(abstract_name) = raw.strip_prefix('@') {
            return Self::bind_abstract(abstract_name);
        }

        let path_buf = path.as_ref().to_path_buf();
        if let Some(parent) = path_buf.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        if path_buf.exists() {
            let _ = fs::remove_file(&path_buf);
        }

        match UnixListener::bind(&path_buf) {
            Ok(listener) => {
                listener.set_nonblocking(true)?;
                Ok(Self {
                    path: Some(path_buf),
                    bound_target: raw,
                    listener,
                })
            }
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                Self::bind_abstract(DEFAULT_ABSTRACT_NAME)
            }
            Err(err) => Err(IpcError::Io(err)),
        }
    }

    fn bind_abstract(name: &str) -> Result<Self, IpcError> {
        let addr = SocketAddr::from_abstract_name(name)?;
        let listener = UnixListener::bind_addr(&addr)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            path: None,
            bound_target: format!("@{name}"),
            listener,
        })
    }

    pub fn bound_target(&self) -> &str {
        &self.bound_target
    }

    /// Accepts one pending client connection if available without blocking.
    pub fn try_accept(&self) -> Result<Option<IpcConnection>, IpcError> {
        match self.listener.accept() {
            Ok((stream, _)) => {
                stream.set_read_timeout(Some(Duration::from_secs(2)))?;
                stream.set_write_timeout(Some(Duration::from_secs(2)))?;
                Ok(Some(IpcConnection { stream }))
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
            Err(err) => Err(IpcError::Io(err)),
        }
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        if let Some(ref p) = self.path {
            let _ = fs::remove_file(p);
        }
    }
}

pub struct IpcConnection {
    stream: UnixStream,
}

impl IpcConnection {
    pub fn read_request(&mut self) -> Result<Request, IpcError> {
        let mut reader = BufReader::new(&mut self.stream);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let req = serde_json::from_str(line.trim())?;
        Ok(req)
    }

    pub fn write_response(&mut self, resp: &Response) -> Result<(), IpcError> {
        let mut payload = serde_json::to_string(resp)?;
        payload.push('\n');
        self.stream.write_all(payload.as_bytes())?;
        self.stream.flush()?;
        Ok(())
    }
}

fn connect_stream(socket_path: &Path) -> Result<UnixStream, IpcError> {
    let raw = socket_path.to_string_lossy();
    if let Some(abstract_name) = raw.strip_prefix('@') {
        let addr = SocketAddr::from_abstract_name(abstract_name)?;
        return Ok(UnixStream::connect_addr(&addr)?);
    }

    match UnixStream::connect(socket_path) {
        Ok(stream) => Ok(stream),
        Err(err)
            if matches!(
                err.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            let addr = SocketAddr::from_abstract_name(DEFAULT_ABSTRACT_NAME)?;
            UnixStream::connect_addr(&addr).map_err(|_| IpcError::Io(err))
        }
        Err(err) => Err(IpcError::Io(err)),
    }
}

pub fn send_request<P: AsRef<Path>>(socket_path: P, req: &Request) -> Result<Response, IpcError> {
    let mut stream = connect_stream(socket_path.as_ref())?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;

    let mut payload = serde_json::to_string(req)?;
    payload.push('\n');
    stream.write_all(payload.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let resp: Response = serde_json::from_str(line.trim())?;
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Instant;

    #[test]
    fn roundtrip_unix_socket() {
        let sock = std::env::temp_dir().join(format!(
            "pocod_ipc_test_{}_{}.sock",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let server = IpcServer::bind(&sock).unwrap();
        let sock_client = sock.clone();

        let handle = thread::spawn(move || {
            let resp = send_request(
                &sock_client,
                &Request::SetProfile {
                    profile: Profile::Gaming,
                },
            )
            .unwrap();
            match resp {
                Response::Message { message } => assert_eq!(message, "profile set to gaming"),
                other => panic!("unexpected response: {other:?}"),
            }
        });

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut conn = loop {
            if let Some(c) = server.try_accept().unwrap() {
                break c;
            }
            assert!(Instant::now() < deadline, "timed out waiting for client");
            thread::sleep(Duration::from_millis(10));
        };

        let req = conn.read_request().unwrap();
        assert!(matches!(
            req,
            Request::SetProfile {
                profile: Profile::Gaming
            }
        ));
        conn.write_response(&Response::Message {
            message: "profile set to gaming".to_string(),
        })
        .unwrap();

        handle.join().unwrap();
    }

    #[test]
    fn roundtrip_abstract_socket() {
        let sock = format!(
            "@pocod_ipc_abs_{}_{}.sock",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        );
        let server = IpcServer::bind(&sock).unwrap();
        assert_eq!(server.bound_target(), sock);
        let sock_client = sock.clone();

        let handle = thread::spawn(move || {
            let resp = send_request(&sock_client, &Request::ReloadConfig).unwrap();
            match resp {
                Response::Message { message } => assert_eq!(message, "reloaded"),
                other => panic!("unexpected response: {other:?}"),
            }
        });

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut conn = loop {
            if let Some(c) = server.try_accept().unwrap() {
                break c;
            }
            assert!(Instant::now() < deadline, "timed out waiting for client");
            thread::sleep(Duration::from_millis(10));
        };

        let req = conn.read_request().unwrap();
        assert!(matches!(req, Request::ReloadConfig));
        conn.write_response(&Response::Message {
            message: "reloaded".to_string(),
        })
        .unwrap();

        handle.join().unwrap();
    }
}
