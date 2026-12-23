//! A small log file, `%LOCALAPPDATA%\Skipper\client.log`: an operator PC has no console.

use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

const MAX: u64 = 2_000_000;
static FILE: OnceLock<Mutex<std::fs::File>> = OnceLock::new();

pub fn start(path: &Path) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > MAX) {
        let _ = std::fs::rename(path, path.with_extension("old.log"));
    }
    if let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = FILE.set(Mutex::new(f));
    }
}

pub fn line(text: impl std::fmt::Display) {
    if let Some(Ok(mut f)) = FILE.get().map(Mutex::lock) {
        let t = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let (h, m, s) = (t / 3600 % 24, t / 60 % 60, t % 60);
        let (y, mo, d) = date(t / 86400);
        let _ = writeln!(f, "{y}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z {text}");
    }
}

/// Days since 1970 to year, month and day (Howard Hinnant's `civil_from_days`).
fn date(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year, month, doy - (153 * mp + 2) / 5 + 1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::date(0), (1970, 1, 1));
        assert_eq!(super::date(19_782), (2024, 2, 29));
        assert_eq!(super::date(20_454), (2026, 1, 1));
    }
}
