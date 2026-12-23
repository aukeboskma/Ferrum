//! The product used to be called Ferrum. Takes over what the client of that name kept on this
//! PC: servers, approved certificates and the login.

use std::path::Path;

/// `new` is a folder called `Skipper`; move the folder `Ferrum` next to it, unless there is
/// a `Skipper` already. When something still uses the old folder, copy the settings only.
pub fn take_over(new: &Path) {
    let old = new.with_file_name("Ferrum");
    if new.exists() || !old.is_dir() || std::fs::rename(&old, new).is_ok() {
        return;
    }
    let settings = old.join("client.json");
    if settings.is_file() && std::fs::create_dir_all(new).is_ok() {
        let _ = std::fs::copy(settings, new.join("client.json"));
    }
}

#[cfg(test)]
mod tests {
    use super::take_over;
    use std::fs;

    #[test]
    fn moves_once() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("skipper-old-name-{}", std::process::id()));
        let (old, new) = (dir.join("Ferrum"), dir.join("Skipper"));
        fs::create_dir_all(&old)?;
        fs::write(old.join("client.json"), "old")?;
        take_over(&new);
        assert_eq!(fs::read_to_string(new.join("client.json"))?, "old");
        assert!(!old.exists());
        // An old client that is started later does not replace the settings.
        fs::create_dir_all(&old)?;
        fs::write(old.join("client.json"), "older")?;
        take_over(&new);
        assert_eq!(fs::read_to_string(new.join("client.json"))?, "old");
        fs::remove_dir_all(&dir)
    }
}
