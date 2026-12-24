//! Taking over the client program that the server hands out.
//!
//! The server names a program by its SHA-256 (`apps/skipper-runtime/src/client_program.rs`). A
//! client that is another program gets it and puts it next to itself. When it may
//! (`win/updating.rs`) it swaps the two files and starts the new one. The old program watches:
//! when the new one does not open its windows, the old one comes back and that program is not
//! tried again.

use crate::fetch;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const MAX: usize = 48 * 1024 * 1024;

/// What the server hands out.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Offer {
    pub version: String,
    pub sha256: String,
}

pub fn sha256(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// This program and its files.
#[derive(Debug, Clone)]
pub struct Program {
    /// Where the client is; stays the same through every update.
    exe: PathBuf,
    /// SHA-256 of the running program.
    own: String,
    /// Folder of this user, for the notes between the old and the new program.
    notes: PathBuf,
}

impl Program {
    pub fn new(exe: PathBuf, notes: PathBuf) -> Result<Program> {
        let own = sha256(&std::fs::read(&exe).context("cannot read the program")?);
        Ok(Program { exe, own, notes })
    }

    pub fn exe(&self) -> &Path {
        &self.exe
    }

    fn beside(&self, what: &str) -> PathBuf {
        self.exe.with_extension(what)
    }

    /// Ask the server and get the program when it is another one. `None`: nothing to do.
    pub fn look(&self, server: &str, approved: Option<&str>) -> Result<Option<Offer>> {
        let answer = fetch::get(server, "/api/client", approved, 10_000)?;
        let offer: Option<Offer> = serde_json::from_slice(&answer).context("unknown answer")?;
        let Some(offer) = offer.filter(|o| o.sha256 != self.own) else {
            return Ok(None);
        };
        if self.refused().as_deref() == Some(&offer.sha256) {
            bail!("version {} did not start on this PC", offer.version);
        }
        let new = self.beside("new.exe");
        let there = std::fs::read(&new).is_ok_and(|b| sha256(&b) == offer.sha256);
        if !there {
            let program = fetch::get(server, "/api/client/program", approved, MAX)?;
            self.keep(&program, &offer)?;
        }
        Ok(Some(offer))
    }

    fn keep(&self, program: &[u8], offer: &Offer) -> Result<()> {
        if !program.starts_with(b"MZ") || sha256(program) != offer.sha256 {
            bail!("the program from the server is not complete");
        }
        // Never half a program under the final name.
        let part = self.beside("part");
        let write = || {
            std::fs::write(&part, program)?;
            std::fs::rename(&part, self.beside("new.exe"))
        };
        write().with_context(|| {
            let dir = self.exe.parent().unwrap_or(Path::new("."));
            format!("cannot write in the folder {}", dir.display())
        })
    }

    /// Put the new program in the place of this one. Windows allows a running program to be
    /// renamed, not to be overwritten.
    pub fn swap(&self, offer: &Offer) -> Result<()> {
        let (new, old) = (self.beside("new.exe"), self.beside("old.exe"));
        if sha256(&std::fs::read(&new)?) != offer.sha256 {
            bail!("the program has changed on this PC");
        }
        let _ = std::fs::remove_file(self.note("update-ok"));
        let _ = std::fs::remove_file(&old);
        std::fs::rename(&self.exe, &old).context("cannot rename the program")?;
        if let Err(e) = std::fs::rename(&new, &self.exe) {
            std::fs::rename(&old, &self.exe).context("cannot put the program back")?;
            return Err(e).context("cannot place the new program");
        }
        Ok(())
    }

    /// The new program does not work: the old one back in its place, and do not try again.
    pub fn restore(&self, offer: &Offer) -> Result<()> {
        let bad = self.beside("bad.exe");
        std::fs::write(self.note("update-refused"), &offer.sha256)?;
        let _ = std::fs::remove_file(&bad);
        std::fs::rename(&self.exe, &bad).context("cannot remove the new program")?;
        std::fs::rename(self.beside("old.exe"), &self.exe)
            .context("cannot put the program back")?;
        let _ = std::fs::remove_file(&bad);
        Ok(())
    }

    /// Of the new program to the old one: my windows are open.
    pub fn started(&self) {
        let _ = std::fs::write(self.note("update-ok"), &self.own);
    }

    pub fn has_started(&self, offer: &Offer) -> bool {
        std::fs::read_to_string(self.note("update-ok")).is_ok_and(|s| s == offer.sha256)
    }

    /// Remove what an update left behind. The old program may still be stopping.
    pub fn clean(&self) {
        for f in ["old.exe", "bad.exe"] {
            let _ = std::fs::remove_file(self.beside(f));
        }
    }

    fn note(&self, name: &str) -> PathBuf {
        self.notes.join(name)
    }

    fn refused(&self) -> Option<String> {
        std::fs::read_to_string(self.note("update-refused")).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swaps_and_goes_back() {
        let dir = std::env::temp_dir().join(format!("skipper-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let exe = dir.join("skipper-client.exe");
        let now = || std::fs::read(&exe).expect("program");
        std::fs::write(&exe, "MZ old").expect("old");
        let p = Program::new(exe.clone(), dir.clone()).expect("program");
        let offer = |b: &[u8]| Offer {
            version: "2".into(),
            sha256: sha256(b),
        };
        let new = offer(b"MZ new");
        assert!(p.keep(b"MZ ne", &new).is_err(), "not complete");
        assert!(p.keep(b"text", &offer(b"text")).is_err(), "not a program");
        assert!(p.swap(&new).is_err(), "nothing there");
        assert_eq!(now(), b"MZ old");

        p.keep(b"MZ new", &new).expect("keep");
        std::fs::write(dir.join("skipper-client.new.exe"), "MZ evil").expect("write");
        assert!(p.swap(&new).is_err(), "changed on the PC");
        p.keep(b"MZ new", &new).expect("keep");
        p.swap(&new).expect("swap");
        assert_eq!(now(), b"MZ new");
        assert!(!p.has_started(&new));
        p.restore(&new).expect("restore");
        assert_eq!(now(), b"MZ old");
        assert_eq!(p.refused(), Some(new.sha256.clone()));

        p.keep(b"MZ new", &new).expect("keep");
        p.swap(&new).expect("swap");
        let started = Program::new(exe.clone(), dir.clone()).expect("program");
        started.started();
        assert!(p.has_started(&new));
        started.clean();
        assert!(!dir.join("skipper-client.old.exe").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
