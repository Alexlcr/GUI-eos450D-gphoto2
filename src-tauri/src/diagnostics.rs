use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const LIMIT: u64 = 5 * 1024 * 1024;

fn date_stamp() -> String {
    // UTC keeps filenames independent of changes to the desktop timezone.
    let seconds = unsafe { libc::time(std::ptr::null_mut()) };
    let mut time = std::mem::MaybeUninit::<libc::tm>::uninit();
    let mut buf = [0u8; 32];
    unsafe {
        if libc::gmtime_r(&seconds, time.as_mut_ptr()).is_null() {
            return "unknown".into();
        }
        libc::strftime(
            buf.as_mut_ptr().cast(),
            buf.len(),
            b"%Y-%m-%d\0".as_ptr().cast(),
            time.as_ptr(),
        );
    }
    String::from_utf8_lossy(&buf[..buf.iter().position(|b| *b == 0).unwrap_or(buf.len())])
        .into_owned()
}

struct LogFile {
    dir: PathBuf,
    path: PathBuf,
    file: File,
    size: u64,
}

impl LogFile {
    fn open(dir: &Path) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(format!("camera-{}.log", date_stamp()));
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            dir: dir.into(),
            path,
            file,
            size,
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        for n in (1..=3).rev() {
            let from = if n == 1 {
                self.path.clone()
            } else {
                self.path.with_extension(format!("log.{}", n - 1))
            };
            let to = self.path.with_extension(format!("log.{n}"));
            if from.exists() {
                fs::rename(from, to)?;
            }
        }
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        self.size = 0;
        Ok(())
    }
}

impl Write for LogFile {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let today = self.dir.join(format!("camera-{}.log", date_stamp()));
        if today != self.path {
            *self = Self::open(&self.dir)?;
        }
        if self.size >= LIMIT {
            self.rotate()?;
        }
        let n = self.file.write(bytes)?;
        self.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

pub fn init() {
    let root = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")));
    let file = root.and_then(|root| {
        let dir = root.join("canon-remote/logs");
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let old = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| SystemTime::now().duration_since(t).ok())
                    .map(|age| age > Duration::from_secs(7 * 86400))
                    .unwrap_or(false);
                if name.starts_with("camera-") && name.contains(".log") && old {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        LogFile::open(&dir).ok()
    });
    let mut builder = env_logger::Builder::new();
    builder.parse_filters("warn,canon_remote=info");
    if let Ok(filter) = std::env::var("RUST_LOG") {
        builder.parse_filters(&filter);
    }
    builder.format_timestamp_millis();
    if let Some(file) = file {
        builder.target(env_logger::Target::Pipe(Box::new(file)));
    } else {
        eprintln!("Cannot open canon-remote log file");
    }
    let _ = builder.try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_when_limit_reached() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("canon-log-test-{}", std::process::id()));
        let mut log = LogFile::open(&dir).unwrap();
        log.write_all(b"first").unwrap();
        log.size = LIMIT;
        log.write_all(b"second").unwrap();
        assert_eq!(
            fs::read(log.path.with_extension("log.1")).unwrap(),
            b"first"
        );
        assert_eq!(fs::read(&log.path).unwrap(), b"second");
        drop(log);
        fs::remove_dir_all(dir).unwrap();
    }
}
