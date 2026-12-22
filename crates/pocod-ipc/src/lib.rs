use pocod_config::Profile;
use pocod_debloat::{DebloatReport, PackageReport};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;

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
    path: PathBuf,
    listener: UnixListener,
}

impl IpcServer {
    pub fn bind<P: AsRef<Path>>(path: P) -> Result<Self, IpcError> {
        let path_buf = path.as_ref().to_path_buf();
        if let Some(parent) = path_buf.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        if path_buf.exists() {
            let _ = fs::remove_file(&path_buf);
        }
        let listener = UnixListener::bind(&path_buf)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            path: path_buf,
            listener,
        })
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
        let _ = fs::remove_file(&self.path);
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

pub fn send_request<P: AsRef<Path>>(socket_path: P, req: &Request) -> Result<Response, IpcError> {
    let mut stream = UnixStream::connect(socket_path.as_ref())?;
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
            let resp = send_request(&sock_client, &Request::SetProfile { profile: Profile::Gaming })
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
        assert!(matches!(req, Request::SetProfile { profile: Profile::Gaming }));
        conn.write_response(&Response::Message {
            message: "profile set to gaming".to_string(),
        })
        .unwrap();

        handle.join().unwrap();
    }
}
