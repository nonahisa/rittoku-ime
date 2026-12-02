//! The commit a build is of, for the settings page's version (user
//! 2026-11-11: "設定画面にバージョン書いたら？コミットでもビルド番号でもいい"):
//! `SETSUNA_COMMIT`, the environment's when it is set (a build outside a
//! clone), else `git rev-parse --short=7 HEAD`, else "unknown". Run again
//! when HEAD or its branch moves.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=SETSUNA_COMMIT");
    let commit = match std::env::var("SETSUNA_COMMIT") {
        Ok(c) if !c.is_empty() => c,
        _ => {
            let mut watch = vec!["HEAD".to_string(), "packed-refs".to_string()];
            watch.extend(git(&["symbolic-ref", "-q", "HEAD"]));
            for w in watch {
                if let Some(p) = git(&["rev-parse", "--path-format=absolute", "--git-path", &w]) {
                    println!("cargo:rerun-if-changed={p}");
                }
            }
            git(&["rev-parse", "--short=7", "HEAD"]).unwrap_or_else(|| "unknown".into())
        }
    };
    println!("cargo:rustc-env=SETSUNA_COMMIT={commit}");
    exe_icon();
}

/// Rittoku IME：exe の印（res/settings.rc → .res を、設定のアプリの exe にだけつなぐ）。
/// Windows の組みで rc.exe（Windows SDK。`RC` か Windows Kits の新しい版）があるときだけ。無ければ印なしで組む
fn exe_icon() {
    println!("cargo:rerun-if-changed=res/settings.rc");
    println!("cargo:rerun-if-changed=res/rittoku-ime.ico");
    println!("cargo:rerun-if-env-changed=RC");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }
    let rc = std::env::var_os("RC").map(std::path::PathBuf::from).filter(|p| p.is_file()).or_else(|| {
        let kits = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
        let mut versions: Vec<_> = std::fs::read_dir(kits).ok()?.flatten().map(|e| e.path()).filter(|p| p.join("x64").join("rc.exe").is_file()).collect();
        versions.sort();
        versions.pop().map(|v| v.join("x64").join("rc.exe"))
    });
    let Some(rc) = rc else {
        println!("cargo:warning=rc.exe が無いので、設定のアプリの exe に印を付けずに組みます");
        return;
    };
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("settings.res");
    let ok = Command::new(&rc)
        .args(["/nologo", "/fo"])
        .arg(&out)
        .arg("settings.rc")
        .current_dir("res")
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bin=rittoku-ime-settings={}", out.display());
    } else {
        println!("cargo:warning=rc.exe が印を .res にできなかったので、印を付けずに組みます");
    }
}
