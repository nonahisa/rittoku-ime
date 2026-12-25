// rittoku: Windows の再変換の口（ITfFunctionProvider → ITfFnReconversion）
//! TSF とアプリが、選んだ字の再変換を頼む口。殻（tsf-shim）が TSF に提供者として登録し
//! （AdviseSingleSink）、頼みを本体のここへ取り次ぐ。再変換そのものは変換キーと同じ道
//! （`reconvertible` → `reconvert_selected`）。候補の一覧の口（GetReconversion）は持たない。

use windows::core::*;
use windows::Win32::Foundation::{BOOL, E_FAIL, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, FALSE, TRUE};
use windows::Win32::UI::TextServices::*;
use windows_core::IUnknownImpl;

use crate::tsf::text_input_processor::{SetsunaTextService, SetsunaTextService_Impl};

impl ITfFunctionProvider_Impl for SetsunaTextService_Impl {
    fn GetType(&self) -> Result<GUID> {
        Ok(crate::globals::CLSID_SETSUNA_TEXT_SERVICE)
    }

    fn GetDescription(&self) -> Result<BSTR> {
        Ok(BSTR::from("Rittoku IME"))
    }

    fn GetFunction(&self, _rguid: *const GUID, riid: *const GUID) -> Result<IUnknown> {
        crate::guard::catch("GetFunction", Err(E_FAIL.into()), || {
            if riid.is_null() {
                return Err(E_INVALIDARG.into());
            }
            if unsafe { *riid } != ITfFnReconversion::IID {
                return Err(E_NOINTERFACE.into());
            }
            let f: ITfFnReconversion = FnReconversion {
                service: self.to_object(),
            }
            .into();
            Ok(as_requested(f))
        })
    }
}

/// TSF は返した口を riid の口（ITfFnReconversion）として呼ぶので、頼まれた口の指し先をそのまま返す。
/// `cast::<IUnknown>()` は別の入口（IUnknown の口）を返し、TSF がそこを再変換の口として呼ぶと、
/// 中身の違う所へ飛んで textinputframework.dll の中で落ちた（beta.3、メモ帳で Win＋/）
fn as_requested<T: Interface>(f: T) -> IUnknown {
    unsafe { IUnknown::from_raw(f.into_raw()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[implement(ITfFnReconversion, ITfFunction)]
    struct Dummy;

    impl ITfFunction_Impl for Dummy_Impl {
        fn GetDisplayName(&self) -> Result<BSTR> {
            Ok(BSTR::from("再変換"))
        }
    }

    impl ITfFnReconversion_Impl for Dummy_Impl {
        fn QueryRange(&self, _: Option<&ITfRange>, _: *mut Option<ITfRange>, _: *mut BOOL) -> Result<()> {
            Ok(())
        }
        fn GetReconversion(&self, _: Option<&ITfRange>) -> Result<ITfCandidateList> {
            Err(E_NOTIMPL.into())
        }
        fn Reconvert(&self, _: Option<&ITfRange>) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn get_function_hands_back_the_asked_interface_itself() {
        let f: ITfFnReconversion = Dummy.into();
        let want = f.as_raw();
        // 前の返し方（cast）は別の入口になる：TSF がそこを再変換の口として呼ぶと落ちる
        let identity: IUnknown = f.cast().unwrap();
        assert_ne!(identity.as_raw(), want);
        let u = as_requested(f);
        assert_eq!(u.as_raw(), want);
        // TSF と同じく、返した指し先を再変換の口として呼べる
        let r = unsafe { ITfFnReconversion::from_raw(u.into_raw()) };
        assert_eq!(unsafe { r.GetDisplayName() }.unwrap().to_string(), "再変換");
    }
}

#[implement(ITfFnReconversion, ITfFunction)]
struct FnReconversion {
    service: ComObject<SetsunaTextService>,
}

impl FnReconversion {
    fn context_of(range: &ITfRange) -> Result<ITfContext> {
        unsafe { range.GetContext() }
    }
}

impl ITfFunction_Impl for FnReconversion_Impl {
    fn GetDisplayName(&self) -> Result<BSTR> {
        Ok(BSTR::from("再変換"))
    }
}

impl ITfFnReconversion_Impl for FnReconversion_Impl {
    /// 選んだ字をそのまま再変換の範囲にする（空の範囲は広げず、できないと答える）
    fn QueryRange(
        &self,
        prange: Option<&ITfRange>,
        ppnewrange: *mut Option<ITfRange>,
        pfconvertable: *mut BOOL,
    ) -> Result<()> {
        crate::guard::catch("QueryRange", Err(E_FAIL.into()), || {
            // 呼び手の入れ物は初期化されていないことがある。`*p = …` は前の中身を解放しにいくので、`write` で書く
            unsafe {
                if !ppnewrange.is_null() {
                    ppnewrange.write(None);
                }
                if !pfconvertable.is_null() {
                    pfconvertable.write(FALSE);
                }
            }
            let Some(range) = prange else {
                return Err(E_INVALIDARG.into());
            };
            let context = FnReconversion::context_of(range)?;
            let ok = self
                .service
                .reconvertible(&context, Some(unsafe { range.Clone()? }))
                .is_some();
            unsafe {
                if ok {
                    if !ppnewrange.is_null() {
                        ppnewrange.write(Some(range.Clone()?));
                    }
                    if !pfconvertable.is_null() {
                        pfconvertable.write(TRUE);
                    }
                }
            }
            setsuna_core::diagnostics::log(format!("reconvert: QueryRange ok={ok}"));
            Ok(())
        })
    }

    fn GetReconversion(&self, _prange: Option<&ITfRange>) -> Result<ITfCandidateList> {
        Err(E_NOTIMPL.into())
    }

    fn Reconvert(&self, prange: Option<&ITfRange>) -> Result<()> {
        crate::guard::catch("Reconvert", Err(E_FAIL.into()), || {
            let Some(range) = prange else {
                return Err(E_INVALIDARG.into());
            };
            let context = FnReconversion::context_of(range)?;
            let Some(sel) = self
                .service
                .reconvertible(&context, Some(unsafe { range.Clone()? }))
            else {
                setsuna_core::diagnostics::log("reconvert: Reconvert refused");
                return Err(E_FAIL.into());
            };
            setsuna_core::diagnostics::log("reconvert: Reconvert");
            self.service.reconvert_selected(&context, sel).map(|_| ())
        })
    }
}
