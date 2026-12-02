// rittoku: 再変換の入口。字を選んで変換キー（VK_CONVERT）を押すと、選んだ字を変換し直す。
// 変換キーを食べるのは、IME がオン・打っている字が無い・選んだ字がある・その欄が打てる欄のときだけ。
// ほかは今までどおりアプリへ渡す（OnTestKeyDown と OnKeyDown で同じ答え）
#[allow(unused_imports)]
use super::*;

/// 変換キー
pub(crate) const VK_CONVERT: u32 = 0x1C;

/// 選んでいる字と、その前の字、範囲、欄の種類
pub(crate) struct Selected {
    pub(crate) text: String,
    pub(crate) before: Option<String>,
    pub(crate) range: ITfRange,
    pub(crate) field: Field,
}

/// `range` の字を読む（None なら選んでいる所。空・読めない・パスワードの欄は None）。長さは上限の少し先まで読む
pub(crate) fn range_text(
    context: &ITfContext,
    client_id: u32,
    range: Option<ITfRange>,
) -> Option<Selected> {
    #[implement(ITfEditSession)]
    struct Sess {
        context: ITfContext,
        range: Option<ITfRange>,
        result: Rc<RefCell<Option<Selected>>>,
    }
    impl ITfEditSession_Impl for Sess_Impl {
        fn DoEditSession(&self, ec: u32) -> Result<()> {
            crate::guard::catch("selected text", Err(E_FAIL.into()), || unsafe {
                let range = match &self.range {
                    Some(r) => r.Clone()?,
                    None => match selection(&self.context, ec)? {
                        Some(r) => r,
                        None => return Ok(()),
                    },
                };
                if range.IsEmpty(ec)?.as_bool() {
                    return Ok(());
                }
                let field = field_of(&input_scopes(&self.context, ec, &range));
                if field.secret {
                    return Ok(());
                }
                let cap = setsuna_core::engine_bridge::RECONVERT_MAX_CHARS * 2 + 2;
                let mut buf = vec![0u16; cap];
                let mut n = 0u32;
                range.GetText(ec, 0, &mut buf, &mut n)?;
                let text = String::from_utf16_lossy(&buf[..(n as usize).min(cap)]);
                let before = (|| -> Result<String> {
                    let b = range.Clone()?;
                    b.Collapse(ec, TF_ANCHOR_START)?;
                    let mut moved = 0i32;
                    b.ShiftStart(ec, -CONTEXT_UNITS, &mut moved, core::ptr::null())?;
                    let mut buf = [0u16; CONTEXT_UNITS as usize];
                    let mut n = 0u32;
                    b.GetText(ec, 0, &mut buf, &mut n)?;
                    let t = String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())]);
                    Ok(t.trim_start_matches('\u{FFFD}').to_string())
                })()
                .ok();
                *self.result.borrow_mut() = Some(Selected {
                    text,
                    before,
                    range: range.Clone()?,
                    field,
                });
                Ok(())
            })
        }
    }
    let result: Rc<RefCell<Option<Selected>>> = Rc::new(RefCell::new(None));
    let session: ITfEditSession = Sess {
        context: context.clone(),
        range,
        result: result.clone(),
    }
    .into();
    let hr = unsafe { context.RequestEditSession(client_id, &session, TF_ES_SYNC | TF_ES_READ) };
    if !hr.is_ok_and(|hr| hr.is_ok()) {
        return None;
    }
    result.take()
}

impl SetsunaTextService_Impl {
    /// 変換キーで再変換するときの、選んでいる字（しないときは None：キーはアプリへ）
    pub(crate) fn reconvert_wanted(&self, context: &ITfContext, vk: u32) -> Option<Selected> {
        if vk != VK_CONVERT || shift_down() || ctrl_down() || alt_down() || win_down() {
            return None;
        }
        self.reconvertible(context, None)
    }

    /// `range`（None なら選んでいる所）を再変換できるなら、その字（IME がオン・打っている字が無い・打てる欄・上限まで）
    pub(crate) fn reconvertible(&self, context: &ITfContext, range: Option<ITfRange>) -> Option<Selected> {
        let client_id = {
            let inner = self.inner.try_borrow().ok()?;
            if !inner.enabled || inner.engine.is_active() {
                return None;
            }
            inner.client_id
        };
        let sel = range_text(context, client_id, range)?;
        if sel.field.private || sel.field.starts_off {
            return None;
        }
        // 欄はいま読んだ所で見分けた（ブリッジの「非公開の欄」の印は、前に打った欄のもののことがある）
        let inner = self.inner.try_borrow().ok()?;
        (!inner.engine.is_active()
            && setsuna_core::engine_bridge::EngineBridge::reconvertible_text(&sel.text))
        .then_some(sel)
    }

    /// 選んでいる字を再変換する（候補の窓を開く）。Windows の再変換の口（Win＋/）から
    pub(crate) fn reconvert_selected(&self, context: &ITfContext, sel: Selected) -> Result<BOOL> {
        self.start_on_selected(context, sel, "start", |engine, text| engine.start_reconversion(text, None))
    }

    /// 選んでいる字の上に、変換キーのメニュー（再変換・単語を登録・この文を学習）を出す
    pub(crate) fn reconvert_menu(&self, context: &ITfContext, sel: Selected) -> Result<BOOL> {
        self.start_on_selected(context, sel, "menu", |engine, text| engine.start_reconversion_menu(text))
    }

    /// メニューで選んだ頼み（単語を登録・この文を学習）：元の字を戻したあとに、設定のアプリを開く
    pub(crate) fn run_menu_request(&self) {
        let request = match self.inner.try_borrow_mut() {
            Ok(mut inner) => inner.engine.take_menu_request(),
            Err(_) => None,
        };
        let Some(request) = request else { return };
        let args: Vec<String> = match &request {
            setsuna_core::engine_bridge::MenuRequest::Register { word, reading } => {
                vec!["--register".into(), word.clone(), reading.clone()]
            }
            setsuna_core::engine_bridge::MenuRequest::Learn { text } => vec!["--learn".into(), text.clone()],
        };
        setsuna_core::diagnostics::log(format!("reconvert: menu {}", args[0]));
        crate::tsf::mode::open_settings_with(&args);
    }

    fn start_on_selected(
        &self,
        context: &ITfContext,
        sel: Selected,
        what: &str,
        start: impl FnOnce(&mut setsuna_core::engine_bridge::EngineBridge, &str) -> Option<setsuna_core::engine_bridge::KeyOutcome>,
    ) -> Result<BOOL> {
        let outcome = {
            let mut inner = self.inner.borrow_mut();
            inner.engine.set_private_field(false);
            inner.engine.set_app_context(sel.before.as_deref());
            let Some(outcome) = start(&mut inner.engine, &sel.text) else {
                return Ok(FALSE);
            };
            inner.reconvert_range = Some(sel.range);
            outcome
        };
        setsuna_core::diagnostics::log(format!(
            "reconvert: {what} len={}",
            sel.text.chars().count()
        ));
        let applied = apply_actions(self, context, outcome.actions);
        // 打つ字が始まらなかった（edit session が通らない：よそのロックの中から呼ばれたなど）：再変換をやめる。
        // 元の字は文書に残ったまま。残しておくと、次の Escape・Enter がカーソルの所へ字を書く
        let started = applied.is_ok()
            && self
                .inner
                .try_borrow()
                .is_ok_and(|inner| inner.composition.is_some());
        if !started {
            if let Ok(mut inner) = self.inner.try_borrow_mut() {
                let _ = inner.engine.discard();
                inner.reconvert_range = None;
                inner.last_preedit.clear();
            }
            self.hide_window();
            setsuna_core::diagnostics::log("reconvert: no composition, given up");
            return applied.map(|_| FALSE);
        }
        Ok(TRUE)
    }
}
