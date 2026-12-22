use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct RotatingLogger {
    path: PathBuf,
    max_bytes: u64,
}

impl RotatingLogger {
    pub fn new<P: AsRef<Path>>(path: P, max_bytes: u64) -> Self {
        Self {
            path: path.as_ref().to_path_buf(),
            max_bytes,
        }
    }

    pub fn update_config<P: AsRef<Path>>(&mut self, path: P, max_bytes: u64) {
        self.path = path.as_ref().to_path_buf();
        self.max_bytes = max_bytes;
    }

    pub fn log(&self, level: &str, msg: &str) {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }

        let _ = self.rotate_if_needed();

        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let line = format!("[{ts}] [{level}] {msg}\n");

        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        {
            let _ = file.write_all(line.as_bytes());
        }
    }

    pub fn info(&self, msg: &str) {
        self.log("INFO", msg);
    }

    pub fn warn(&self, msg: &str) {
        self.log("WARN", msg);
    }

    fn rotate_if_needed(&self) -> std::io::Result<()> {
        let len = match fs::metadata(&self.path) {
            Ok(meta) => meta.len(),
            Err(_) => return Ok(()),
        };
        if len < self.max_bytes {
            return Ok(());
        }
        let backup = self.backup_path();
        let _ = fs::remove_file(&backup);
        fs::rename(&self.path, backup)
    }

    fn backup_path(&self) -> PathBuf {
        let mut os = self.path.clone().into_os_string();
        os.push(".1");
        PathBuf::from(os)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn rotates_log_when_exceeding_limit() {
        let log_path = std::env::temp_dir().join(format!(
            "pocod_log_test_{}_{}.log",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let backup = PathBuf::from(format!("{}.1", log_path.display()));
        let logger = RotatingLogger::new(&log_path, 80);

        for i in 0..10 {
            logger.info(&format!("entry {i} with some padding bytes for rotation"));
        }

        assert!(log_path.exists());
        assert!(backup.exists());

        let _ = fs::remove_file(&log_path);
        let _ = fs::remove_file(&backup);
    }
}
