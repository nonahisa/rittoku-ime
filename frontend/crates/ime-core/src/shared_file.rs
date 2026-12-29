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

/// rittoku: このプロセスが %LOCALAPPDATA% に書いた物が、Store 版のアプリの写し（`Packages\<アプリ>\LocalCache\Local`）へ入るか。
/// `packaged` だけでは足りない：Store 版のアプリが起こした、パッケージの外の exe は、パッケージの名前を持たないのに書き込みは写しへ入る
/// （Claude アプリの子で確かめた）。空のフォルダーを1つ作って、写しの側に出るかを見る
pub fn redirected() -> bool {
    static R: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *R.get_or_init(|| packaged() || (cfg!(windows) && std::env::var_os("LOCALAPPDATA").is_some_and(|d| writes_go_to_a_copy(Path::new(&d)))))
}

fn writes_go_to_a_copy(local: &Path) -> bool {
    let name = format!("rittoku-probe-{}", std::process::id());
    let probe = local.join(&name);
    if std::fs::create_dir(&probe).is_err() {
        return false;
    }
    let copied = std::fs::read_dir(local.join("Packages"))
        .is_ok_and(|apps| apps.flatten().any(|a| a.path().join("LocalCache").join("Local").join(&name).is_dir()));
    let _ = std::fs::remove_dir(&probe);
    copied
}

/// rittoku: Store 版のアプリの中では、無いファイルを作れない（写しになる）。隠した候補・固定した候補は、一度も使っていないと
/// ファイルが無く、その中での1回目が必ず失敗する。外のアプリで打ったときに、空のファイルを先に作っておく（点検）
pub fn make_ready(path: &Path) {
    if cfg!(windows) && !packaged() && !crate::config::process_is_elevated() && !path.exists() && path.parent().is_some_and(Path::is_dir) {
        let _ = append(path, b"");
    }
}

/// rittoku: `bytes` を `path` に丸ごと書く（別のファイルに書いてディスクへ流し切ってから置き換える。設定のアプリの小さな設定に使う）
pub fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    crate::private_file::write(path, bytes)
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

    #[test]
    fn a_write_that_lands_in_an_apps_copy_is_seen() {
        let t = Tmp::new("redirect");
        let app = t.0.join("Packages").join("App_x").join("LocalCache").join("Local");
        std::fs::create_dir_all(&app).unwrap();
        assert!(!writes_go_to_a_copy(&t.0));
        // 写しへ入る形：作ったフォルダーが、写しの側にも見える
        std::fs::create_dir(app.join(format!("rittoku-probe-{}", std::process::id()))).unwrap();
        assert!(writes_go_to_a_copy(&t.0));
        assert!(!t.0.join(format!("rittoku-probe-{}", std::process::id())).exists(), "試しのフォルダーは残さない");
        assert!(!writes_go_to_a_copy(&t.0.join("無い")));
    }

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
