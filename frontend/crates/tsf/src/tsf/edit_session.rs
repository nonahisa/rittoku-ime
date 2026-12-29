//! ITfEditSession — applies engine actions to the TSF context.
//!
//! Pattern from karukan-tsf (MIT/Apache-2.0): composition lifetime lives in a
//! shared `Rc<RefCell<Option<ITfComposition>>>` so that StartComposition /
//! EndComposition during DoEditSession propagates back to the service after
//! the synchronous call returns.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use windows::core::*;
use windows::Win32::Foundation::{E_FAIL, FALSE};
use windows::Win32::UI::TextServices::*;

use crate::tsf::text_input_processor::SetsunaTextService_Impl;
use setsuna_core::engine_bridge::Action;

#[implement(ITfEditSession)]
pub struct ActionEditSession {
    context: ITfContext,
    actions: Vec<Action>,
    composition: Rc<RefCell<Option<ITfComposition>>>,
    composition_sink: ITfCompositionSink,
    atom_input: u32,
    atom_converted: u32,
    atom_uncertain: u32,
    /// Where the caret goes in a typing preedit, as a char offset; `None`
    /// for the end.
    caret: Option<usize>,
    preedit_attrs: Rc<Cell<bool>>,
    /// Set when the session panicked (the composition is then ended where
    /// it stood): the caller drops what the engine was composing too.
    pub(crate) panicked: Rc<Cell<bool>>,
    /// オリジナルIME：括弧の対で閉じ括弧を足したときの（置きたいカーソル, 閉じ括弧の後ろ）。
    /// 変換の終わりのあとでカーソルを字の終わりへ寄せ直すアプリがあるので、呼び手が後から非同期でもう一度直す
    pub(crate) pair_caret: Rc<RefCell<Option<(ITfRange, ITfRange)>>>,
    /// オリジナルIME：括弧の対で足した閉じ括弧の数と、縦書きか（アプリが答えたとき）。Chromium は IME からの
    /// カーソルの置き直しを受けないので、呼び手が矢印のキーをこの数だけ送る（key_event_sink::send_pair_arrows）
    /// 矢印の数（正なら手前へ戻る、負なら後ろへ進む）・アプリの答えの向き・字の形の向き
    pub(crate) pair_arrows: Rc<Cell<Option<(i32, Option<bool>, Option<bool>)>>>,
    /// rittoku: 再変換：打つ字をこの範囲（選んだ字）の上に始める
    pub(crate) start_range: Option<ITfRange>,
    /// rittoku: 再変換の元の字を戻す確定：括弧の対を足さず、そのまま書く
    pub(crate) restore: bool,
}

impl ActionEditSession {
    pub fn new(
        context: ITfContext,
        actions: Vec<Action>,
        composition: Rc<RefCell<Option<ITfComposition>>>,
        composition_sink: ITfCompositionSink,
        (atom_input, atom_converted, atom_uncertain): (u32, u32, u32),
        caret: Option<usize>,
        preedit_attrs: Rc<Cell<bool>>,
    ) -> Self {
        Self {
            context,
            actions,
            composition,
            composition_sink,
            atom_input,
            atom_converted,
            atom_uncertain,
            caret,
            preedit_attrs,
            panicked: Rc::new(Cell::new(false)),
            pair_caret: Rc::new(RefCell::new(None)),
            pair_arrows: Rc::new(Cell::new(None)),
            start_range: None,
            restore: false,
        }
    }
}

impl ITfEditSession_Impl for ActionEditSession_Impl {
    fn DoEditSession(&self, ec: u32) -> Result<()> {
        crate::guard::run("DoEditSession", || self.apply(ec)).unwrap_or_else(|| {
            // end the composition as it stands, with the cookie in hand
            self.panicked.set(true);
            let _ = crate::guard::run("end composition", || self.end_composition(ec));
            Err(E_FAIL.into())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::start_note;

    // rittoku: Rittoku IME で足した試しは tests/rittoku.rs
    mod rittoku;
}

impl ActionEditSession {
    fn apply(&self, ec: u32) -> Result<()> {
        for action in &self.actions {
            match action {
                Action::UpdatePreedit { text } => {
                    self.update_preedit(ec, text)?;
                    if let Some(c) = self.caret {
                        self.place_caret(ec, text, c)?;
                    }
                }
                Action::UpdateSegments { segments, focus } => {
                    self.update_segments(ec, segments, *focus)?
                }
                Action::MarkUncertain { text, ranges } => {
                    if let Err(e) = self.mark_uncertain(ec, text, ranges) {
                        setsuna_core::diagnostics::log(format!("mark uncertain failed: {e:?}"));
                    }
                }
                Action::Commit { text } => self.commit_text(ec, text)?,
                Action::EndComposition => self.discard_composition(ec)?,
                // Candidate window show/hide happen via a separate side-channel
                // in key_event_sink after the edit session returns; no-op here.
                Action::ShowCandidates { .. }
                | Action::ShowSegmentCandidates { .. }
                | Action::HideCandidates
                | Action::ShowSuggestions { .. }
                | Action::ShowLookahead { .. }
                | Action::Status { .. } => {}
            }
        }
        Ok(())
    }

    fn ensure_composition(&self, ec: u32) -> Result<()> {
        let mut comp = self.composition.borrow_mut();
        if comp.is_some() {
            return Ok(());
        }
        unsafe {
            // rittoku: 再変換は選んだ範囲の上に始める（その範囲が打つ字に置き換わる）
            let range = match &self.start_range {
                Some(r) => r.clone(),
                None => {
                    let insert_at_sel: ITfInsertAtSelection = self.context.cast()?;
                    insert_at_sel.InsertTextAtSelection(ec, TF_IAS_QUERYONLY, &[])?
                }
            };
            let ctx_comp: ITfContextComposition = self.context.cast()?;
            let new_comp = ctx_comp.StartComposition(ec, &range, &self.composition_sink)?;
            *comp = Some(new_comp);
            // 打ち始めの位置の手がかり（本文は書かず、acp の数だけ）：アプリが返した挿入の位置・
            // アプリの選択・文書の末尾。字が文書の末尾に入る件（統合）を見分ける。
            let sel = self.selection_extent(ec);
            let end = self
                .context
                .GetEnd(ec)
                .ok()
                .and_then(|r| acp_extent(&r))
                .map(|(s, _)| s);
            setsuna_core::diagnostics::log(start_note(acp_extent(&range), sel, end));
        }
        Ok(())
    }

    fn end_composition(&self, ec: u32) -> Result<()> {
        self.preedit_attrs.set(false);
        let Ok(mut comp) = self.composition.try_borrow_mut() else {
            return Ok(());
        };
        if let Some(composition) = comp.take() {
            unsafe {
                composition.EndComposition(ec)?;
            }
        }
        Ok(())
    }

    /// End the composition after clearing any leftover preedit text. Used when
    /// the composition should vanish without committing (e.g. Escape, or when
    /// Backspace reduces the preedit to empty). `EndComposition` only
    /// finalizes — it does not erase — so the SetText must happen first.
    fn discard_composition(&self, ec: u32) -> Result<()> {
        {
            let comp = self.composition.borrow();
            if let Some(ref composition) = *comp {
                unsafe {
                    if let Ok(range) = composition.GetRange() {
                        let _ = range.SetText(ec, 0, &[]);
                    }
                }
            }
        }
        self.end_composition(ec)
    }

    fn update_preedit(&self, ec: u32, text: &str) -> Result<()> {
        if text.is_empty() {
            return self.discard_composition(ec);
        }
        self.ensure_composition(ec)?;

        let comp = self.composition.borrow();
        if let Some(ref composition) = *comp {
            unsafe {
                let range = composition.GetRange()?;
                let was: Vec<char> = String::from_utf16_lossy(&range_text(ec, &range)?)
                    .chars()
                    .collect();
                let now: Vec<char> = text.chars().collect();
                let part = if self.preedit_attrs.get() {
                    changed_span(&was, &now)
                } else {
                    Some((0, was.len(), now.len()))
                };
                match part {
                    None => {}
                    Some((0, old_end, new_end)) if old_end == was.len() && new_end == now.len() => {
                        let wide: Vec<u16> = text.encode_utf16().collect();
                        range.SetText(ec, 0, &wide)?;
                        if self.atom_input != 0 {
                            let _ = self.apply_display_attribute(ec, &range, self.atom_input);
                        }
                    }
                    Some((start, old_end, new_end)) => {
                        let span = composition.GetRange()?;
                        let mut moved = 0i32;
                        span.Collapse(ec, TF_ANCHOR_START)?;
                        span.ShiftEnd(
                            ec,
                            utf16_len(&was[..old_end]),
                            &mut moved,
                            core::ptr::null(),
                        )?;
                        span.ShiftStart(
                            ec,
                            utf16_len(&was[..start]),
                            &mut moved,
                            core::ptr::null(),
                        )?;
                        let wide: Vec<u16> = now[start..new_end]
                            .iter()
                            .collect::<String>()
                            .encode_utf16()
                            .collect();
                        span.SetText(ec, 0, &wide)?;
                        if self.atom_input != 0 {
                            let _ = self.apply_display_attribute(ec, &span, self.atom_input);
                        }
                    }
                }
                self.preedit_attrs.set(true);

                // Put the caret at the end of the composition.
                let caret_range = composition.GetRange()?;
                caret_range.Collapse(ec, TF_ANCHOR_END)?;
                self.select(ec, caret_range)?;
            }
        }
        Ok(())
    }

    /// Put the selection at `caret`. TF_SELECTION holds its range in a
    /// ManuallyDrop, released here once SetSelection took its own (left
    /// there, one range stayed behind at each preedit update).
    unsafe fn select(&self, ec: u32, caret: ITfRange) -> Result<()> {
        unsafe { select_in(&self.context, ec, caret) }
    }

    /// Put the caret `chars` chars into the preedit `text` (the user moved
    /// it off the end while typing).
    fn place_caret(&self, ec: u32, text: &str, chars: usize) -> Result<()> {
        let offset: usize = text.chars().take(chars).map(char::len_utf16).sum();
        let comp = self.composition.borrow();
        if let Some(ref composition) = *comp {
            unsafe {
                let caret = composition.GetRange()?;
                caret.Collapse(ec, TF_ANCHOR_START)?;
                let mut moved = 0i32;
                caret.ShiftEnd(ec, offset as i32, &mut moved, core::ptr::null())?;
                caret.Collapse(ec, TF_ANCHOR_END)?;
                self.select(ec, caret)?;
            }
        }
        Ok(())
    }

    /// Show segment editing: the whole preedit as input text, the focused
    /// segment as converted text.
    fn update_segments(&self, ec: u32, segments: &[String], focus: usize) -> Result<()> {
        self.preedit_attrs.set(false);
        self.update_preedit(ec, &segments.concat())?;
        self.preedit_attrs.set(false);
        if self.atom_converted == 0 {
            return Ok(());
        }
        let start: usize = segments[..focus.min(segments.len())]
            .iter()
            .map(|s| s.encode_utf16().count())
            .sum();
        let len = segments.get(focus).map_or(0, |s| s.encode_utf16().count());
        let comp = self.composition.borrow();
        if let Some(ref composition) = *comp {
            unsafe {
                let focused = composition.GetRange()?;
                let mut moved = 0i32;
                focused.ShiftStart(ec, start as i32, &mut moved, core::ptr::null())?;
                focused.Collapse(ec, TF_ANCHOR_START)?;
                focused.ShiftEnd(ec, len as i32, &mut moved, core::ptr::null())?;
                let _ = self.apply_display_attribute(ec, &focused, self.atom_converted);
            }
        }
        Ok(())
    }

    fn mark_uncertain(&self, ec: u32, text: &str, ranges: &[(usize, usize)]) -> Result<()> {
        if self.atom_uncertain == 0 {
            return Ok(());
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        let comp = self.composition.borrow();
        let Some(ref composition) = *comp else {
            return Ok(());
        };
        let utf16 = |chars: usize| -> i32 {
            text.chars().take(chars).map(char::len_utf16).sum::<usize>() as i32
        };
        unsafe {
            let whole = composition.GetRange()?;
            let mut buf = vec![0u16; wide.len() + 1];
            let mut got = 0u32;
            whole.GetText(ec, 0, &mut buf, &mut got)?;
            if buf[..got as usize] != wide[..] {
                return Ok(());
            }
            if self.preedit_attrs.get() && self.atom_input != 0 {
                let _ = self.apply_display_attribute(ec, &whole, self.atom_input);
            }
            for &(a, b) in ranges {
                let r = composition.GetRange()?;
                let mut moved = 0i32;
                r.Collapse(ec, TF_ANCHOR_START)?;
                r.ShiftEnd(ec, utf16(b), &mut moved, core::ptr::null())?;
                r.ShiftStart(ec, utf16(a), &mut moved, core::ptr::null())?;
                let _ = self.apply_display_attribute(ec, &r, self.atom_uncertain);
            }
        }
        Ok(())
    }

    unsafe fn apply_display_attribute(&self, ec: u32, range: &ITfRange, atom: u32) -> Result<()> {
        let prop: ITfProperty = unsafe { self.context.GetProperty(&GUID_PROP_ATTRIBUTE)? };
        let variant = windows_core::VARIANT::from(atom as i32);
        unsafe { prop.SetValue(ec, range, &variant)? };
        Ok(())
    }

    fn commit_text(&self, ec: u32, text: &str) -> Result<()> {
        // Unified path: make sure a composition exists (creating a zero-length
        // one at the current selection if not), replace its content with
        // `text`, move the caret to the end, then end the composition. Both
        // regular conversion commits AND Empty-phase punctuation commits go
        // through this, so the two can never diverge.
        //
        // The earlier `InsertTextAtSelection(TF_IAS_NOQUERY)` shortcut for
        // the no-composition case was crashing the host: some implementations
        // return S_OK with `ppRange = NULL`, which windows-rs wraps as an
        // ITfRange that calls Release on a null COM pointer at drop.
        let had_composition = self.composition.borrow().is_some();
        self.ensure_composition(ec)?;

        // オリジナルIME：括弧の対（crate::pairs）。閉じ括弧は確定と同じ1回の SetText で書き、
        // カーソルはその手前に置く。エンジンの文脈・学習には、確定した字（text）だけが行く
        let mut caret_after: Option<ITfRange> = None;
        // Scope the immutable borrow so `end_composition`'s `borrow_mut`
        // below doesn't panic with BorrowMutError (that propagated through
        // the FFI boundary and aborted Notepad).
        {
            let comp = self.composition.borrow();
            if let Some(ref composition) = *comp {
                unsafe {
                    let range = composition.GetRange()?;
                    let after = line_after(ec, &range);
                    let line_before = line_before(ec, &range);
                    // rittoku: 再変換の元の字を戻すときは足さない
                    let closers = if self.restore {
                        String::new()
                    } else {
                        crate::pairs::closers_for(text, after.as_deref(), line_before.as_deref())
                    };
                    // rittoku: 終わりの閉じカッコが、すぐ後ろにもうあるときは書かずに、その後ろへカーソルを動かす。
                    // Chromium ではカーソルを動かすのに矢印のキーを送るので、送れないとき・次の字がもう変換に入るとき・
                    // 書く向きが分からないとき・変換していないのに書く字が無くなるときは、今までどおり書く
                    let over = if self.restore || !text.ends_with(setsuna_core::brackets::is_closer) {
                        0
                    } else {
                        // 行の頭まで読めなければ、足りるかが分からないので書く
                        let before = brackets_before(ec, &range);
                        let line = before.as_ref().and_then(|(b, whole)| setsuna_core::brackets::line_of(b, *whole));
                        setsuna_core::brackets::step_over(line, text, after.as_deref())
                    };
                    let chromium = if over > 0 || !closers.is_empty() { crate::tsf::key_event_sink::chromium_host(&self.context) } else { None };
                    // rittoku: 縦書きかは、書き替える前の、変換中の先頭の1字の形で見る（矢印を送る Chromium だけ）。測れなくても、確定は止めない。
                    // 1字が真四角に近くて決まらないとき（ふつうの欄の全角の字）は、先頭の2字の並びで見る
                    let shape = chromium.and_then(|_| {
                        let head = |chars: i32| -> Result<ITfRange> {
                            let head = range.Clone()?;
                            head.Collapse(ec, TF_ANCHOR_START)?;
                            let mut moved = 0i32;
                            head.ShiftEnd(ec, chars, &mut moved, core::ptr::null())?;
                            Ok(head)
                        };
                        let one = head(1).ok().and_then(|one| shape_vertical(&self.context, ec, &one));
                        let stepping = over > 0 && text.encode_utf16().count() >= 2;
                        crate::placement::direction_of_head(one, stepping, || {
                            head(2).ok().and_then(|two| pair_shape_vertical(&self.context, ec, &two))
                        })
                    });
                    let over = match chromium {
                        Some((_, root))
                            if over > 0
                                && (self.actions.iter().any(|a| matches!(a, Action::UpdatePreedit { text } if !text.is_empty()))
                                || !crate::tsf::key_event_sink::keys_reach(root)
                                || (shape.is_none() && vertical_at(&self.context, ec, &range) != Some(true))
                                || (!had_composition && over >= text.chars().count())) =>
                        {
                            0
                        }
                        _ => over,
                    };
                    let text = &text[..text.char_indices().rev().nth(over.wrapping_sub(1)).map_or(text.len(), |(i, _)| i)];
                    if over > 0 {
                        setsuna_core::diagnostics::log(format!("pair: stepped over={over}"));
                    }
                    // 行の頭かどうか（字は書かない）。開き括弧を確定したのに足さなかったときも残す
                    let head = match line_before.as_deref() {
                        None => "unseen",
                        Some(b) if b.chars().all(|c| c == ' ' || c == '\u{3000}' || c == '\t') => "head",
                        Some(_) => "mid",
                    };
                    if !closers.is_empty() {
                        setsuna_core::diagnostics::log(format!(
                            "pair: closers={} next={} line={head}",
                            closers.chars().count(),
                            if after.is_some() { "seen" } else { "unseen" }
                        ));
                    } else if text.chars().any(|c| crate::pairs::closer_of(c).is_some()) {
                        setsuna_core::diagnostics::log(format!("pair: none line={head}"));
                    }
                    let wide: Vec<u16> =
                        text.encode_utf16().chain(closers.encode_utf16()).collect();
                    range.SetText(ec, 0, &wide)?;

                    let caret = range.Clone()?;
                    if over > 0 {
                        caret.Collapse(ec, TF_ANCHOR_END)?;
                        let end = caret.Clone()?;
                        // Chromium は、カーソルが確定した字より後ろにあると、そこまでの字をもう一度入れることがある。動かすのは矢印に任せる
                        if chromium.is_none() {
                            let mut moved = 0i32;
                            caret.ShiftEnd(ec, over as i32, &mut moved, core::ptr::null())?;
                            caret.Collapse(ec, TF_ANCHOR_END)?;
                        }
                        caret_after = Some(caret.Clone()?);
                        *self.pair_caret.borrow_mut() = Some((caret.Clone()?, end));
                        self.pair_arrows.set(Some((-(over as i32), vertical_at(&self.context, ec, &caret), shape)));
                    } else if closers.is_empty() {
                        caret.Collapse(ec, TF_ANCHOR_END)?;
                    } else {
                        caret.Collapse(ec, TF_ANCHOR_START)?;
                        let mut moved = 0i32;
                        caret.ShiftEnd(
                            ec,
                            text.encode_utf16().count() as i32,
                            &mut moved,
                            core::ptr::null(),
                        )?;
                        caret.Collapse(ec, TF_ANCHOR_END)?;
                        caret_after = Some(caret.Clone()?);
                        // 変換の範囲を確定した字までに縮め、閉じ括弧を外に出す。変換の終わりでカーソルを変換の範囲の終わりへ
                        // 寄せるアプリ（メモ帳など）でも、閉じ括弧の手前に残る
                        let _ = composition.ShiftEnd(ec, &caret);
                        let after = range.Clone()?;
                        after.Collapse(ec, TF_ANCHOR_END)?;
                        *self.pair_caret.borrow_mut() = Some((caret.Clone()?, after));
                        self.pair_arrows.set(Some((
                            closers.chars().count() as i32,
                            vertical_at(&self.context, ec, &caret),
                            shape,
                        )));
                    }
                    self.select(ec, caret)?;
                }
            }
        }
        self.end_composition(ec)?;
        // 変換の終わりでカーソルを字の終わりへ寄せるアプリがあるので、閉じ括弧を足したときは置き直す
        if let Some(caret) = caret_after {
            unsafe {
                let _ = self.select(ec, caret);
            }
        }
        Ok(())
    }
}

/// rittoku: `caret` へ選びを置き、渡した範囲を放す（TF_SELECTION の範囲は ManuallyDrop で、放さないと1回ごとに1つ残る）
pub(crate) unsafe fn select_in(context: &ITfContext, ec: u32, caret: ITfRange) -> Result<()> {
    let mut sel = [TF_SELECTION {
        range: core::mem::ManuallyDrop::new(Some(caret)),
        style: TF_SELECTIONSTYLE {
            ase: TF_AE_END,
            fInterimChar: FALSE,
        },
    }];
    let result = unsafe { context.SetSelection(ec, &sel) };
    unsafe { core::mem::ManuallyDrop::drop(&mut sel[0].range) };
    result
}

/// オリジナルIME：括弧の対の Backspace（両方消す）と Enter（閉じ括弧の後ろへ出る）
pub(crate) fn apply_pair_key(
    context: &ITfContext,
    client_id: u32,
    key: crate::pairs::PairKey,
) -> bool {
    #[implement(ITfEditSession)]
    struct PairEdit {
        context: ITfContext,
        key: crate::pairs::PairKey,
        done: Rc<Cell<bool>>,
    }
    impl ITfEditSession_Impl for PairEdit_Impl {
        fn DoEditSession(&self, ec: u32) -> Result<()> {
            crate::guard::catch("pair key", Err(E_FAIL.into()), || unsafe {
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
                let mut moved = 0i32;
                match self.key {
                    crate::pairs::PairKey::DeletePair => {
                        range.ShiftStart(ec, -1, &mut moved, core::ptr::null())?;
                        range.ShiftEnd(ec, 1, &mut moved, core::ptr::null())?;
                        range.SetText(ec, 0, &[])?;
                        range.Collapse(ec, TF_ANCHOR_START)?;
                    }
                    crate::pairs::PairKey::StepOut => {
                        range.ShiftEnd(ec, 1, &mut moved, core::ptr::null())?;
                        range.Collapse(ec, TF_ANCHOR_END)?;
                    }
                }
                select_in(&self.context, ec, range)?;
                self.done.set(true);
                Ok(())
            })
        }
    }
    let done = Rc::new(Cell::new(false));
    let session: ITfEditSession = PairEdit {
        context: context.clone(),
        key,
        done: done.clone(),
    }
    .into();
    let hr =
        unsafe { context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READWRITE) };
    hr.is_ok_and(|hr| hr.is_ok()) && done.get()
}

/// End `composition` where it stands, its text left in the document (the
/// service dropped what it was composing after a panic).
pub(crate) fn end_composition(
    service: &SetsunaTextService_Impl,
    context: &ITfContext,
    composition: ITfComposition,
) {
    #[implement(ITfEditSession)]
    struct End(ITfComposition);
    impl ITfEditSession_Impl for End_Impl {
        fn DoEditSession(&self, ec: u32) -> Result<()> {
            crate::guard::catch("end composition", Err(E_FAIL.into()), || unsafe {
                self.0.EndComposition(ec)
            })
        }
    }
    let client_id = match service.inner.try_borrow() {
        Ok(inner) => inner.client_id,
        Err(_) => return,
    };
    let session: ITfEditSession = End(composition).into();
    let hr =
        unsafe { context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READWRITE) };
    setsuna_core::diagnostics::log(format!("composition ended after a panic: {hr:?}"));
}

unsafe fn range_text(ec: u32, range: &ITfRange) -> Result<Vec<u16>> {
    let rest = unsafe { range.Clone()? };
    let mut out = Vec::new();
    loop {
        let mut buf = [0u16; 256];
        let mut got = 0u32;
        unsafe { rest.GetText(ec, TF_TF_MOVESTART, &mut buf, &mut got)? };
        out.extend_from_slice(&buf[..got as usize]);
        if (got as usize) < buf.len() {
            return Ok(out);
        }
    }
}

fn utf16_len(chars: &[char]) -> i32 {
    chars.iter().map(|c| c.len_utf16()).sum::<usize>() as i32
}

fn changed_span(was: &[char], now: &[char]) -> Option<(usize, usize, usize)> {
    if was == now {
        return None;
    }
    let mut start = was.iter().zip(now).take_while(|(a, b)| a == b).count();
    let room = was.len().min(now.len()) - start;
    let mut same_end = was
        .iter()
        .rev()
        .zip(now.iter().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    if start + same_end == was.len() {
        if start > 0 {
            start -= 1;
        } else if same_end > 0 {
            same_end -= 1;
        } else {
            return Some((0, was.len(), now.len()));
        }
    }
    Some((start, was.len() - same_end, now.len() - same_end))
}

// rittoku: Rittoku の試しの mod tests（上）と名前が重なるので、元の試しの mod の名前を替えた
#[cfg(test)]
mod span_tests {
    use super::changed_span;

    fn span(a: &str, b: &str) -> Option<(usize, usize, usize)> {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        changed_span(&a, &b)
    }

    #[test]
    fn only_what_changed_is_replaced_and_never_nothing_of_the_old() {
        assert_eq!(span("会社の", "会社の"), None);
        assert_eq!(span("会社の思慮", "会社の資料"), Some((3, 5, 5)));
        assert_eq!(span("会社のし", "会社のしr"), Some((3, 4, 5)));
        assert_eq!(span("会社のしr", "会社のし"), Some((4, 5, 4)));
        assert_eq!(span("かい", "会社"), Some((0, 2, 2)));
        assert_eq!(span("", "か"), Some((0, 0, 1)));
        assert_eq!(span("の", "会社の"), Some((0, 1, 3)));
    }
}

// rittoku: Rittoku IME で足した項目は rittoku.rs（構造の整理 2.1）
mod rittoku;
#[allow(unused_imports)]
pub use rittoku::*;
