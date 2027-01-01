//! ITfCompositionSink — handles OnCompositionTerminated.
//!
//! Uses `try_borrow_mut` (karukan pattern) so that reentrant termination
//! triggered from inside an edit session is a safe no-op. This is the exact
//! failure mode that crashed the C++ TSF build on Enter (double Release of
//! the `composition_` member).

use windows::core::*;
use windows::Win32::UI::TextServices::*;

use crate::tsf::text_input_processor::SetsunaTextService_Impl;

impl ITfCompositionSink_Impl for SetsunaTextService_Impl {
    /// The app ended the composition (a click elsewhere, its own commit):
    /// what was shown stays in its text. The engine drops what it was
    /// composing, and the candidate window goes with it.
    fn OnCompositionTerminated(
        &self,
        ecwrite: u32,
        pcomposition: Option<&ITfComposition>,
    ) -> Result<()> {
        self.guarded("OnCompositionTerminated", None, Ok(()), || {
            // rittoku: 再変換の途中でアプリが終わらせたら（本文のほかの所を押したなど）、元の字（ルビと傍点の印ごと）を戻す。
            // 下で、見えていた字とその範囲の字が同じときだけ書く（アプリが先に本文を替えていたら触らない）
            let mut back = None;
            {
                let mut inner = match self.inner.try_borrow_mut() {
                    Ok(inner) => inner,
                    Err(_) => {
                        tracing::debug!("OnCompositionTerminated: reentrant borrow, skipping");
                        return Ok(());
                    }
                };
                // its actions (end the composition, hide the window) are
                // done here: the composition is gone already
                let shown = inner.last_preedit.split(['\0', '\u{1}']).next().unwrap_or_default().to_string();
                back = inner.engine.reconversion_original().filter(|o| *o != shown).map(|o| (o, shown));
                let _ = inner.engine.discard();
                inner.composition = None;
                inner.last_preedit.clear();
            }
            if let (Some((original, shown)), Some(c)) = (back, pcomposition) {
                let done = unsafe { put_back(c, ecwrite, &original, &shown) };
                setsuna_core::diagnostics::log(format!("reconvert: terminated by the app, original back={}", done.unwrap_or(false)));
            }
            self.hide_window();
            Ok(())
        })
    }
}

/// rittoku: 終わる変換の範囲が、見えていた字 `shown` のままなら `original` に書き替える。戻りは書いたか
unsafe fn put_back(composition: &ITfComposition, ec: u32, original: &str, shown: &str) -> Result<bool> {
    let range = unsafe { composition.GetRange()? };
    let want: Vec<u16> = shown.encode_utf16().collect();
    let mut buf = vec![0u16; want.len() + 1];
    let mut n = 0u32;
    unsafe { range.GetText(ec, 0, &mut buf, &mut n)? };
    if want.is_empty() || buf[..(n as usize).min(buf.len())] != want[..] {
        return Ok(false);
    }
    let text: Vec<u16> = original.encode_utf16().collect();
    unsafe { range.SetText(ec, 0, &text)? };
    Ok(true)
}
