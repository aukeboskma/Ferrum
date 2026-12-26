//! Puts the manual (`docs/`, texts and pictures) in the program, for `src/help.rs`.
//! A new page is taken along by itself; there is no list to keep up to date.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

fn main() -> io::Result<()> {
    let docs = PathBuf::from(env::var("CARGO_MANIFEST_DIR").map_err(io::Error::other)?)
        .join("../../docs")
        .canonicalize()?;
    let mut pages = Vec::new();
    for dir in ["", "help/en", "help/nl"] {
        pages.extend(files(&docs, dir, "md")?);
    }
    let mut images = files(&docs, "images", "png")?;
    images.extend(files(&docs, "images", "svg")?);

    let mut out =
        String::from("/// Path below `docs/` and text.\nstatic PAGES: &[(&str, &str)] = &[\n");
    for name in &pages {
        let _ = writeln!(out, "({name:?}, include_str!({:?})),", docs.join(name));
    }
    out.push_str(
        "];\n/// File name in `docs/images/` and contents.\nstatic IMAGES: &[(&str, &[u8])] = &[\n",
    );
    for path in &images {
        let name = path.trim_start_matches("images/");
        let _ = writeln!(out, "({name:?}, include_bytes!({:?})),", docs.join(path));
    }
    out.push_str("];\n");
    let to = PathBuf::from(env::var("OUT_DIR").map_err(io::Error::other)?).join("help_files.rs");
    fs::write(to, out)
}

/// The files in one folder with this extension, relative to `docs`, sorted.
fn files(docs: &Path, dir: &str, extension: &str) -> io::Result<Vec<String>> {
    let folder = docs.join(dir);
    println!("cargo:rerun-if-changed={}", folder.display());
    let mut out = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == extension) {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                out.push(if dir.is_empty() {
                    name.into()
                } else {
                    format!("{dir}/{name}")
                });
            }
        }
    }
    out.sort();
    Ok(out)
}
