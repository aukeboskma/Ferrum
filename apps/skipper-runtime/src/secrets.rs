//! Passwords that Skipper has to use itself, such as the one of the mail server, are stored
//! encrypted. The key is in a file on the server, not in the database: whoever has a copy or
//! a backup of the database cannot read them.
//!
//! * `[secrets] key_file`: servers that share a configuration database need the same key;
//!   `skipper-fleet` takes care of that.
//! * Without it a server that works alone makes `/var/lib/skipper/secret.key` itself.
//! * Several servers without `key_file` have no common key: passwords stay readable, with a
//!   warning in the log and on the page.

use crate::config::Config;
use anyhow::{bail, Context, Result};
use aws_lc_rs::aead::{Aad, Nonce, RandomizedNonceKey, AES_256_GCM, NONCE_LEN};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use tracing::{info, warn};

const OWN_KEY: &str = "/var/lib/skipper/secret.key";
/// Start of an encrypted text: `enc1:<name of the key>:<base64>`.
const MARK: &str = "enc1:";

/// Encrypts and decrypts; without a key it leaves everything as it is.
#[derive(Default)]
pub struct Secrets(Option<Key>);

struct Key {
    cipher: RandomizedNonceKey,
    /// Says which key a text needs, without giving anything away.
    name: String,
}

pub fn is_encrypted(stored: &str) -> bool {
    stored.starts_with(MARK)
}

impl Secrets {
    pub fn load(cfg: &Config) -> Result<Secrets> {
        if let Some(file) = &cfg.secrets.key_file {
            return Secrets::read(file).with_context(|| format!("[secrets] {}", file.display()));
        }
        let shares = cfg.redundancy.is_some()
            || cfg.config_db.as_ref().is_none_or(|d| d.screen || d.scripts);
        if shares {
            return Ok(Secrets(None));
        }
        let own = Path::new(OWN_KEY);
        let made = if own.exists() { Ok(()) } else { make(own) };
        match made.and_then(|()| Secrets::read(own)) {
            Ok(s) => Ok(s),
            Err(e) => {
                warn!(file = OWN_KEY, error = %format!("{e:#}"), "no key: passwords are stored readable");
                Ok(Secrets(None))
            }
        }
    }

    fn read(file: &Path) -> Result<Secrets> {
        Secrets::from_text(&std::fs::read_to_string(file)?)
    }

    /// Any text of 32 characters or more.
    pub fn from_text(text: &str) -> Result<Secrets> {
        let text = text.trim();
        if text.len() < 32 {
            bail!("the key is too short: 32 characters or more");
        }
        let hash = |what: &str| Sha256::digest(format!("skipper {what}:{text}"));
        let cipher = RandomizedNonceKey::new(&AES_256_GCM, hash("key").as_slice())
            .map_err(|_| anyhow::anyhow!("unusable key"))?;
        let name = hash("name")[..4]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Ok(Secrets(Some(Key { cipher, name })))
    }

    pub fn has_key(&self) -> bool {
        self.0.is_some()
    }

    /// What to store for `secret`. `place` is where it belongs, so that it cannot be used
    /// anywhere else. Nothing stays nothing.
    pub fn close(&self, place: &str, secret: &str) -> Result<String> {
        let Some(key) = self.0.as_ref().filter(|_| !secret.is_empty()) else {
            return Ok(secret.to_string());
        };
        let mut data = secret.as_bytes().to_vec();
        let nonce = key
            .cipher
            .seal_in_place_append_tag(Aad::from(place), &mut data)
            .map_err(|_| anyhow::anyhow!("cannot encrypt"))?;
        let mut all = nonce.as_ref().to_vec();
        all.extend(data);
        Ok(format!("{MARK}{}:{}", key.name, STANDARD.encode(all)))
    }

    /// The secret itself; also takes one that was stored readable.
    pub fn open(&self, place: &str, stored: &str) -> Result<String> {
        let Some(rest) = stored.strip_prefix(MARK) else {
            return Ok(stored.to_string());
        };
        let (name, data) = rest.split_once(':').context("damaged")?;
        let key = self.0.as_ref();
        let key = key.context("encrypted, and this server has no key ([secrets] key_file)")?;
        if key.name != name {
            bail!("encrypted with the key of another server or installation; type it again");
        }
        let mut data = STANDARD.decode(data)?;
        if data.len() < NONCE_LEN {
            bail!("damaged");
        }
        let mut text = data.split_off(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(&data);
        let nonce = nonce.map_err(|_| anyhow::anyhow!("damaged"))?;
        let plain = key
            .cipher
            .open_in_place(nonce, Aad::from(place), &mut text)
            .map_err(|_| anyhow::anyhow!("damaged"))?;
        Ok(String::from_utf8(plain.to_vec())?)
    }
}

fn make(file: &Path) -> Result<()> {
    let mut raw = [0u8; 32];
    aws_lc_rs::rand::fill(&mut raw).map_err(|_| anyhow::anyhow!("no random numbers"))?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(file)?;
    writeln!(f, "{}", STANDARD.encode(raw))?;
    f.sync_all()?;
    info!(file = %file.display(), "made a key for stored passwords; include it in your backup");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(c: char) -> Secrets {
        Secrets::from_text(&c.to_string().repeat(40)).expect("key")
    }

    #[test]
    fn only_with_the_same_key_and_place() {
        let a = key('a');
        let stored = a.close("mail", "s3cret-Word").expect("close");
        assert!(is_encrypted(&stored) && !stored.contains("s3cret"));
        assert_ne!(stored, a.close("mail", "s3cret-Word").expect("again"));
        assert_eq!(a.open("mail", &stored).expect("open"), "s3cret-Word");
        assert!(a.open("other", &stored).is_err());
        let e = key('b').open("mail", &stored).expect_err("other key");
        assert!(e.to_string().contains("another server"));
        let none = Secrets::default();
        let e = none.open("mail", &stored).expect_err("no key");
        assert!(e.to_string().contains("no key"));
        let changed = format!("{}A{}", &stored[..30], &stored[31..]);
        assert!(changed == stored || a.open("mail", &changed).is_err());
        assert!(a.open("mail", "enc1:x").is_err());
    }

    #[test]
    fn readable_ones_still_work() {
        for s in [key('a'), Secrets::default()] {
            assert_eq!(s.open("mail", "old").expect("open"), "old");
            assert_eq!(s.close("mail", "").expect("close"), "");
        }
        assert_eq!(Secrets::default().close("mail", "x").expect("close"), "x");
        assert!(Secrets::from_text("short").is_err());
    }

    #[test]
    fn makes_its_own_key_once() {
        let file = std::env::temp_dir().join(format!("skipper-key-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        make(&file).expect("make");
        assert!(make(&file).is_err());
        let stored = Secrets::read(&file).expect("read").close("p", "x");
        let again = Secrets::read(&file).expect("read");
        assert_eq!(again.open("p", &stored.expect("close")).expect("open"), "x");
        std::fs::remove_file(&file).expect("remove");
    }
}
