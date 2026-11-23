//! `setsuna-settings`: settings GUI for the Setsuna IME.
//!
//! A web page (`web/index.html`, compiled in) in the platform's webview
//! (WebView2 on Windows, WKWebView on macOS, WebKitGTK on Linux), so the text
//! is drawn by the system's own font rendering. The page edits the candidate
//! post-processing (symbol width, touten / kuten, middle dot, literal
//! replacements), what the symbol keys type (`[frontend.symbols]`, full- or
//! half-width), the date / time candidates, the learning and the
//! rewriter of `config.toml`, clears the learned choices, and signs the
//! rewriter in (`rewriter`). Saving keeps the file's comments and every key
//! the page does not show. The Windows IME reads the file again when an
//! input starts after it was saved, so a change applies from the next input
//! (on fcitx5, from the next activation: switching the input method away and
//! back). On Windows the saved file stays readable by AppContainers, as the
//! installer made it (`grant_app_containers`).
//!
//! The page and this process talk in JSON messages: the page posts
//! `{"type": "init" | "save" | "clear_learning" | "show_hidden", ...}`, the
//! user dictionary's `dict_load` / `dict_save` / `dict_import` (answered by
//! the library, [`setsuna_settings::Page`], which the Android app's page
//! shares), and the rewriter's (`rewriter`, this window's only)
//! through `window.ipc`, and each reply goes back as
//! `setsuna.receive(<message>)`.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod raise;
mod rewriter;
mod textlearn;
mod tune;
mod update;

use serde_json::{json, Value};
use std::path::PathBuf;
use setsuna_settings::Page;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

const INDEX: &str = include_str!("../web/index.html");

/// What reaches the event loop: a message from the page, a reply a thread
/// finished, or (Linux) a later start asking for the window, with the
/// activation token its launcher gave it.
pub enum UserEvent {
    Ipc(String),
    Reply(Value),
    #[cfg(target_os = "linux")]
    Present(String),
}

/// The webview's profile: in the user's local app data, under the name
/// WebView2 gave it next to the exe of an install in the user's directory
/// (`%LOCALAPPDATA%\setsuna-ime`), which keeps it.
#[cfg(windows)]
fn webview_data_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|d| !d.is_empty())
        .map(|d| {
            std::path::PathBuf::from(d)
                .join("setsuna-ime")
                .join("setsuna-settings.exe.WebView2")
        })
}

// rittoku: 窓の題名（元の多重起動の守りは、この題名で開いている窓を探す）
const TITLE: &str = "Rittoku IME 設定";

/// One settings window at a time: two each held the config as it was when
/// they opened, and the one saved last undid what the other had saved. The
/// first takes a lock in the config directory and holds it while it runs
/// (`Some`); a second finds it held, brings the first forward and ends
/// (`None`). Without a config directory or a lock to take, it runs anyway.
fn first_instance() -> Option<Option<std::fs::File>> {
    let Some(dir) = setsuna_core::config::config_dir() else {
        return Some(None);
    };
    let _ = std::fs::create_dir_all(&dir);
    let Ok(lock) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("settings.lock"))
    else {
        return Some(None);
    };
    match lock.try_lock() {
        Ok(()) => Some(Some(lock)),
        Err(std::fs::TryLockError::WouldBlock) => None,
        Err(std::fs::TryLockError::Error(_)) => Some(None),
    }
}

/// The settings window another process has open, restored and brought to
/// the front.
#[cfg(windows)]
fn show_open_window() {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };
    unsafe {
        if let Ok(hwnd) = FindWindowW(None, &HSTRING::from(TITLE)) {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

/// On Linux no process may raise another's window: the one that has it open
/// is asked to, with this start's activation token (`raise`).
#[cfg(target_os = "linux")]
fn show_open_window() {
    raise::ask(&raise::launch_token());
}

#[cfg(not(any(windows, target_os = "linux")))]
fn show_open_window() {
    eprintln!("the settings window is open already");
}

fn main() -> wry::Result<()> {
    // Rittoku IME：画面なしで更新を確かめる（試しの台本から。結果は --out のファイルへ1行の JSON）
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--check-update") {
        let v = update::headless(ime_dirs().into_iter().next(), args.iter().any(|a| a == "--force"), args.iter().any(|a| a == "--install"));
        if let Some(out) = args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)) {
            let _ = std::fs::write(out, v.to_string());
        }
        std::process::exit(0);
    }
    // held until the process ends: the event loop below never returns
    let Some(instance) = first_instance() else {
        show_open_window();
        return Ok(());
    };
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(tao::dpi::LogicalSize::new(720.0, 820.0))
        .with_min_inner_size(tao::dpi::LogicalSize::new(480.0, 420.0))
        .build(&event_loop)
        .expect("window");

    // The page's messages go through the event loop, which owns the webview
    // the replies are evaluated in.
    let proxy = event_loop.create_proxy();
    // WebView2 keeps its profile next to the exe unless given a folder, and
    // an install in Program Files may not write there (E_ACCESSDENIED: the
    // window never came up). The context lives as long as `main`, which the
    // event loop never returns to.
    #[cfg(windows)]
    let mut context = wry::WebContext::new(webview_data_dir());
    #[cfg(windows)]
    let builder = WebViewBuilder::new_with_web_context(&mut context);
    #[cfg(not(windows))]
    let builder = WebViewBuilder::new();
    // The page is the one built in, and stays: it loads as inline HTML
    // (about:blank or a data: URL), and no navigation goes to a page from
    // anywhere else (one taken there would talk to the settings' IPC as the
    // page does); nor does any window open (links go to the browser
    // through `open_url`).
    let builder = builder
        .with_html(INDEX)
        .with_navigation_handler(|url| url.starts_with("about:") || url.starts_with("data:"))
        .with_new_window_req_handler(|_url, _features| wry::NewWindowResponse::Deny)
        .with_ipc_handler(move |req| {
            let _ = proxy.send_event(UserEvent::Ipc(req.into_body()));
        });
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    let webview = builder.build(&window)?;
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("gtk vbox"))?
    };

    // The holder of the lock is the one a later start asks for its window;
    // without a lock there may be several, and none listens.
    #[cfg(target_os = "linux")]
    if instance.is_some() {
        raise::listen(event_loop.create_proxy());
    }
    #[cfg(not(target_os = "linux"))]
    let _ = &instance;

    let mut page = Page::load();
    let mut rewriter = rewriter::Rewriter::new(event_loop.create_proxy());
    let text_proxy = event_loop.create_proxy();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let reply = match event {
            Event::UserEvent(UserEvent::Ipc(message)) => {
                let message: Value = serde_json::from_str(&message).unwrap_or(Value::Null);
                let action = message["type"].as_str().unwrap_or_default();
                // Rittoku IME：足した面（作品の辞書・先読み・アプリ連動・辞書チューニング・文章から覚える）を先に、残りは 0.3.0 の Page へ
                if action.starts_with("works_") {
                    Some(works(action, &message))
                } else if action.starts_with("saki_") {
                    Some(saki(action, &message))
                } else if action.starts_with("links_") {
                    Some(links_in(&ime_dirs(), action, &message))
                } else if action.starts_with("update_") {
                    update::handle(ime_dirs().into_iter().next(), action, &message, &text_proxy)
                } else if action.starts_with("tune_") {
                    tune::handle(&ime_dirs(), action, &message, &text_proxy)
                } else if action.starts_with("text_") {
                    textlearn::handle(&ime_dirs(), action, &message, &text_proxy)
                } else if action == "about_open" {
                    about_open(&message);
                    None
                } else {
                    match page.handle(&message) {
                        Some(mut reply) => {
                            if reply["type"] == "state" {
                                reply["default_instructions"] =
                                    json!(setsuna_rewrite::DEFAULT_INSTRUCTIONS);
                            }
                            Some(reply)
                        }
                        None => rewriter.handle(action, &message),
                    }
                }
            }
            Event::UserEvent(UserEvent::Reply(reply)) if reply["type"] == "rewriter_refresh" => {
                Some(rewriter.refreshed(&reply))
            }
            Event::UserEvent(UserEvent::Reply(reply)) => Some(reply),
            #[cfg(target_os = "linux")]
            Event::UserEvent(UserEvent::Present(token)) => {
                raise::present(&window, &token);
                None
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                #[cfg(target_os = "linux")]
                if instance.is_some() {
                    raise::forget();
                }
                *control_flow = ControlFlow::Exit;
                None
            }
            _ => None,
        };
        if let Some(reply) = reply {
            let _ = webview.evaluate_script(&format!("setsuna.receive({reply})"));
        }
    });
}

/// 六徳 IME の置き場（エンジンの state.json と同じフォルダー）のうち、あるもの。新しい名前（rittoku-ime）が先、
/// 古い名前（novel-ime）があと。
/// `RITTOKU_STATE_DIR`（無ければ `NOVEL_IME_STATE_DIR`）があれば、そのフォルダー1つだけ
fn ime_dirs() -> Vec<PathBuf> {
    if let Some(d) = std::env::var_os("RITTOKU_STATE_DIR").or_else(|| std::env::var_os("NOVEL_IME_STATE_DIR")) {
        let d = PathBuf::from(d);
        return if d.is_dir() { vec![d] } else { vec![] };
    }
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    };
    base.map(|b| dirs_under(&b)).unwrap_or_default()
}

/// `base` の下の、新しい置き場と古い置き場のうちあるもの（新しい方が先）
fn dirs_under(base: &std::path::Path) -> Vec<PathBuf> {
    ["rittoku-ime", "novel-ime"].iter().map(|n| base.join(n)).filter(|d| d.is_dir()).collect()
}

/// 置き場のうち、`name` のファイルがあとに書かれた方（時刻が同じか読めなければ先の置き場）
fn newer_file(dirs: &[PathBuf], name: &str) -> Option<PathBuf> {
    let mut best: Option<(PathBuf, std::time::SystemTime)> = None;
    for p in dirs.iter().map(|d| d.join(name)).filter(|p| p.is_file()) {
        let t = std::fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
        if best.as_ref().map_or(true, |(_, bt)| t > *bt) {
            best = Some((p, t));
        }
    }
    best.map(|(p, _)| p)
}

fn read_v1(p: &std::path::Path) -> Option<Value> {
    let b = std::fs::read(p).ok()?;
    let v: Value = serde_json::from_slice(b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&b)).ok()?;
    (v["v"] == 1).then_some(v)
}

/// オリジナルIME：アプリごとに、どの作品の辞書と学習で変換するか。
/// 読むのは、核が覚えた最近打ったアプリ（typed-apps.json）と、統合が書く作品の一覧（integration-works.json）と、
/// 決まり（app-dictionaries.json）。書くのは決まりだけ。オリジナルIME の無い機械では面を出さない
fn works(action: &str, message: &Value) -> Value {
    works_in(&ime_dirs(), action, message)
}

/// `works` の中身。読むのは置き場のうちあとに書かれた方、決まりを書くのは先の置き場（新しい置き場があればそこ）
fn works_in(dirs: &[PathBuf], action: &str, message: &Value) -> Value {
    let Some(dir) = dirs.first() else {
        return json!({"type": "works", "available": false});
    };
    let rules_path = dir.join("app-dictionaries.json");
    let mut status: Option<String> = None;
    if action == "works_save" {
        let rules: Vec<Value> = message["rules"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r["app"].as_str().is_some_and(|a| !a.trim().is_empty()))
            .filter(|r| matches!(r["use"].as_str(), Some("follow" | "last" | "work" | "app")))
            .collect();
        let default = match message["default"].as_str() {
            Some(d @ ("last" | "app")) => d.to_string(),
            Some(d) if d.starts_with("work:") => d.to_string(),
            _ => "app".to_string(),
        };
        let body = json!({"v": 1, "default": default, "rules": rules});
        let tmp = rules_path.with_extension("tmp");
        status = Some(
            match std::fs::write(&tmp, body.to_string()).and_then(|_| std::fs::rename(&tmp, &rules_path)) {
                Ok(()) => "作品の辞書の決まりを保存しました。次に打つときから効きます。".into(),
                Err(e) => format!("保存できませんでした: {e}"),
            },
        );
    }
    let mut apps: Vec<String> = newer_file(dirs, "typed-apps.json").and_then(|p| read_v1(&p))
        .and_then(|v| v["apps"].as_object().map(|m| m.keys().cloned().collect()))
        .unwrap_or_default();
    apps.sort_by_key(|a| a.to_lowercase());
    let works: Vec<Value> = newer_file(dirs, "integration-works.json").and_then(|p| read_v1(&p))
        .and_then(|v| v["works"].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|w| w["workUid"].as_str().is_some_and(|u| !u.is_empty()))
        .map(|w| json!({"workUid": w["workUid"], "title": w["title"]}))
        .collect();
    let r = newer_file(dirs, "app-dictionaries.json").and_then(|p| read_v1(&p)).unwrap_or(json!({}));
    json!({
        "type": "works",
        "available": true,
        "apps": apps,
        "works": works,
        "rules": r["rules"].as_array().cloned().unwrap_or_default(),
        "default": r["default"].as_str().unwrap_or("app"),
        "status": status,
    })
}

/// アプリID の決まり（エンジンの pick::valid_app_id と同じ）：英小文字・数字・`-`・`.` で 3〜64字
fn valid_app_id(s: &str) -> bool {
    (3..=64).contains(&s.len())
        && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains("..")
}

/// 統合のアプリID（前の形の知らせ `integration-current-work.json` だけでも名乗ったものとして並べる）
const INTEGRATION_APP: &str = "novel-ai-assistant";

/// アプリ連動の口の段2：名乗った口のアプリと、作者が許したか。
/// 許しを書くのは、この設定のアプリだけ（`連携\許す.json`、先の置き場）。`links_save` の `grants` は {アプリID: 確定した字を送るか}
fn links_in(dirs: &[PathBuf], action: &str, message: &Value) -> Value {
    let Some(dir) = dirs.first() else {
        return json!({"type": "links", "available": false});
    };
    let mut apps: Vec<(String, String)> = Vec::new();
    for d in dirs {
        for e in std::fs::read_dir(d.join("連携")).into_iter().flatten().flatten() {
            let id = e.file_name().to_string_lossy().to_string();
            if !valid_app_id(&id) || apps.iter().any(|(i, _)| *i == id) {
                continue;
            }
            let Some(a) = newer_file(dirs, &format!("連携/{id}/app.json")).and_then(|p| read_v1(&p)) else { continue };
            if a["appId"].as_str() != Some(id.as_str()) {
                continue;
            }
            let name = a["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(&id).to_string();
            apps.push((id, name));
        }
    }
    if !apps.iter().any(|(i, _)| i == INTEGRATION_APP) && newer_file(dirs, "integration-current-work.json").is_some() {
        apps.push((INTEGRATION_APP.to_string(), "統合小説執筆環境".to_string()));
    }
    apps.sort_by(|a, b| a.0.cmp(&b.0));
    let mut all = newer_file(dirs, "連携/許す.json").and_then(|p| read_v1(&p)).unwrap_or(json!({"v": 1}));
    let mut status = None;
    if action == "links_save" {
        let mut g = all["grants"].as_object().cloned().unwrap_or_default();
        for (id, _) in &apps {
            let want = message["grants"][id.as_str()].as_bool().unwrap_or(false);
            let mut kinds: Vec<Value> = g.get(id).and_then(Value::as_array).cloned().unwrap_or_default();
            kinds.retain(|k| k.as_str() != Some("commit"));
            if want {
                kinds.insert(0, json!("commit"));
            }
            if kinds.is_empty() {
                g.remove(id);
            } else {
                g.insert(id.clone(), Value::Array(kinds));
            }
        }
        all = json!({"v": 1, "grants": g});
        let p = dir.join("連携").join("許す.json");
        let tmp = p.with_extension("tmp");
        status = Some(
            match std::fs::create_dir_all(dir.join("連携"))
                .and_then(|_| std::fs::write(&tmp, all.to_string()))
                .and_then(|_| std::fs::rename(&tmp, &p))
            {
                Ok(()) => "アプリ連動の許しを保存しました。次に確定したときから効きます。".to_string(),
                Err(e) => format!("保存できませんでした: {e}"),
            },
        );
    }
    let list: Vec<Value> = apps
        .iter()
        .map(|(id, name)| {
            let commit = all["grants"][id.as_str()].as_array().is_some_and(|a| a.iter().any(|k| k == "commit"));
            json!({"appId": id, "name": name, "commit": commit})
        })
        .collect();
    json!({"type": "links", "available": true, "apps": list, "status": status})
}

/// 先読みの設定の置き場（係と同じ決まり：`RITTOKU_SAKIYOMI_CONFIG`、無ければ `%LOCALAPPDATA%\rittoku-ime\先読み.json`）
fn saki(action: &str, message: &Value) -> Value {
    let p = std::env::var_os("RITTOKU_SAKIYOMI_CONFIG")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("rittoku-ime").join("先読み.json")));
    match p {
        Some(p) => saki_in(&p, action, message),
        None => json!({"type": "saki", "available": false}),
    }
}

/// 先読みの設定を読む（`saki_load`）・書く（`saki_save`）。既定は切
fn saki_in(p: &std::path::Path, action: &str, message: &Value) -> Value {
    let mut v: Value = std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .filter(Value::is_object)
        .unwrap_or(json!({}));
    let mut status = None;
    if action == "saki_save" {
        let model = message["model"].as_str().map(str::trim).filter(|m| !m.is_empty()).unwrap_or("gemma4:e4b");
        v["enabled"] = json!(message["enabled"].as_bool().unwrap_or(false));
        v["model"] = json!(model);
        v["lines"] = json!(message["lines"].as_u64().unwrap_or(3).clamp(2, 3));
        v["wait_ms"] = json!(message["wait_ms"].as_u64().unwrap_or(1200).clamp(300, 5000));
        // 六徳 IME：出し方（words：次の語を確率の順に／lines：続きの文）と、予測の形の句の数（3〜5）
        v["mode"] = json!(if message["mode"].as_str() == Some("words") { "words" } else { "lines" });
        v["words"] = json!(message["words"].as_u64().unwrap_or(5).clamp(3, 5));
        let tmp = p.with_extension("tmp");
        status = Some(
            match p
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| std::fs::write(&tmp, v.to_string()))
                .and_then(|_| std::fs::rename(&tmp, p))
            {
                Ok(()) => "先読みの設定を保存しました。次にアプリで打ち始めたときから効きます。".to_string(),
                Err(e) => format!("保存できませんでした: {e}"),
            },
        );
    }
    json!({
        "type": "saki",
        "enabled": v["enabled"].as_bool().unwrap_or(false),
        "model": v["model"].as_str().filter(|m| !m.is_empty()).unwrap_or("gemma4:e4b"),
        "lines": v["lines"].as_u64().unwrap_or(3).clamp(2, 3),
        "wait_ms": v["wait_ms"].as_u64().unwrap_or(1200).clamp(300, 5000),
        "mode": if v["mode"].as_str() == Some("words") { "words" } else { "lines" },
        "words": v["words"].as_u64().unwrap_or(5).clamp(3, 5),
        "status": status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;


    // rittoku: Rittoku IME で足した試しは tests/rittoku.rs
    mod rittoku;
}

/// Rittoku IME：「この IME について」から、exe の隣の LICENSE・THIRD_PARTY_NOTICES.md をメモ帳で開く（名前は決まった2つだけ）
fn about_open(message: &Value) {
    let name = match message["file"].as_str().unwrap_or_default() {
        "notices" => "THIRD_PARTY_NOTICES.md",
        "license" => "LICENSE",
        _ => return,
    };
    let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) else { return };
    let path = dir.join(name);
    if path.is_file() {
        let notepad = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| r"C:\Windows".into()).join("System32").join("notepad.exe");
        let _ = std::process::Command::new(notepad).arg(&path).spawn();
    }
}
