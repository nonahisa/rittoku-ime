// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// オリジナルIME：変換していないときの Backspace（enter = false）・Enter を、括弧の対のために受けるか
pub(crate) fn pair_key_at(context: &ITfContext, client_id: u32, enter: bool) -> Option<crate::pairs::PairKey> {
    let (before, after) = crate::tsf::edit_session::chars_around_caret(context, client_id)?;
    crate::pairs::pair_key(enter, before, after)
}

/// The tsf.log lines for the candidate windows among `actions`: in the
/// Debug form (`ShowCandidates { list: [..], selected: n }`) only when what
/// the user types may be logged (`typed`), else the count and the selection
/// alone (候補の字が記録に残っていた。セキュリティの確かめ).
pub(crate) fn shown_candidates_lines(actions: &[Action], typed: bool) -> Vec<String> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::ShowCandidates { list, selected } => Some(if typed {
                format!("candidates: {a:?} at_ms={}", setsuna_core::diagnostics::now_ms())
            } else {
                format!("candidates: n={} selected={selected} at_ms={}", list.len(), setsuna_core::diagnostics::now_ms())
            }),
            _ => None,
        })
        .collect()
}

/// オリジナルIME：括弧の対。このアプリが Chromium（Chrome・Edge・Electron の VS Code など）か。窓のクラス名で見て、
/// 見えないときはプロセス名で見る。返すのは見分けた手がかり（記録に書く）と、窓が分かったときはその一番上の窓
pub(crate) fn chromium_host(
    context: &ITfContext,
) -> Option<(&'static str, Option<windows::Win32::Foundation::HWND>)> {
    use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetClassNameW, GA_ROOT};
    let is_chromium_class = |hwnd: windows::Win32::Foundation::HWND| {
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut buf) };
        let class = String::from_utf16_lossy(&buf[..(n.max(0) as usize).min(buf.len())]);
        class.starts_with("Chrome_WidgetWin_") || class == "Chrome_RenderWidgetHostHWND"
    };
    if let Ok(hwnd) = unsafe { context.GetActiveView().and_then(|v| v.GetWnd()) } {
        if !hwnd.is_invalid() {
            let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
            if is_chromium_class(hwnd) || is_chromium_class(root) {
                return Some(("class", Some(if root.is_invalid() { hwnd } else { root })));
            }
        }
    }
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_ascii_lowercase()))
        .unwrap_or_default();
    const CHROMIUM_EXES: &[&str] = &[
        "chrome.exe",
        "msedge.exe",
        "code.exe",
        "brave.exe",
        "vivaldi.exe",
        "opera.exe",
    ];
    CHROMIUM_EXES.contains(&exe.as_str()).then_some(("process", None))
}

/// 自分で送る矢印のキーにつける印（dwExtraInfo。NIME の4字）
pub(crate) const PAIR_ARROW_MARK: usize = 0x4E49_4D45;

/// Rittoku IME：括弧の対。Chromium で、閉じ括弧の手前の Enter のとき、→（縦書きなら ↓。Blink は縦書きで矢印を読み替える）1回と Enter を送る
/// （→ は自分で送った矢印として通し、送った Enter は 」の後ろで、ふつうの Enter としてアプリへ行く）。
/// 前面がこの文脈の窓でない・修飾キーが押されている・送れなかったときは false（呼ぶ側はその場で改行する）
pub(crate) fn send_step_out(
    service: &SetsunaTextService_Impl,
    how: &str,
    root: Option<windows::Win32::Foundation::HWND>,
    vertical: Option<bool>,
) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_DOWN, VK_RETURN, VK_RIGHT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let key = match vertical {
        Some(true) => "down vertical=yes",
        Some(false) => "right vertical=no",
        None => "right vertical=unknown",
    };
    let skip = |why: &str| {
        setsuna_core::diagnostics::log(format!("pair: chromium ({how}) step out {key} skipped ({why})"));
        false
    };
    if [0x10, 0x11, 0x12, 0x5B, 0x5C].iter().any(|&vk| unsafe { GetAsyncKeyState(vk) } < 0) {
        return skip("modifier down");
    }
    let foreground = unsafe { GetForegroundWindow() };
    let ours = match root {
        Some(root) => foreground == root,
        None => {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(foreground, Some(&mut pid)) };
            pid == std::process::id()
        }
    };
    if !ours {
        return skip("not foreground");
    }
    let arrow = if vertical == Some(true) { VK_DOWN } else { VK_RIGHT };
    let event = |vk: VIRTUAL_KEY, up: bool, extended: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16,
                dwFlags: (if extended { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) })
                    | if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: PAIR_ARROW_MARK,
            },
        },
    };
    let inputs = [event(arrow, false, true), event(arrow, true, true), event(VK_RETURN, false, false), event(VK_RETURN, true, false)];
    let until = std::time::Instant::now() + std::time::Duration::from_millis(1000);
    {
        let mut inner = service.inner.borrow_mut();
        inner.own_arrows = Some((arrow.0 as u32, 1, until));
        inner.own_enter = Some(OwnEnter { until, tested: false });
    }
    let sent = unsafe { SendInput(&inputs, core::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        let err = unsafe { windows::Win32::Foundation::GetLastError() };
        {
            let mut inner = service.inner.borrow_mut();
            if sent == 0 {
                inner.own_arrows = None;
            }
            // 3つめが Enter を押すキー
            if sent < 3 {
                inner.own_enter = None;
            }
        }
        setsuna_core::diagnostics::log(format!("pair: chromium ({how}) step out {key} sent={sent}/{} failed: {err:?}", inputs.len()));
        return sent > 0;
    }
    setsuna_core::diagnostics::log(format!("pair: chromium ({how}) step out {key} sent={sent}/{}", inputs.len()));
    true
}

/// オリジナルIME：括弧の対。Chromium で、確定のあと閉じ括弧の数だけ ←（縦書きなら ↑）を送り、カーソルを閉じ括弧の手前へ戻す。
/// 変換中・修飾キーが押されている・前面がこの文脈の窓でない、のときは送らない（記録に理由を書く）。
/// Blink は縦書きで矢印を読み替える（editing_behavior.cc の TransposeArrowKey：縦書きの ↑ が「1字戻る」、← は次の行）。
/// 縦書きかどうかをアプリが答えないとき（unknown）は ← を送り、記録に unknown と書く
pub(crate) fn send_pair_arrows(
    service: &SetsunaTextService_Impl,
    how: &str,
    root: Option<windows::Win32::Foundation::HWND>,
    count: u32,
    vertical: Option<bool>,
) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD,
        KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
        VK_LEFT, VK_UP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let key = match vertical {
        Some(true) => "up vertical=yes",
        Some(false) => "left vertical=no",
        None => "left vertical=unknown",
    };
    let vertical = vertical.unwrap_or(false);
    let skip = |why: &str| {
        setsuna_core::diagnostics::log(format!(
            "pair: chromium ({how}) {key} x{count} skipped ({why})"
        ))
    };
    if count == 0 {
        return skip("no closers");
    }
    if service.inner.borrow().engine.is_active() {
        return skip("composing");
    }
    // Shift などが押されたままだと、← が閉じ括弧を選んでしまう
    if [0x10, 0x11, 0x12, 0x5B, 0x5C]
        .iter()
        .any(|&vk| unsafe { GetAsyncKeyState(vk) } < 0)
    {
        return skip("modifier down");
    }
    // 文脈の窓が分かれば、それが前面か（WebView2 のように IME が別のプロセスにいても見分けられる）。分からなければ前面がこのプロセスか
    let foreground = unsafe { GetForegroundWindow() };
    let ours = match root {
        Some(root) => foreground == root,
        None => {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(foreground, Some(&mut pid)) };
            pid == std::process::id()
        }
    };
    if !ours {
        return skip("not foreground");
    }
    let vk = if vertical { VK_UP } else { VK_LEFT };
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let event = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: KEYEVENTF_EXTENDEDKEY
                    | if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) },
                time: 0,
                dwExtraInfo: PAIR_ARROW_MARK,
            },
        },
    };
    let inputs: Vec<INPUT> = (0..count).flat_map(|_| [event(false), event(true)]).collect();
    service.inner.borrow_mut().own_arrows = Some((
        vk.0 as u32,
        count,
        std::time::Instant::now() + std::time::Duration::from_millis(1000),
    ));
    let sent = unsafe { SendInput(&inputs, core::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        let err = unsafe { windows::Win32::Foundation::GetLastError() };
        setsuna_core::diagnostics::log(format!(
            "pair: chromium ({how}) {key} x{count} sent={sent}/{} failed: {err:?}",
            inputs.len()
        ));
        if sent == 0 {
            service.inner.borrow_mut().own_arrows = None;
        }
        return;
    }
    setsuna_core::diagnostics::log(format!(
        "pair: chromium ({how}) {key} x{count} sent={sent}/{}",
        inputs.len()
    ));
}

/// オリジナルIME：いまのアプリのプロセス名と前面の窓の題名を、核への頼みに添える（核は作品とアプリの辞書を選ぶのに照らすだけで、
/// どこにも書かない。殻もここでは記録に書かない）
pub(crate) fn note_app_hint() {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW};
    static APP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let app = APP.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|f| f.to_string_lossy().into_owned()))
            .unwrap_or_default()
    });
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(GetForegroundWindow(), &mut buf) };
    let title = String::from_utf16_lossy(&buf[..(n.max(0) as usize).min(buf.len())]);
    setsuna_core::child_daemon::set_app_hint(app, &title);
}

/// オリジナルIME：キーの時刻と、前から押されていたか・繰り返しの数を記録に残す（字を打つキーは伏せる）
pub(crate) fn note_key_timing(what: &str, vk: u32, lparam: LPARAM) {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() % 100_000)
        .unwrap_or(0);
    let l = lparam.0 as u64;
    setsuna_core::diagnostics::log(format!(
        "key {what} vk={} t={ms} rep={} prev={}",
        // 字を打つキーは `char` に伏せる（パスワード欄でも、何を打ったかが記録に残らないように）
        key_for_log(vk),
        l & 0xFFFF,
        (l >> 30) & 1
    ));
}

/// オリジナルIME：文書の最後の行で次の行へ進むかもしれないキー（↓・←）。Shift・Ctrl・Alt・Windows キーが押されているときは扱わない
pub(crate) fn tail_arrow(kind: &KeyKind) -> Option<crate::pairs::Arrow> {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    let arrow = match kind {
        KeyKind::Down => crate::pairs::Arrow::Down,
        KeyKind::Left => crate::pairs::Arrow::Left,
        _ => return None,
    };
    let held = [0x10, 0x11, 0x12, 0x5B, 0x5C].iter().any(|&vk| unsafe { GetAsyncKeyState(vk) } < 0);
    (!held).then_some(arrow)
}

impl SetsunaTextService_Impl {
    /// オリジナルIME（IME-F-08）：変換中に押された、執筆の道具のキー（`keymap::commits_before_passing`）か
    pub(crate) fn commit_then_pass(&self, vk: u32) -> bool {
        let mods = Mods {
            ctrl: ctrl_down(),
            shift: shift_down(),
            alt: alt_down(),
            win: win_down(),
        };
        if !crate::keymap::commits_before_passing(vk, mods) {
            return false;
        }
        self.inner
            .try_borrow()
            .is_ok_and(|inner| inner.enabled && inner.engine.is_active())
    }

    /// オリジナルIME：`vk` が、括弧の対で Chromium へ自分で送った矢印なら Some（true は食べる＝変換が始まっていて、
    /// 先打ちの字に追い越された）。数え過ぎても、本物の矢印で左の文脈を忘れるだけで済む向きにしてある
    pub(crate) fn own_arrow(&self, vk: u32) -> Option<bool> {
        let mut inner = self.inner.try_borrow_mut().ok()?;
        let (want, left, until) = inner.own_arrows?;
        if std::time::Instant::now() > until {
            inner.own_arrows = None;
            return None;
        }
        if vk != want {
            return None;
        }
        inner.own_arrows = (left > 1).then_some((want, left - 1, until));
        let eat = inner.engine.is_active();
        drop(inner);
        setsuna_core::diagnostics::log(format!(
            "pair: own arrow {}",
            if eat { "held (composing)" } else { "passed" }
        ));
        Some(eat)
    }
}

/// rittoku: 」の手前の Enter で外へ出るとき、自分で送った Enter（`send_step_out`）。届いたら1回だけ、そのままアプリへ通す。
/// → を送ってもアプリの字の並びがまだ替わっていないと、カーソルのすぐ後ろは 」 のままに見え、もう一度外へ出る動きを
/// していた（統合の原稿エディターで見た。カーソルが1行余分に進む）
#[derive(Debug, Clone, Copy)]
pub(crate) struct OwnEnter {
    pub(crate) until: std::time::Instant,
    /// OnTestKeyDown で1回通した（続く OnKeyDown も同じ Enter。次の OnTestKeyDown は別の Enter）
    pub(crate) tested: bool,
}

/// いま来た Enter（`test`：OnTestKeyDown）が、自分で送った Enter か
pub(crate) fn own_enter_passes(state: &mut Option<OwnEnter>, test: bool, now: std::time::Instant) -> bool {
    let Some(own) = state.take() else { return false };
    if now > own.until || (test && own.tested) {
        return false;
    }
    if test {
        *state = Some(OwnEnter { tested: true, ..own });
    }
    true
}

impl SetsunaTextService_Impl {
    /// `vk` が、」の外へ出るために自分で送った Enter なら、アプリへ通す（変換が始まっていれば、いつもどおりに扱う）
    pub(crate) fn own_enter(&self, vk: u32, test: bool) -> bool {
        if vk != 0x0D {
            return false;
        }
        let Ok(mut inner) = self.inner.try_borrow_mut() else { return false };
        if !own_enter_passes(&mut inner.own_enter, test, std::time::Instant::now()) || inner.engine.is_active() {
            return false;
        }
        drop(inner);
        setsuna_core::diagnostics::log("pair: own enter passed".to_string());
        self.note_passthrough(vk);
        true
    }
}
