//! The files every app that loads the IME shares in the config directory
//! (`learning.jsonl`, `prediction.jsonl`, `hidden.jsonl`).
//!
//! In a Store app (an MSIX package, such as the Claude app) Windows sends a
//! file newly made under AppData to the package's private copy
//! (`%LOCALAPPDATA%\Packages\<package>\LocalCache\Roaming\…`), which no other
//! app sees, while appending to a file that already exists reaches the real
//! one (seen on the author's desktop). Compacting the learning
//! writes a new file and moves it over the log, so on the laptop the Claude
//! app's choices went to a copy of their own. Inside a package the IME
//! therefore never makes these files: it appends only to one that exists,
//! and does not compact. Copies made before are merged into the real file by
//! the IME in an app outside a package (`Learning::open`).

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(test)]
thread_local! {
    static FORCE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Run `f` as if this process were (or were not) in a package.
#[cfg(test)]
pub(crate) fn as_packaged<T>(packaged: bool, f: impl FnOnce() -> T) -> T {
    FORCE.with(|c| c.set(Some(packaged)));
    let out = f();
    FORCE.with(|c| c.set(None));
    out
}

/// Whether this process runs in a Store app's package.
pub fn packaged() -> bool {
    #[cfg(test)]
    if let Some(p) = FORCE.with(|c| c.get()) {
        return p;
    }
    static P: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *P.get_or_init(in_package)
}

#[cfg(windows)]
fn in_package() -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentPackageFullName(len: *mut u32, name: *mut u16) -> i32;
    }
    const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
    let mut len = 0u32;
    // SAFETY: a zero length with no buffer only asks for the length.
    unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) == ERROR_INSUFFICIENT_BUFFER }
}

#[cfg(not(windows))]
fn in_package() -> bool {
    false
}

/// Append `line` (with its newline) to `path`: made when missing, except in
/// a package, where a missing file is `NotFound` and nothing is made.
pub fn append(path: &Path, line: &[u8]) -> std::io::Result<()> {
    let packaged = packaged();
    if !packaged {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let r = OpenOptions::new()
        .create(!packaged)
        .append(true)
        .open(path)
        .and_then(|mut f| f.write_all(line));
    if packaged && matches!(&r, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
        crate::diagnostics::log(format!(
            "in a Store app: {} is missing, not made here (it would be the app's own copy)",
            path.display()
        ));
    }
    r
}

/// The Store apps' private copies of `real` (a file in the config directory
/// under `%APPDATA%`), found under `local` (`%LOCALAPPDATA%`).
pub fn package_copies(real: &Path, local: &Path) -> Vec<PathBuf> {
    let (Some(name), Some(dir)) = (real.file_name(), real.parent().and_then(|d| d.file_name())) else {
        return Vec::new();
    };
    let Ok(packages) = std::fs::read_dir(local.join("Packages")) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = packages
        .flatten()
        .map(|p| p.path().join("LocalCache").join("Roaming").join(dir).join(name))
        .filter(|p| p.is_file())
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let d = std::env::temp_dir().join(format!("setsuna-shared-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn in_a_package_a_missing_file_is_not_made() {
        let t = Tmp::new("missing");
        let p = t.0.join("a").join("learning.jsonl");
        let e = as_packaged(true, || append(&p, b"x\n")).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
        assert!(!p.exists() && !p.parent().unwrap().exists());
        // outside a package it is made; then a package appends to it
        as_packaged(false, || append(&p, b"x\n")).unwrap();
        as_packaged(true, || append(&p, b"y\n")).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "x\ny\n");
    }

    #[test]
    fn package_copies_are_found_under_each_package() {
        let t = Tmp::new("copies");
        let real = t.0.join("Roaming").join("setsuna-ime").join("learning.jsonl");
        let local = t.0.join("Local");
        for pkg in ["Claude_abc", "Other_def"] {
            std::fs::create_dir_all(local.join("Packages").join(pkg)).unwrap();
        }
        let copy = local.join(r"Packages\Claude_abc\LocalCache\Roaming\setsuna-ime\learning.jsonl");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::write(&copy, "x\n").unwrap();
        assert_eq!(package_copies(&real, &local), vec![copy]);
        assert!(package_copies(&real, &t.0.join("nowhere")).is_empty());
    }
}
