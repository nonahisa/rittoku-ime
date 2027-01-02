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
mod elevated;
mod learned;
mod report;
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
    /// rittoku: 組み上げた障害報告用の記録（画面に見せ、［保存］でこの字のまま書く）
    Report(Result<report::Report, String>),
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

/// What WebView2 fetched or kept in the settings' folder that the page never
/// uses: its components (a DRM module, ad-block lists, speech recognition,
/// their downloads) and its crash dumps, 120 MB on a PC where nothing turned
/// them off. Gone before the webview starts (one settings window at a time:
/// no browser process of ours has them open); the profile and the shader
/// cache stay. Not when elevated: the folder is the user's to write, and a
/// link put in it would take the delete elsewhere with an administrator's
/// rights.
#[cfg(windows)]
fn prune_webview_data(dir: &std::path::Path) {
    if setsuna_core::config::process_is_elevated() {
        return;
    }
    let web = dir.join("EBWebView");
    for sub in [
        "Crashpad",
        "WidevineCdm",
        "component_crx_cache",
        "Subresource Filter",
        "Speech Recognition",
    ] {
        let _ = std::fs::remove_dir_all(web.join(sub));
    }
}

// rittoku: 窓の題名（元の多重起動の守りは、この題名で開いている窓を探す）
const TITLE: &str = "Rittoku IME 設定";

/// rittoku: 窓の中の大きさ。画面より大きいと、いちばん下の知らせと［保存］が画面の外に出て見えない（別の PC）。
/// 題名の行とタスクバーの分を空ける。`screen` は拡大率で割った画面の大きさ（分からなければ None）
fn window_size(screen: Option<(f64, f64)>) -> (f64, f64) {
    let (w, h) = screen.unwrap_or((f64::MAX, f64::MAX));
    ((w - 40.0).clamp(480.0, 980.0), (h - 110.0).clamp(300.0, 780.0))
}

#[cfg(test)]
mod window_tests {
    #[test]
    fn the_window_fits_a_small_screen() {
        assert_eq!(super::window_size(None), (980.0, 780.0));
        assert_eq!(super::window_size(Some((2560.0, 1440.0))), (980.0, 780.0));
        for (w, h) in [(1366.0, 768.0), (1280.0, 720.0), (1536.0, 864.0), (1097.0, 617.0)] {
            let (ww, hh) = super::window_size(Some((w, h)));
            assert!(ww < w && hh + 100.0 <= h, "{w}x{h} → {ww}x{hh}");
        }
    }
}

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

/// rittoku: 引数の頼み（`--register 字 [読み]`・`--learn 字`）を、頁へ渡す形に。字は 200 字まで
fn open_request(args: &[String]) -> Option<Value> {
    let at = |flag: &str| args.iter().position(|a| a == flag);
    let ok = |s: &str| (1..=200).contains(&s.chars().count());
    if let Some(i) = at("--register") {
        let word = args.get(i + 1).filter(|w| ok(w))?;
        let reading = args.get(i + 2).filter(|r| r.chars().count() <= 200).cloned().unwrap_or_default();
        return Some(json!({"type": "open_request", "kind": "register", "word": word, "reading": reading}));
    }
    if let Some(i) = at("--learn") {
        let text = args.get(i + 1).filter(|t| ok(t))?;
        return Some(json!({"type": "open_request", "kind": "learn", "text": text}));
    }
    // 入力モードのメニューの「不具合報告…」：不具合の報告の段を開く
    if at("--report").is_some() {
        return Some(json!({"type": "open_request", "kind": "report"}));
    }
    None
}

/// rittoku: Store 版のアプリ（Claude アプリなど）の中の IME から開かれると、このアプリの書いた物もそのアプリの写しに入り、保存した設定や
/// 単語がほかのアプリに効かない。エクスプローラーに頼んで外に起こし直して、こちらは終わる（点検）。
/// エンジンの口（`run-outside`）は使わない：Store 版のアプリの子はパッケージの名前を持たず、名前を見て外へ出すその口では出られない。
/// 起こし直せなければ、このまま開いて保存を断る（`read_only`）
#[cfg(windows)]
fn go_outside(args: &[String]) -> bool {
    if args.iter().any(|a| a == OUTSIDE_ARG) || setsuna_core::config::process_is_elevated() || !setsuna_core::shared_file::redirected() {
        return false;
    }
    let Ok(me) = std::env::current_exe() else { return false };
    let mut line = String::from(OUTSIDE_ARG);
    for a in args.iter().skip(1) {
        line.push(' ');
        line.push_str(&quoted(a));
    }
    // エクスプローラーが固まっていると、答えがいつまでも来ない。待つのは10秒までで、あとはこのまま開く
    within(std::time::Duration::from_secs(10), move || shell_open(&me, &line)).unwrap_or(false)
}

/// `f` を別のスレッドで動かし、`limit` のうちに終わればその答え
#[cfg(any(windows, test))]
fn within<T: Send + 'static>(limit: std::time::Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(limit).ok()
}

/// 外に起こし直した印（もう一度は起こし直さない）
#[cfg(windows)]
const OUTSIDE_ARG: &str = "--outside";

/// 引数1つを、CommandLineToArgvW で元に戻る形に：" の前の \ は2倍にし、" は \" にする
#[cfg(windows)]
fn quoted(a: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        if c == '\\' {
            slashes += 1;
            continue;
        }
        out.extend(std::iter::repeat_n('\\', if c == '"' { slashes * 2 + 1 } else { slashes }));
        slashes = 0;
        out.push(c);
    }
    out.extend(std::iter::repeat_n('\\', slashes * 2));
    out.push('"');
    out
}

/// 動いているエクスプローラーに、プログラムを起こしてもらう（起きた物はエクスプローラーの子になり、Store 版のアプリの外で動く）
#[cfg(windows)]
fn shell_open(exe: &std::path::Path, args: &str) -> bool {
    use windows::core::{Interface, Result, BSTR, VARIANT};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, IDispatch, IServiceProvider, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{
        IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SID_STopLevelBrowser, ShellWindows, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH,
    };
    use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY, SW_SHOWNORMAL};
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        // 誤りの値も COM の物を持つので、後始末の前に捨てる
        let done = (|| -> Result<()> {
            let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
            let mut hwnd = 0;
            let desktop = windows.FindWindowSW(&VARIANT::from(0i32), &VARIANT::new(), SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
            let browser: IShellBrowser = desktop.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
            let folder: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
            let shell: IShellDispatch2 = folder.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
            // 外で起きたほうが前に出られるように
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            shell.ShellExecute(
                &BSTR::from(exe.to_string_lossy().as_ref()),
                &VARIANT::from(BSTR::from(args)),
                &VARIANT::new(),
                &VARIANT::new(),
                &VARIANT::from(SW_SHOWNORMAL.0),
            )
        })()
        .is_ok();
        if com {
            CoUninitialize();
        }
        done
    }
}

/// rittoku: 断りの文は「管理者として」と書いてある。Store 版のアプリの中で断ったときは、そのわけに替える
fn say_why(reply: &mut Value) {
    if setsuna_core::config::process_is_elevated() || !setsuna_core::shared_file::redirected() {
        return;
    }
    if let Some(s) = reply["status"].as_str() {
        reply["status"] = json!(s.replace("管理者として実行中は", "ほかのアプリの中で開いているため"));
    }
}

/// あとから起きた設定のアプリが、開いている設定のアプリへ頼みを置く所
fn request_file() -> Option<PathBuf> {
    setsuna_core::config::config_dir().map(|d| d.join("settings-request.json"))
}

/// 置かれた頼みを読んで消す（無ければ None）
fn take_request_file() -> Option<Value> {
    let path = request_file()?;
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    let v: Value = serde_json::from_str(&text).ok()?;
    (v["type"] == "open_request").then_some(v)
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

/// rittoku: 窓を開かずに終わるときの知らせ
#[cfg(windows)]
fn tell(text: &str) {
    use windows::core::HSTRING;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND};
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(TITLE), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND);
    }
}
#[cfg(not(windows))]
fn tell(text: &str) {
    eprintln!("{text}");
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
    // Rittoku IME：画面なしで障害報告用の記録を書き出す（試しの台本から。`--write-report [--hours N] --out <結果の JSON>`）
    if args.iter().any(|a| a == "--write-report") {
        let hours = args.iter().position(|a| a == "--hours").and_then(|i| args.get(i + 1)).and_then(|h| h.parse().ok()).unwrap_or(24);
        let v = report::headless(report::Places::real(ime_dirs().into_iter().next()), hours);
        if let Some(out) = args.iter().position(|a| a == "--out").and_then(|i| args.get(i + 1)) {
            let _ = std::fs::write(out, v.to_string());
        }
        std::process::exit(0);
    }
    #[cfg(windows)]
    if go_outside(&args) {
        return Ok(());
    }
    // rittoku: 変換キーのメニューの「単語を登録」「この文を学習」（IME が `--register 字 読み`・`--learn 字` で開く）
    let mut request = open_request(&args);
    // held until the process ends: the event loop below never returns
    let Some(instance) = first_instance() else {
        // 開いている設定のアプリへ、頼みを置いて前に出す（前に出たときに読む）
        if let (Some(r), Some(path)) = (&request, request_file()) {
            if std::fs::write(path, r.to_string()).is_err() {
                show_open_window();
                tell("開いている設定画面に要求を渡せませんでした。設定画面を閉じてから、もう一度選択してください。");
                return Ok(());
            }
        }
        show_open_window();
        return Ok(());
    };
    // 頁が読み込みを終えてから渡す（頁の `request_load`）
    let mut page_ready = false;
    // 前に置かれたまま読まれなかった頼みは捨てる（ふつうに開いたときに古い字の行を足さない）
    if let Some(path) = request_file() {
        let _ = std::fs::remove_file(path);
    }
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let screen = event_loop.primary_monitor().map(|m| {
        let s = m.size().to_logical::<f64>(m.scale_factor());
        (s.width, s.height)
    });
    let (width, height) = window_size(screen);
    let mut builder = WindowBuilder::new();
    if let Some((w, h)) = screen {
        // Windows に任せると、開くたびに右下へずらして置かれ、画面に入る大きさでも下が切れることがある。まん中に置く
        builder = builder.with_position(tao::dpi::LogicalPosition::new((w - width) / 2.0, ((h - height - 90.0) / 2.0).max(0.0)));
    }
    let window = builder
        .with_title(TITLE)
        .with_inner_size(tao::dpi::LogicalSize::new(width, height))
        .with_min_inner_size(tao::dpi::LogicalSize::new(480.0, 420.0_f64.min(height)))
        // Rittoku IME：窓の印（作者が選んだ「あ」の札。res/rittoku-ime-64.rgba は dev の が書く）
        .with_window_icon(tao::window::Icon::from_rgba(include_bytes!("../res/rittoku-ime-64.rgba").to_vec(), 64, 64).ok())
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
    let data_dir = webview_data_dir();
    #[cfg(windows)]
    if let Some(dir) = &data_dir {
        prune_webview_data(dir);
    }
    #[cfg(windows)]
    let mut context = wry::WebContext::new(data_dir);
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows;
        // wry's own (in place of which these go), and none of the browser's
        // components fetched (a DRM module, ad-block lists, speech: 55 MB
        // the page never uses) nor its crash dumps kept
        WebViewBuilder::new_with_web_context(&mut context).with_additional_browser_args(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
             --disable-component-update --disable-breakpad --disable-crash-reporter",
        )
    };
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
    let report_proxy = event_loop.create_proxy();
    let mut report_session = report::Session::default();
    #[cfg(windows)]
    {
        use tao::platform::windows::WindowExtWindows;
        report_session.hwnd = window.hwnd();
    }
    let elevated = setsuna_settings::read_only();
    // rittoku: 閉じるときに、保存していない直しがあるかを画面に訊いたか
    let mut close_asked = false;
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        let reply = match event {
            Event::UserEvent(UserEvent::Ipc(message)) => {
                let message: Value = serde_json::from_str(&message).unwrap_or(Value::Null);
                let action = message["type"].as_str().unwrap_or_default();
                if action == "request_load" {
                    page_ready = true;
                    let r = request.take();
                    if let Some(r) = r {
                        let _ = webview.evaluate_script(&format!("setsuna.receive({r})"));
                    }
                    return;
                }
                // rittoku: 閉じるときの画面の答え（下の CloseRequested）
                if action == "close_ok" {
                    #[cfg(target_os = "linux")]
                    if instance.is_some() {
                        raise::forget();
                    }
                    *control_flow = ControlFlow::Exit;
                    return;
                }
                if action == "close_cancel" {
                    close_asked = false;
                    return;
                }
                // rittoku: 管理者として開いた設定からは、足した面の保存とエンジンの起動をしない（elevated.rs。0.4.0 の 638009b と同じ考え）
                let (action, refused) = match elevated::refuse(elevated, action) {
                    None => (action, None),
                    Some(elevated::Refusal::Show(load, why)) => (load, Some(why)),
                    Some(elevated::Refusal::Reply(mut reply)) => {
                        say_why(&mut reply);
                        let _ = webview.evaluate_script(&format!("setsuna.receive({reply})"));
                        return;
                    }
                };
                // Rittoku IME：足した面（作品の辞書・先読み・アプリ連動・辞書チューニング・文章から覚える）を先に、残りは 0.3.0 の Page へ
                let mut reply = if action.starts_with("works_") {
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
                } else if action == "report_make" {
                    // 組み立ては重いので別のスレッドで（記録を読み、網を通す）
                    let hours = message["hours"].as_u64().unwrap_or(24) as u32;
                    let proxy = report_proxy.clone();
                    std::thread::spawn(move || {
                        let r = match report::Places::real(ime_dirs().into_iter().next()) {
                            Some(p) => {
                                let now = chrono::Local::now().naive_local();
                                report::build(&p, hours, now, &report::make_id(now), &report::machine_names())
                            }
                            None => Err("記録のフォルダーが見つかりません".into()),
                        };
                        let _ = proxy.send_event(UserEvent::Report(r));
                    });
                    None
                } else if action.starts_with("report_") {
                    let places = report::Places::real(ime_dirs().into_iter().next());
                    report_session.handle(places.as_ref(), action, &message)
                } else if action == "copy" {
                    let text = message["text"].as_str().unwrap_or_default();
                    Some(json!({"type": "copied", "ok": !text.is_empty() && report::clipboard::set(report_session.hwnd, text)}))
                } else if action == "dict_export" {
                    // 保存先を訊く窓は、画面の動きを止めないように別のスレッドで出す
                    let (proxy, hwnd) = (text_proxy.clone(), report_session.hwnd);
                    std::thread::spawn(move || {
                        let reply = setsuna_settings::nothing_to_export().or_else(|| {
                            let name = format!("RittokuIME_辞書_{}.txt", chrono::Local::now().format("%Y%m%d"));
                            match ask_where_to_save(hwnd, &name) {
                                Ok(to) => to.map(|p| setsuna_settings::export_dictionary(&p)),
                                Err(e) => Some(json!({"type": "dict", "failed": true, "status": format!("保存先の選択画面を表示できませんでした: {e}")})),
                            }
                        });
                        if let Some(reply) = reply {
                            let _ = proxy.send_event(UserEvent::Reply(reply));
                        }
                    });
                    None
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
                };
                if let (Some(reply), Some(why)) = (reply.as_mut(), refused) {
                    reply["status"] = json!(why);
                    reply["failed"] = json!(true);
                }
                if let Some(reply) = reply.as_mut() {
                    say_why(reply);
                }
                reply
            }
            Event::UserEvent(UserEvent::Reply(reply)) if reply["type"] == "rewriter_refresh" => {
                Some(rewriter.refreshed(&reply))
            }
            Event::UserEvent(UserEvent::Reply(reply)) => Some(reply),
            Event::UserEvent(UserEvent::Report(r)) => Some(report_session.shown_reply(r)),
            #[cfg(target_os = "linux")]
            Event::UserEvent(UserEvent::Present(token)) => {
                raise::present(&window, &token);
                None
            }
            // rittoku: あとから起きた設定のアプリが置いた頼み（前に出たときに読む）
            Event::WindowEvent {
                event: WindowEvent::Focused(true),
                ..
            } if page_ready => take_request_file(),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                // rittoku: 保存していない直しがあれば、画面が訊く。画面が答えないときも、もう一度閉じれば終わる
                if page_ready && !close_asked {
                    close_asked = true;
                    let _ = webview.evaluate_script("setsuna.closing()");
                    return;
                }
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

/// 名前を付けて保存の窓で、保存先を訊く（やめたら None）。呼ぶスレッドは、ほかに使っていないもの
#[cfg(windows)]
fn ask_where_to_save(hwnd: isize, name: &str) -> Result<Option<PathBuf>, String> {
    use windows::core::{w, HSTRING};
    use windows::Win32::Foundation::{ERROR_CANCELLED, HANDLE, HWND};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{Common::COMDLG_FILTERSPEC, FOLDERID_Documents, FileSaveDialog, IFileSaveDialog, IShellItem, SHGetKnownFolderItem, FOS_FORCEFILESYSTEM, KF_FLAG_DEFAULT, SIGDN_FILESYSPATH};
    let ask = || -> windows::core::Result<Option<PathBuf>> {
        unsafe {
            let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("テキスト"), pszSpec: w!("*.txt") }])?;
            d.SetDefaultExtension(w!("txt"))?;
            d.SetFileName(&HSTRING::from(name))?;
            // 前に保存した所が無いときの初めの場所。決めないと、起こした所（System32 など、書けないフォルダー）が開く
            if let Ok(documents) = SHGetKnownFolderItem::<_, IShellItem>(&FOLDERID_Documents, KF_FLAG_DEFAULT, HANDLE::default()) {
                let _ = d.SetDefaultFolder(&documents);
            }
            d.SetOptions(d.GetOptions()? | FOS_FORCEFILESYSTEM)?;
            match d.Show(HWND(hwnd as *mut core::ffi::c_void)) {
                Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
                r => r?,
            }
            let p = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = p.to_hstring().map(|s| PathBuf::from(s.to_os_string()));
            CoTaskMemFree(Some(p.0 as *const _));
            path.map(Some)
        }
    };
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(|e| e.message())?;
        let r = ask().map_err(|e| e.message());
        CoUninitialize();
        r
    }
}
#[cfg(not(windows))]
fn ask_where_to_save(_: isize, _: &str) -> Result<Option<PathBuf>, String> {
    Err("この OS には対応していません".into())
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

/// ほかのプロセスが一瞬つかんでいるだけなら、少し待って読み直す
fn read_again(p: &std::path::Path) -> std::io::Result<Vec<u8>> {
    let mut left = 4;
    loop {
        match std::fs::read(p) {
            Err(e) if left > 0 && e.kind() != std::io::ErrorKind::NotFound => {
                left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            r => return r,
        }
    }
}

fn read_v1(p: &std::path::Path) -> Option<Value> {
    let b = read_again(p).ok()?;
    let v: Value = serde_json::from_slice(b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&b)).ok()?;
    (v["v"] == 1).then_some(v)
}

/// あるのに読めない（ほかのプロセスが開いている・壊れている・`ok` でない形）か。読めないまま保存すると、
/// 画面に出ていない分が消えるので、保存を断る
fn unreadable(p: &std::path::Path, ok: impl Fn(&Value) -> bool) -> bool {
    match read_again(p) {
        Ok(b) => !serde_json::from_slice::<Value>(b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&b)).is_ok_and(|v| ok(&v)),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}
/// 読めないときの答え。画面は、いま持っている物を残し、一度も読めていなければ保存の代わりに読み直す
/// （空で出すと、次の保存で前の分が全部消える。点検）
fn refused(kind: &str, p: &std::path::Path) -> Value {
    json!({"type": kind, "available": true, "unreadable": true, "failed": true,
        "status": format!("以前の設定ファイルを読み込めないため、変更せずに中止しました。解決しない場合は、このファイルの名前を変更すると新しく作成されます: {}", p.display())})
}
/// 書けなかったときの答え。画面は、直した分を残す
fn not_saved(kind: &str, e: &std::io::Error) -> Value {
    json!({"type": kind, "available": true, "keep": true, "failed": true, "status": format!("保存できませんでした: {e}")})
}
fn put(p: &std::path::Path, v: &Value) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    setsuna_core::shared_file::replace(p, v.to_string().as_bytes())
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
    if let Some(p) = newer_file(dirs, "app-dictionaries.json").filter(|p| unreadable(p, |v| v["v"] == 1)) {
        return refused("works", &p);
    }
    if action == "works_save" {
        let rules: Vec<Value> = message["rules"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r["app"].as_str().is_some_and(|a| !a.trim().is_empty()))
            .filter(|r| matches!(r["use"].as_str(), Some("follow" | "last" | "work" | "app" | "titled")))
            .collect();
        let default = match message["default"].as_str() {
            Some(d @ ("last" | "app")) => d.to_string(),
            Some(d) if d.starts_with("work:") => d.to_string(),
            _ => "app".to_string(),
        };
        let body = json!({"v": 1, "default": default, "rules": rules});
        if let Err(e) = put(&rules_path, &body) {
            return not_saved("works", &e);
        }
        status = Some("作品の辞書の設定を保存しました。次の入力から反映されます。".into());
    }
    let mut apps: Vec<String> = newer_file(dirs, "typed-apps.json").and_then(|p| read_v1(&p))
        .and_then(|v| v["apps"].as_object().map(|m| m.keys().cloned().collect()))
        .unwrap_or_default();
    apps.sort_by_key(|a| a.to_lowercase());
    let works = listed_works(dirs);
    let r = newer_file(dirs, "app-dictionaries.json").and_then(|p| read_v1(&p)).unwrap_or(json!({}));
    json!({
        "type": "works",
        "available": true,
        "apps": apps,
        "works": works,
        "rules": r["rules"].as_array().cloned().unwrap_or_default(),
        "default": r["default"].as_str().unwrap_or("app"),
        "status": status,
        "failed": false,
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

/// 名乗ったアプリの作品の一覧（`連携\\<アプリID>\\works.json`）を全部並べる。統合の前の形の一覧は、同じ番号の作品が新しい方に無いときだけ足す。
/// 欄の名前は一般の `id` を正に、前の `workUid` も読む（エンジンの `pick.rs` の `works` と同じ決まり。アプリ連動の口の案 6章）
fn listed_works(dirs: &[PathBuf]) -> Vec<Value> {
    let mut files: Vec<String> = named_apps(dirs).into_iter().map(|(id, _)| format!("連携/{id}/works.json")).collect();
    files.push("integration-works.json".into());
    let mut out: Vec<Value> = Vec::new();
    for f in files {
        let Some(v) = newer_file(dirs, &f).and_then(|p| read_v1(&p)) else { continue };
        for w in v["works"].as_array().into_iter().flatten() {
            let id = [&w["id"], &w["workUid"]].into_iter().filter_map(Value::as_str).find(|u| !u.is_empty());
            if let Some(id) = id.filter(|id| !out.iter().any(|o| o["workUid"] == **id)) {
                out.push(json!({"workUid": id, "title": w["title"]}));
            }
        }
    }
    out
}

/// 名乗った口のアプリ（アプリID, 名前）。フォルダーの名前と `appId` が合うものだけ、アプリID の順
fn named_apps(dirs: &[PathBuf]) -> Vec<(String, String)> {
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
    apps.sort_by(|a, b| a.0.cmp(&b.0));
    apps
}

/// 統合のアプリID（前の形の知らせ `integration-current-work.json` だけでも名乗ったものとして並べる）
const INTEGRATION_APP: &str = "novel-ai-assistant";

/// アプリ連動の口の段2：名乗った口のアプリと、作者が許したか。
/// 許しを書くのは、この設定のアプリだけ（`連携\許す.json`、先の置き場）。`links_save` の `grants` は {アプリID: 確定した字を送るか}
fn links_in(dirs: &[PathBuf], action: &str, message: &Value) -> Value {
    let Some(dir) = dirs.first() else {
        return json!({"type": "links", "available": false});
    };
    let mut apps = named_apps(dirs);
    if !apps.iter().any(|(i, _)| i == INTEGRATION_APP) && newer_file(dirs, "integration-current-work.json").is_some() {
        apps.push((INTEGRATION_APP.to_string(), "統合小説執筆環境".to_string()));
    }
    apps.sort_by(|a, b| a.0.cmp(&b.0));
    if let Some(p) = newer_file(dirs, "連携/許す.json").filter(|p| unreadable(p, |v| v["v"] == 1)) {
        return refused("links", &p);
    }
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
        if let Err(e) = put(&dir.join("連携").join("許す.json"), &all) {
            return not_saved("links", &e);
        }
        status = Some("確定文字の送り先の設定を保存しました。次に確定した文字から反映されます。".to_string());
    }
    let list: Vec<Value> = apps
        .iter()
        .map(|(id, name)| {
            let commit = all["grants"][id.as_str()].as_array().is_some_and(|a| a.iter().any(|k| k == "commit"));
            json!({"appId": id, "name": name, "commit": commit})
        })
        .collect();
    json!({"type": "links", "available": true, "apps": list, "status": status, "failed": false})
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
    if unreadable(p, Value::is_object) {
        return refused("saki", p);
    }
    let mut v: Value = read_again(p)
        .ok()
        .and_then(|b| serde_json::from_slice(b.strip_prefix(&[0xEF, 0xBB, 0xBF][..]).unwrap_or(&b)).ok())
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
        // 六徳 IME：打っている間（候補の窓が無いとき）も先読みの小窓を出すか（既定は入）
        v["while_typing"] = json!(message["while_typing"].as_bool().unwrap_or(true));
        if let Err(e) = put(p, &v) {
            return not_saved("saki", &e);
        }
        status = Some("先読みの設定を保存しました。次にアプリで入力を始めたときから反映されます。".to_string());
    }
    json!({
        "type": "saki",
        "enabled": v["enabled"].as_bool().unwrap_or(false),
        "model": v["model"].as_str().filter(|m| !m.is_empty()).unwrap_or("gemma4:e4b"),
        "lines": v["lines"].as_u64().unwrap_or(3).clamp(2, 3),
        "wait_ms": v["wait_ms"].as_u64().unwrap_or(1200).clamp(300, 5000),
        "mode": if v["mode"].as_str() == Some("words") { "words" } else { "lines" },
        "words": v["words"].as_u64().unwrap_or(5).clamp(3, 5),
        "while_typing": v["while_typing"].as_bool().unwrap_or(true),
        "status": status,
        "failed": false,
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

#[cfg(test)]
mod open_request_tests {
    use super::open_request;
    fn a(v: &[&str]) -> Vec<String> {
        std::iter::once("rittoku-ime-settings.exe").chain(v.iter().copied()).map(String::from).collect()
    }
    #[test]
    fn the_request_from_the_menu() {
        let r = open_request(&a(&["--register", "傘", "かさ"])).unwrap();
        assert_eq!((r["kind"].as_str(), r["word"].as_str(), r["reading"].as_str()), (Some("register"), Some("傘"), Some("かさ")));
        // 読みが推せなかったとき（空の字・無い）
        assert_eq!(open_request(&a(&["--register", "鬱金", ""])).unwrap()["reading"], "");
        assert_eq!(open_request(&a(&["--register", "鬱金"])).unwrap()["reading"], "");
        let r = open_request(&a(&["--learn", "雨が降る。"])).unwrap();
        assert_eq!((r["kind"].as_str(), r["text"].as_str()), (Some("learn"), Some("雨が降る。")));
        // 頼みでない・字が無い・長すぎる
        assert!(open_request(&a(&[])).is_none());
        assert!(open_request(&a(&["--register"])).is_none());
        assert!(open_request(&a(&["--learn", ""])).is_none());
        assert!(open_request(&a(&["--learn", &"あ".repeat(201)])).is_none());
        // 入力モードのメニューの「不具合報告…」
        assert_eq!(open_request(&a(&["--report"])).unwrap()["kind"], "report");
    }
}
