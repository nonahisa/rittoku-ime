// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// A range's place as (acp start, length), when the app gives ACP ranges.
pub(crate) fn acp_extent(range: &ITfRange) -> Option<(i32, i32)> {
    let acp: ITfRangeACP = range.cast().ok()?;
    let (mut start, mut len) = (0i32, 0i32);
    unsafe { acp.GetExtent(&mut start, &mut len).ok()? };
    Some((start, len))
}

/// The tsf.log line for a composition start: numbers only, never text.
pub(crate) fn start_note(
    range: Option<(i32, i32)>,
    sel: Option<(i32, i32)>,
    end: Option<i32>,
) -> String {
    let pair = |p: Option<(i32, i32)>| match p {
        Some((s, l)) => format!("{s}+{l}"),
        None => "?".into(),
    };
    let end_s = end.map_or("?".into(), |e| e.to_string());
    let at_end = match (range, end) {
        (Some((s, _)), Some(e)) if e > 0 => {
            if s >= e {
                " at_doc_end"
            } else {
                ""
            }
        }
        _ => "",
    };
    format!(
        "composition start acp={} sel={} doc_end={end_s}{at_end}",
        pair(range),
        pair(sel)
    )
}

/// オリジナルIME：`range` の所が縦書きか（TSATTRID_Text_VerticalWriting。Chromium は答える。答えないアプリは None）
pub(crate) unsafe fn vertical_at(context: &ITfContext, ec: u32, range: &ITfRange) -> Option<bool> {
    unsafe {
        let prop = context.GetAppProperty(&TSATTRID_Text_VerticalWriting).ok()?;
        let value = prop.GetValue(ec, range).ok()?;
        if value.is_empty() {
            return None;
        }
        bool::try_from(&value).ok()
    }
}

/// rittoku：`range` の画面の形から書く向き（`placement::direction_of_one`）。1字かカーソルの範囲を渡す。測った幅と高さを記録に書く
pub(crate) unsafe fn shape_vertical(context: &ITfContext, ec: u32, range: &ITfRange) -> Option<bool> {
    unsafe { shape_by(context, ec, range, crate::placement::direction_of_one) }
}

/// rittoku：並んだ2字の範囲の形から書く向き（`placement::direction_of_two`）
pub(crate) unsafe fn pair_shape_vertical(context: &ITfContext, ec: u32, range: &ITfRange) -> Option<bool> {
    unsafe { shape_by(context, ec, range, crate::placement::direction_of_two) }
}

unsafe fn shape_by(context: &ITfContext, ec: u32, range: &ITfRange, direction: fn(i32, i32) -> Option<bool>) -> Option<bool> {
    let mut rect = windows::Win32::Foundation::RECT::default();
    let mut clipped = windows::Win32::Foundation::BOOL::default();
    let got = unsafe { context.GetActiveView().and_then(|v| v.GetTextExt(ec, range, &mut rect, &mut clipped)) };
    if let Err(e) = got {
        setsuna_core::diagnostics::log(format!("pair: shape unseen {:?}", e.code()));
        return None;
    }
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let vertical = direction(w, h);
    setsuna_core::diagnostics::log(format!("pair: shape w={w} h={h} vertical={vertical:?}"));
    vertical
}

/// オリジナルIME：`range` の前の、同じ行の字（行の初めから `range` の頭まで。アプリが見せないときは None）。
/// 前を200字まで読み、最後の改行の後ろを返す。改行が無く200字に届かなければ、文書の頭から
pub(crate) unsafe fn line_before(ec: u32, range: &ITfRange) -> Option<String> {
    unsafe {
        let before = range.Clone().ok()?;
        before.Collapse(ec, TF_ANCHOR_START).ok()?;
        let mut moved = 0i32;
        before.ShiftStart(ec, -200, &mut moved, core::ptr::null()).ok()?;
        if moved == 0 {
            return Some(String::new());
        }
        let mut buf = vec![0u16; 256];
        let mut n = 0u32;
        before.GetText(ec, 0, &mut buf, &mut n).ok()?;
        let s = String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())]);
        let line = match s.rfind(['\n', '\r']) {
            Some(i) => s[i + 1..].to_string(),
            None if moved > -200 => s,
            // 200字読んでも改行が無い：行の頭ではない（長い行の途中）
            None => return Some("…".to_string()),
        };
        Some(line)
    }
}

/// `range` の後ろの、その行の終わりまでの字（400 字まで。アプリが見せないときは None、文の終わりは空）。
/// 括弧の対で、受ける閉じ括弧が後ろにあるかを見る
pub(crate) unsafe fn line_after(ec: u32, range: &ITfRange) -> Option<String> {
    const MAX: i32 = 400;
    unsafe {
        let after = range.Clone().ok()?;
        after.Collapse(ec, TF_ANCHOR_END).ok()?;
        let mut moved = 0i32;
        after.ShiftEnd(ec, MAX, &mut moved, core::ptr::null()).ok()?;
        if moved <= 0 {
            return Some(String::new());
        }
        let mut buf = vec![0u16; MAX as usize + 8];
        let mut n = 0u32;
        after.GetText(ec, 0, &mut buf, &mut n).ok()?;
        let s = String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())]);
        Some(match s.find(['\n', '\r', '\u{2029}']) {
            Some(i) => s[..i].to_string(),
            None => s,
        })
    }
}

/// `range` のすぐ後ろの1字（アプリが見せないとき・文の終わりは None）
pub(crate) unsafe fn char_after(ec: u32, range: &ITfRange) -> Option<char> {
    unsafe {
        let after = range.Clone().ok()?;
        after.Collapse(ec, TF_ANCHOR_END).ok()?;
        let mut moved = 0i32;
        after.ShiftEnd(ec, 2, &mut moved, core::ptr::null()).ok()?;
        if moved <= 0 {
            return None;
        }
        let mut buf = [0u16; 2];
        let mut n = 0u32;
        after.GetText(ec, 0, &mut buf, &mut n).ok()?;
        String::from_utf16_lossy(&buf[..(n as usize).min(2)])
            .chars()
            .next()
    }
}

/// rittoku: 閉じカッコのキーを押した所の字（`brackets_at`）
#[derive(Default)]
pub(crate) struct Brackets {
    /// 前の字（BRACKET_UNITS まで。行をまたぐ）
    pub(crate) before: String,
    /// 同じ行の、前と後ろの字（選んだ範囲があるとき・読めないときは None）
    pub(crate) line: Option<(String, String)>,
}
/// 開きカッコを探すために、前へ読む長さ（UTF-16）。文脈（160）より長いカギの中でも、相手を見つけるため
const BRACKET_UNITS: i32 = 1000;

/// rittoku: `range` の前の字（BRACKET_UNITS まで。行をまたぐ）と、文書の頭まで読めたか。アプリが見せなければ None
pub(crate) unsafe fn brackets_before(ec: u32, range: &ITfRange) -> Option<(String, bool)> {
    unsafe {
        let before = range.Clone().ok()?;
        before.Collapse(ec, TF_ANCHOR_START).ok()?;
        let mut moved = 0i32;
        before.ShiftStart(ec, -BRACKET_UNITS, &mut moved, core::ptr::null()).ok()?;
        let mut buf = vec![0u16; BRACKET_UNITS as usize + 8];
        let mut n = 0u32;
        before.GetText(ec, 0, &mut buf, &mut n).ok()?;
        Some((String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())]), moved > -BRACKET_UNITS))
    }
}

/// rittoku: 閉じカッコのキーを押した所（変換中ならその始まり、でなければカーソル）の前と後ろの字。アプリが見せなければ None
pub(crate) fn brackets_at(context: &ITfContext, client_id: u32, composition: Option<ITfComposition>) -> Option<Brackets> {
    #[implement(ITfEditSession)]
    struct Read {
        context: ITfContext,
        composition: Option<ITfComposition>,
        result: Rc<RefCell<Option<Brackets>>>,
    }
    impl ITfEditSession_Impl for Read_Impl {
        fn DoEditSession(&self, ec: u32) -> Result<()> {
            crate::guard::catch("brackets", Err(E_FAIL.into()), || unsafe {
                let range = match &self.composition {
                    Some(c) => c.GetRange()?,
                    None => {
                        let mut sel = [TF_SELECTION::default()];
                        let mut fetched = 0u32;
                        self.context.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)?;
                        let Some(range) = core::mem::ManuallyDrop::take(&mut sel[0].range) else {
                            return Ok(());
                        };
                        range
                    }
                };
                let Some((before, whole)) = brackets_before(ec, &range) else { return Ok(()) };
                let line = if range.IsEmpty(ec)?.as_bool() {
                    setsuna_core::brackets::line_of(&before, whole).map(String::from).zip(line_after(ec, &range))
                } else {
                    None
                };
                *self.result.borrow_mut() = Some(Brackets { before, line });
                Ok(())
            })
        }
    }
    let result = Rc::new(RefCell::new(None));
    let session: ITfEditSession = Read { context: context.clone(), composition, result: result.clone() }.into();
    let hr = unsafe { context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READ) };
    if !hr.is_ok_and(|hr| hr.is_ok()) {
        return None;
    }
    result.take()
}

/// オリジナルIME：変換していないときの、カーソルのすぐ前と後ろの字（選んだ範囲があるとき・読めないときは None）
pub(crate) fn chars_around_caret(
    context: &ITfContext,
    client_id: u32,
) -> Option<(Option<char>, Option<char>)> {
    #[implement(ITfEditSession)]
    struct Around {
        context: ITfContext,
        result: Rc<Cell<Option<(Option<char>, Option<char>)>>>,
    }
    impl ITfEditSession_Impl for Around_Impl {
        fn DoEditSession(&self, ec: u32) -> Result<()> {
            crate::guard::catch("chars around caret", Err(E_FAIL.into()), || unsafe {
                let mut sel = [TF_SELECTION::default()];
                let mut fetched = 0u32;
                self.context
                    .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)?;
                if fetched == 0 {
                    return Ok(());
                }
                let Some(range) = core::mem::ManuallyDrop::take(&mut sel[0].range) else {
                    return Ok(());
                };
                if !range.IsEmpty(ec)?.as_bool() {
                    return Ok(());
                }
                let after = char_after(ec, &range);
                let before = {
                    let b = range.Clone()?;
                    let mut moved = 0i32;
                    b.ShiftStart(ec, -2, &mut moved, core::ptr::null())?;
                    let mut buf = [0u16; 2];
                    let mut n = 0u32;
                    b.GetText(ec, 0, &mut buf, &mut n)?;
                    String::from_utf16_lossy(&buf[..(n as usize).min(2)])
                        .chars()
                        .next_back()
                };
                self.result.set(Some((before, after)));
                Ok(())
            })
        }
    }
    let result = Rc::new(Cell::new(None));
    let session: ITfEditSession = Around {
        context: context.clone(),
        result: result.clone(),
    }
    .into();
    let hr = unsafe { context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READ) };
    if !hr.is_ok_and(|hr| hr.is_ok()) {
        return None;
    }
    result.get()
}

/// rittoku：カーソルの形から書く向き（読めない・分からないときは None）。閉じ括弧の手前の Enter で、Chromium へ → か ↓ を送るのに使う
pub(crate) fn caret_shape_vertical(context: &ITfContext, client_id: u32) -> Option<bool> {
    #[implement(ITfEditSession)]
    struct Shape {
        context: ITfContext,
        result: Rc<Cell<Option<bool>>>,
    }
    impl ITfEditSession_Impl for Shape_Impl {
        fn DoEditSession(&self, ec: u32) -> Result<()> {
            crate::guard::catch("caret shape", Err(E_FAIL.into()), || unsafe {
                let mut sel = [TF_SELECTION::default()];
                let mut fetched = 0u32;
                self.context.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)?;
                if fetched == 0 {
                    return Ok(());
                }
                let Some(range) = core::mem::ManuallyDrop::take(&mut sel[0].range) else {
                    return Ok(());
                };
                self.result.set(shape_vertical(&self.context, ec, &range));
                Ok(())
            })
        }
    }
    let result = Rc::new(Cell::new(None));
    let session: ITfEditSession = Shape { context: context.clone(), result: result.clone() }.into();
    let hr = unsafe { context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READ) };
    if !hr.is_ok_and(|hr| hr.is_ok()) {
        return None;
    }
    result.get()
}

/// Rittoku IME：カーソルの所が縦書きか（アプリの答え。読めないときは None）
pub(crate) fn caret_vertical(context: &ITfContext, client_id: u32) -> Option<bool> {
    #[implement(ITfEditSession)]
    struct Vertical {
        context: ITfContext,
        result: Rc<Cell<Option<bool>>>,
    }
    impl ITfEditSession_Impl for Vertical_Impl {
        fn DoEditSession(&self, ec: u32) -> Result<()> {
            crate::guard::catch("caret vertical", Err(E_FAIL.into()), || unsafe {
                let mut sel = [TF_SELECTION::default()];
                let mut fetched = 0u32;
                self.context
                    .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)?;
                if fetched == 0 {
                    return Ok(());
                }
                let Some(range) = core::mem::ManuallyDrop::take(&mut sel[0].range) else {
                    return Ok(());
                };
                self.result.set(vertical_at(&self.context, ec, &range));
                Ok(())
            })
        }
    }
    let result = Rc::new(Cell::new(None));
    let session: ITfEditSession = Vertical {
        context: context.clone(),
        result: result.clone(),
    }
    .into();
    let hr = unsafe { context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READ) };
    if !hr.is_ok_and(|hr| hr.is_ok()) {
        return None;
    }
    result.get()
}

/// オリジナルIME：括弧の対。確定のあと、カーソルがまだ閉じ括弧の後ろにあれば、閉じ括弧の手前へ戻す（非同期。アプリが変換の終わりを片づけたあとに動く）
#[implement(ITfEditSession)]
pub(crate) struct PairCaret {
    pub(crate) context: ITfContext,
    pub(crate) caret: ITfRange,
    pub(crate) after: ITfRange,
}

impl ITfEditSession_Impl for PairCaret_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        crate::guard::catch("pair caret", Err(E_FAIL.into()), || unsafe {
            let mut sel = [TF_SELECTION::default()];
            let mut fetched = 0u32;
            self.context.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)?;
            if fetched == 0 {
                return Ok(());
            }
            let Some(cur) = core::mem::ManuallyDrop::take(&mut sel[0].range) else {
                return Ok(());
            };
            let empty = cur.IsEmpty(ec)?.as_bool();
            let at_caret = empty && cur.CompareStart(ec, &self.caret, TF_ANCHOR_START)? == 0;
            let at_after = empty && cur.CompareStart(ec, &self.after, TF_ANCHOR_START)? == 0;
            setsuna_core::diagnostics::log(format!(
                "pair: caret {}",
                if at_caret { "at caret" } else if at_after { "after closer" } else { "elsewhere" }
            ));
            // 閉じ括弧の後ろか、手前と見えるとき（Chromium は手前と答えるが、画面のカーソルは後ろにある）に置き直す。
            // 同じ所へ置いても知らせが行かないアプリがあるので、一度閉じ括弧の後ろへ置いてから手前へ置く
            if at_caret || at_after {
                for r in [&self.after, &self.caret] {
                    super::select_in(&self.context, ec, r.clone())?;
                }
            }
            Ok(())
        })
    }
}

/// オリジナルIME：文書の最後の行で次の行へ進むキー（↓・縦書きの ←）を押したとき、改行を足すか（`pairs::tail_newline`）。
/// カーソルの前の字（16字まで）・後ろに字が無いか・縦書きかを、読むだけの編集で読む。選んだ範囲があるときは足さない。
/// 記録には、足したか・足さない訳だけを書く（字は書かない）
pub(crate) fn tail_newline_check(context: &ITfContext, client_id: u32, arrow: crate::pairs::Arrow) -> bool {
    #[implement(ITfEditSession)]
    struct TailCheck {
        context: ITfContext,
        arrow: crate::pairs::Arrow,
        result: Rc<Cell<bool>>,
    }
    impl ITfEditSession_Impl for TailCheck_Impl {
        fn DoEditSession(&self, ec: u32) -> Result<()> {
            crate::guard::catch("tail newline check", Err(E_FAIL.into()), || unsafe {
                let mut sel = [TF_SELECTION::default()];
                let mut fetched = 0u32;
                self.context.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)?;
                if fetched == 0 {
                    return Ok(());
                }
                let Some(range) = core::mem::ManuallyDrop::take(&mut sel[0].range) else {
                    return Ok(());
                };
                if !range.IsEmpty(ec)?.as_bool() {
                    return Ok(());
                }
                // パスワードなどの欄では、字を足さない・前の字も読まない
                let field = crate::tsf::key_event_sink::field_at(&self.context, ec, &range);
                if field.private || field.secret || field.starts_off {
                    setsuna_core::diagnostics::log("tail: not in this field");
                    return Ok(());
                }
                // 前の字（16字まで）
                let before = (|| -> Option<String> {
                    let b = range.Clone().ok()?;
                    let mut moved = 0i32;
                    b.ShiftStart(ec, -16, &mut moved, core::ptr::null()).ok()?;
                    if moved == 0 {
                        return Some(String::new());
                    }
                    let mut buf = [0u16; 32];
                    let mut n = 0u32;
                    b.GetText(ec, 0, &mut buf, &mut n).ok()?;
                    Some(String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())]))
                })();
                // 後ろに字が無いか：1字先へ進めない、かつ、文書の末尾（GetEnd）とカーソルが同じ。どちらかが読めなければ分からない
                let at_end = (|| -> Option<bool> {
                    let a = range.Clone().ok()?;
                    let mut moved = 0i32;
                    a.ShiftEnd(ec, 1, &mut moved, core::ptr::null()).ok()?;
                    if moved != 0 {
                        return Some(false);
                    }
                    let end = self.context.GetEnd(ec).ok()?;
                    Some(range.CompareStart(ec, &end, TF_ANCHOR_START).ok()? == 0)
                })();
                let vertical = vertical_at(&self.context, ec, &range);
                let add = crate::pairs::tail_newline(self.arrow, vertical, before.as_deref(), at_end);
                let why = if add {
                    "add".to_string()
                } else if before.is_none() || at_end.is_none() {
                    "unseen".to_string()
                } else if at_end == Some(false) {
                    "not at end".to_string()
                } else {
                    format!("skip blank={}", before.as_deref().map(crate::pairs::trailing_blank_lines).unwrap_or(0))
                };
                setsuna_core::diagnostics::log(format!(
                    "tail: {:?} vertical={} {why}",
                    self.arrow,
                    match vertical {
                        Some(true) => "yes",
                        Some(false) => "no",
                        None => "unknown",
                    }
                ));
                self.result.set(add);
                Ok(())
            })
        }
    }
    let result = Rc::new(Cell::new(false));
    let session: ITfEditSession = TailCheck { context: context.clone(), arrow, result: result.clone() }.into();
    let hr = unsafe { context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READ) };
    hr.is_ok() && result.get()
}

/// オリジナルIME：カーソルの所に改行を書き、カーソルを改行の後ろへ置く
pub(crate) fn apply_tail_newline(context: &ITfContext, client_id: u32, text: &'static str) -> bool {
    #[implement(ITfEditSession)]
    struct TailEdit {
        context: ITfContext,
        text: &'static str,
        done: Rc<Cell<bool>>,
    }
    impl ITfEditSession_Impl for TailEdit_Impl {
        fn DoEditSession(&self, ec: u32) -> Result<()> {
            crate::guard::catch("tail newline", Err(E_FAIL.into()), || unsafe {
                let mut sel = [TF_SELECTION::default()];
                let mut fetched = 0u32;
                self.context.GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)?;
                if fetched == 0 {
                    return Ok(());
                }
                let Some(range) = core::mem::ManuallyDrop::take(&mut sel[0].range) else {
                    return Ok(());
                };
                let wide: Vec<u16> = self.text.encode_utf16().collect();
                range.SetText(ec, 0, &wide)?;
                // 1行の欄は、改行を受けても字を入れないことがある。入らなかったら足さなかったことにして、↓をアプリへ渡す
                if range.IsEmpty(ec).is_ok_and(|e| e.as_bool()) {
                    setsuna_core::diagnostics::log("tail: not taken");
                    return Ok(());
                }
                range.Collapse(ec, TF_ANCHOR_END)?;
                super::select_in(&self.context, ec, range)?;
                self.done.set(true);
                Ok(())
            })
        }
    }
    let done = Rc::new(Cell::new(false));
    let session: ITfEditSession = TailEdit { context: context.clone(), text, done: done.clone() }.into();
    let hr = unsafe { context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READWRITE) };
    hr.is_ok() && done.get()
}

impl ActionEditSession {
    /// The app's default selection as (acp start, length).
    pub(crate) fn selection_extent(&self, ec: u32) -> Option<(i32, i32)> {
        let mut sel = [TF_SELECTION::default()];
        let mut fetched = 0u32;
        unsafe {
            self.context
                .GetSelection(ec, TF_DEFAULT_SELECTION, &mut sel, &mut fetched)
                .ok()?;
        }
        if fetched == 0 {
            return None;
        }
        // take ownership so the range is released when it drops
        let range = unsafe { core::mem::ManuallyDrop::take(&mut sel[0].range) }?;
        acp_extent(&range)
    }
}
