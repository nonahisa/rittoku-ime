// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// オリジナルIME：変換していないときの Backspace（enter = false）・Enter を、括弧の対のために受けるか
pub(crate) fn pair_key_at(context: &ITfContext, client_id: u32, enter: bool) -> Option<crate::pairs::PairKey> {
    // パスワード欄などでは、前後の字も読まない
    if takes_no_text(context) {
        return None;
    }
    let (before, after) = crate::tsf::edit_session::chars_around_caret(context, client_id)?;
    crate::pairs::pair_key(enter, before, after)
}

/// アプリがこの文脈に「キー入力なし」か「空の文脈」の印を付けているか。Chromium（Chrome・Edge・Electron）は、パスワード欄と、
/// 入力欄の無い所（ページの余白）に両方を付ける（ui/base/ime/win/tsf_bridge.cc の InitializeDisabledContext）
fn keyboard_disabled(context: &ITfContext) -> bool {
    context.cast::<ITfCompartmentMgr>().is_ok_and(|marks| {
        [GUID_COMPARTMENT_KEYBOARD_DISABLED, GUID_COMPARTMENT_EMPTYCONTEXT].iter().any(|guid| {
            unsafe { marks.GetCompartment(guid) }.is_ok_and(|c| crate::tsf::mode::read_open(&c) == Some(true))
        })
    })
}

/// この文脈は字を受けないか（読むだけの欄も）。元の setsuna-ime 0.4.1（b5583df）の見分け。TSF はキーを止めないので、IME の側で通す
pub(crate) fn takes_no_text(context: &ITfContext) -> bool {
    let read_only = unsafe { context.GetStatus() }.is_ok_and(|s| s.dwDynamicFlags & TF_SD_READONLY != 0);
    read_only || keyboard_disabled(context)
}

/// 欄の種類（`field_of`）に、文脈の印を足す。Chromium のパスワード欄は IS_PASSWORD でなく IS_PRIVATE で来るので、
/// 印があれば変換しない。IS_PRIVATE だけでは止めない（シークレットウィンドウのふつうの欄も IS_PRIVATE）。
/// 表示を A で始めるのはパスワード欄だけ：入力欄の無い所は IS_PRIVATE が付かず、余白を押すたびに あ／A が替わらないようにする
pub(crate) fn field_in(context: &ITfContext, scopes: &[InputScope]) -> Field {
    let field = field_of(scopes);
    if !takes_no_text(context) {
        return field;
    }
    Field { private: true, secret: true, starts_off: field.starts_off || (field.private && keyboard_disabled(context)) }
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
/// 前面がこの文脈の窓でない・修飾キーが押されている・送れなかったときは false（呼ぶ側はその場で改行する）。
/// `enter` が false なら、閉じカッコのキーで後ろへ出るだけ（Enter は送らない）。このときは Shift が押されていてもよい
/// （）は Shift を押しながら打つ。押したままの → は字を選んでしまうので、放してから送り、押し直す）
pub(crate) fn send_step_out(
    service: &SetsunaTextService_Impl,
    how: &str,
    root: Option<windows::Win32::Foundation::HWND>,
    vertical: Option<bool>,
    enter: bool,
) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_DOWN, VK_LSHIFT, VK_RETURN, VK_RIGHT, VK_RSHIFT,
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
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } < 0;
    if [0x11, 0x12, 0x5B, 0x5C].into_iter().any(down) || (enter && down(0x10)) {
        return skip("modifier down");
    }
    if !enter && keys_waiting() {
        return skip("keys waiting");
    }
    // 右 Shift は、放したつもりでも左として扱われるおそれがある（→ が字を選んで、次の字が閉じカッコを消す）。送らずに書く
    if down(VK_RSHIFT.0 as i32) {
        return skip("right shift down");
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
    let mut inputs = vec![event(arrow, false, true), event(arrow, true, true)];
    if enter {
        inputs.extend([event(VK_RETURN, false, false), event(VK_RETURN, true, false)]);
    }
    let until = std::time::Instant::now() + std::time::Duration::from_millis(1000);
    {
        let mut inner = service.inner.borrow_mut();
        inner.own_arrows = Some((arrow.0 as u32, 1, until));
        if enter {
            inner.own_enter = Some(OwnEnter { until, tested: false });
        }
    }
    // Shift は送る直前に1回だけ見る（見てから送るまでに放されると、押し直した分だけが残る）
    let lifted = down(VK_LSHIFT.0 as i32) as usize;
    if lifted > 0 {
        inputs.insert(0, event(VK_LSHIFT, true, false));
        inputs.push(event(VK_LSHIFT, false, false));
    }
    let sent = unsafe { SendInput(&inputs, core::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        let err = unsafe { windows::Win32::Foundation::GetLastError() };
        // 矢印を押すキーまで行ったか。放した Shift は押し直す
        let stepped = sent as usize > lifted;
        if lifted > 0 && sent > 0 {
            unsafe { SendInput(&[event(VK_LSHIFT, false, false)], core::mem::size_of::<INPUT>() as i32) };
        }
        {
            let mut inner = service.inner.borrow_mut();
            if !stepped {
                inner.own_arrows = None;
            }
            // Shift を放すキーを除いて3つめが Enter を押すキー
            if (sent as usize) < 3 + lifted {
                inner.own_enter = None;
            }
        }
        setsuna_core::diagnostics::log(format!("pair: chromium ({how}) step out {key} sent={sent}/{} failed: {err:?}", inputs.len()));
        return stepped;
    }
    setsuna_core::diagnostics::log(format!("pair: chromium ({how}) step out {key} sent={sent}/{}", inputs.len()));
    true
}

/// 字を打つ・直す・送るキー（修飾キー・IME のキー・マウスのボタンは入れない。IME のキーは、放した知らせが来ずに押されたまま残ることがある）
const TYPING_KEYS: [std::ops::RangeInclusive<i32>; 7] = [0x08..=0x09, 0x0D..=0x0D, 0x20..=0x2E, 0x30..=0x39, 0x41..=0x5A, 0x60..=0x6F, 0xBA..=0xE2];

/// rittoku: まだ受け取っていないキーがあるか。あれば、自分で送る矢印はその後ろに並び、続きの字に追い越される。
/// いまは押されているのに、受け取ったキーまででは押されていない物を探す。GetQueueStatus(QS_KEY) は使えない：IME が呼ばれる時点では、
/// いま受けているキー自身がまだ列にあり、いつも「ある」と返る（0.12.5 の窓の確かめで、閉じカッコが全部二重になった）。
/// 押して放すまでが丸ごと待っているキーは、これでは見えない。変換中の Enter は変換の答えを最大1秒待つので、その間に打った字が
/// 閉じカッコの中に入ってしまう。キーを受けてから `LATE` を過ぎていたら、待っているとみなす（アプリの側が止まっていた分は分からない）
fn keys_waiting() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState};
    let late = too_late(KEY_AT.get(), std::time::Instant::now());
    if late {
        setsuna_core::diagnostics::log("pair: too late after the key".to_string());
    }
    late || a_key_waits(|vk| unsafe { GetAsyncKeyState(vk) } < 0, |vk| unsafe { GetKeyState(vk) } < 0)
}

/// 人が次のキーを押して放すまでより短い間
const LATE: std::time::Duration = std::time::Duration::from_millis(50);

thread_local! {
    /// 最後にキーを受けた時刻
    static KEY_AT: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn note_key_received() {
    KEY_AT.set(Some(std::time::Instant::now()));
}

fn too_late(key_at: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    key_at.is_none_or(|at| now.duration_since(at) >= LATE)
}

/// `now`：いま押されているか。`seen`：受け取ったキーまでで、押されているか
fn a_key_waits(now: impl Fn(i32) -> bool, seen: impl Fn(i32) -> bool) -> bool {
    TYPING_KEYS.into_iter().flatten().any(|vk| now(vk) && !seen(vk))
}

/// rittoku: 閉じカッコの後ろへ出た矢印をアプリへ通してから、この間の Enter・Backspace は、アプリの見せる字がまだ前のままのことがあるので、
/// 括弧の対の動き（もう一度外へ出る・両方消す）をせず、そのままアプリへ通す
const STEPPED: std::time::Duration = std::time::Duration::from_millis(150);

pub(crate) fn just_stepped(at: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    at.is_some_and(|at| now.duration_since(at) < STEPPED)
}

/// rittoku: 自分で送る矢印が、いまこの窓へ、続きの字より先に届くか（待っているキーが無い・修飾キーが押されていない・前面がこの文脈の窓）
pub(crate) fn keys_reach(root: Option<windows::Win32::Foundation::HWND>) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let no = |why: &str| {
        setsuna_core::diagnostics::log(format!("pair: step over not sent ({why})"));
        false
    };
    if keys_waiting() {
        return no("keys waiting");
    }
    if [0x10, 0x11, 0x12, 0x5B, 0x5C].iter().any(|&vk| unsafe { GetAsyncKeyState(vk) } < 0) {
        return no("modifier down");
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
    ours || no("not foreground")
}

/// rittoku: 閉じカッコのキー。前の字を読んで、エンジンへ開きカッコの種類を渡す。
/// 変換していないときに、入れる閉じカッコがすぐ後ろにもうあれば、書かずにその後ろへ出る。戻りは、出たか
pub(crate) fn closing_key(service: &SetsunaTextService_Impl, context: &ITfContext, kind: &KeyKind) -> bool {
    let KeyKind::Punctuation(key) = kind else { return false };
    let (closer, idle, client_id, composition) = {
        let inner = service.inner.borrow();
        let Some(c) = inner.engine.closing_key(key) else { return false };
        let idle = !inner.engine.is_active();
        (c, idle, inner.client_id, if idle { None } else { inner.composition.clone() })
    };
    if !idle && composition.is_none() {
        return false;
    }
    let Some(read) = crate::tsf::edit_session::brackets_at(context, client_id, composition) else { return false };
    service.inner.borrow_mut().engine.set_brackets(Some(&read.before));
    let Some((before, after)) = read.line.filter(|_| idle) else { return false };
    // 出たばかりだと、アプリの見せる字がまだ前のままのことがある。もう一度出ると違う所へ行くので、書く
    if just_stepped(service.inner.borrow().stepped_at, std::time::Instant::now()) {
        return false;
    }
    let closer = if closer == '」' { setsuna_core::brackets::closer_for(&read.before).unwrap_or(closer) } else { closer };
    if setsuna_core::brackets::step_over(Some(&before), &closer.to_string(), Some(&after)) == 0 {
        return false;
    }
    if let Some((how, root)) = chromium_host(context) {
        let vertical = crate::tsf::edit_session::caret_vertical(context, client_id);
        let shape = crate::tsf::edit_session::caret_shape_vertical(context, client_id);
        // 書く向きが分からなければ、前の行へ飛ぶことがあるので送らない（アプリの答えの「横書き」は、縦書きでも返る）
        let vertical = service.inner.borrow().engine.step_out_vertical(vertical.filter(|&v| v), shape);
        if vertical.is_none() {
            return false;
        }
        return send_step_out(service, how, root, vertical, false);
    }
    let out = crate::tsf::edit_session::apply_pair_key(context, client_id, crate::pairs::PairKey::StepOut);
    if out {
        setsuna_core::diagnostics::log("pair: closing key stepped out".to_string());
    }
    out
}

/// オリジナルIME：括弧の対。Chromium で、確定のあと閉じ括弧の数だけ ←（縦書きなら ↑）を送り、カーソルを閉じ括弧の手前へ戻す。
/// 変換中・修飾キーが押されている・前面がこの文脈の窓でない、のときは送らない（記録に理由を書く）。
/// Blink は縦書きで矢印を読み替える（editing_behavior.cc の TransposeArrowKey：縦書きの ↑ が「1字戻る」、← は次の行）。
/// 縦書きかどうかをアプリが答えないとき（unknown）は ← を送り、記録に unknown と書く
pub(crate) fn send_pair_arrows(
    service: &SetsunaTextService_Impl,
    how: &str,
    root: Option<windows::Win32::Foundation::HWND>,
    count: i32,
    vertical: Option<bool>,
) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD,
        KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC,
        VK_DOWN, VK_LEFT, VK_RIGHT, VK_UP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // rittoku: 負の数は、もうある閉じカッコの後ろへ進む
    let (forward, count) = (count < 0, count.unsigned_abs());
    let key = match (vertical, forward) {
        (Some(true), false) => "up vertical=yes",
        (Some(false), false) => "left vertical=no",
        (None, false) => "left vertical=unknown",
        (Some(true), true) => "down vertical=yes",
        (Some(false), true) => "right vertical=no",
        (None, true) => "right vertical=unknown",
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
    let vk = match (vertical, forward) {
        (true, false) => VK_UP,
        (false, false) => VK_LEFT,
        (true, true) => VK_DOWN,
        (false, true) => VK_RIGHT,
    };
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
        // 後ろへ出る矢印（→・↓）
        if !eat && matches!(vk, 0x27 | 0x28) {
            inner.stepped_at = Some(std::time::Instant::now());
        }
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

#[cfg(test)]
mod tests {
    use super::{a_key_waits, too_late};
    use std::time::{Duration, Instant};

    // 変換の答えを待っている間に、次の字を押して放すと、キーの状態には出ない。時間で見る
    #[test]
    fn a_key_tapped_while_the_ime_was_waiting_counts() {
        let at = Instant::now();
        assert!(!too_late(Some(at), at + Duration::from_millis(5)));
        assert!(too_late(Some(at), at + Duration::from_millis(50)));
        assert!(too_late(None, at), "キーを受けずに書くときは送らない");
    }

    // 値は 本物の窓で見た（IME が呼ばれる時点の GetAsyncKeyState と GetKeyState）
    #[test]
    fn the_key_being_handled_is_not_a_waiting_key() {
        const CLOSE: i32 = 0xDD;
        let held = |keys: &'static [i32]| move |vk: i32| keys.contains(&vk);
        assert!(!a_key_waits(held(&[CLOSE]), held(&[CLOSE])), "いま受けているキーを押している");
        assert!(!a_key_waits(held(&[]), held(&[CLOSE])), "いま受けているキーを、もう放した");
        assert!(!a_key_waits(held(&[0x41, CLOSE]), held(&[0x41, CLOSE])), "前のキーをまだ押している");
        assert!(a_key_waits(held(&[0x41]), held(&[CLOSE])), "次の字がもう押されている");
        assert!(a_key_waits(held(&[CLOSE, 0x0D]), held(&[CLOSE])), "Enter がもう押されている");
        assert!(!a_key_waits(held(&[0x10, 0xA0, 0xF3, CLOSE]), held(&[CLOSE])), "Shift と半角／全角は数えない");
    }

    /// 本物の窓で、IME が呼ばれた時点に測った値（J が処理中のキー、K が次のキー）：
    /// GetQueueStatus(QS_KEY) の上の側・J の今と受け取った分・K の今と受け取った分・次のキーが待っているか
    const MEASURED: [(&str, u32, [bool; 2], [bool; 2], bool); 4] = [
        ("J だけを押している", 1, [true, true], [false, false], false),
        ("J だけを押して、もう放した", 1, [false, true], [false, false], false),
        ("K を押したまま J（指の重なり）", 1, [true, true], [true, true], false),
        ("J の後ろに K が並んでいる", 1, [false, true], [true, false], true),
    ];

    // 0.12.5 の見方（キーの列に何かあるか）は、どの場面でも「待っている」になり、閉じカッコの後ろへ一度も出なかった
    #[test]
    fn the_queue_counts_the_key_being_handled_but_the_key_states_do_not() {
        let mut queue_was_wrong = 0;
        for (name, queue, j, k, want) in MEASURED {
            let at = |i: usize| move |vk: i32| match vk {
                0x4A => j[i],
                0x4B => k[i],
                _ => false,
            };
            assert_eq!(a_key_waits(at(0), at(1)), want, "{name}");
            queue_was_wrong += usize::from((queue != 0) != want);
        }
        assert_eq!(queue_was_wrong, 3, "前の見方は、次のキーが無い3つの場面を全部まちがえる");
    }
}
