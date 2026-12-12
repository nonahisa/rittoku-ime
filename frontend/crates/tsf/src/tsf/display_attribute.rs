//! `ITfDisplayAttributeProvider` + `ITfDisplayAttributeInfo` implementations.
//!
//! Pattern from karukan-tsf (MIT/Apache-2.0). Two attribute infos:
//!   * Input       — dotted underline (composing romaji / hiragana)
//!   * Converted   — solid bold underline (selected conversion candidate)
//!
//! The GUIDs are registered in `registration.rs` via the
//! `GUID_TFCAT_DISPLAYATTRIBUTEPROVIDER` category. The actual atoms are
//! looked up at Activate time via `ITfCategoryMgr::RegisterGUID`.

use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::TextServices::*;

use setsuna_core::config::PreeditLine;

use crate::globals::*;
use crate::tsf::text_input_processor::SetsunaTextService_Impl;

#[allow(clippy::not_unsafe_ptr_arg_deref)]
impl ITfDisplayAttributeProvider_Impl for SetsunaTextService_Impl {
    fn EnumDisplayAttributeInfo(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        let attrs: Vec<ITfDisplayAttributeInfo> = vec![
            InputAttribute.into(),
            ConvertedAttribute.into(),
            UncertainAttribute.into(),
        ];
        Ok(DisplayAttributeEnum::new(attrs).into())
    }

    fn GetDisplayAttributeInfo(&self, guid: *const GUID) -> Result<ITfDisplayAttributeInfo> {
        unsafe {
            if guid.is_null() {
                return Err(E_INVALIDARG.into());
            }
            let g = *guid;
            if g == GUID_DISPLAY_ATTRIBUTE_INPUT {
                Ok(InputAttribute.into())
            } else if g == GUID_DISPLAY_ATTRIBUTE_CONVERTED {
                Ok(ConvertedAttribute.into())
            } else if g == GUID_DISPLAY_ATTRIBUTE_UNCERTAIN {
                Ok(UncertainAttribute.into())
            } else {
                Err(E_INVALIDARG.into())
            }
        }
    }
}

/// rittoku: 変換中の字の線の形（設定の `frontend.preedit_line`。IME-F-19）。設定を読むたびに替え、アプリが見た目を訊いたときに答える。
/// 紛らわしい所の波線（UncertainAttribute）は、別の設定（mark_uncertain）なので替えない
static LINE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
const LINES: [PreeditLine; 4] = [PreeditLine::Standard, PreeditLine::Dotted, PreeditLine::Solid, PreeditLine::None];

pub(crate) fn set_line(l: PreeditLine) {
    let i = LINES.iter().position(|x| *x == l).unwrap_or(0);
    LINE.store(i as u8, std::sync::atomic::Ordering::Relaxed);
}

fn line() -> PreeditLine {
    LINES[LINE.load(std::sync::atomic::Ordering::Relaxed) as usize % LINES.len()]
}

/// 線の種類と、太いか。`target`：選んでいる変換（false は打っている字）
fn line_of(l: PreeditLine, target: bool) -> (TF_DA_LINESTYLE, bool) {
    match l {
        PreeditLine::Standard if target => (TF_LS_SOLID, true),
        PreeditLine::Standard | PreeditLine::Dotted => (TF_LS_DOT, target),
        PreeditLine::Solid => (TF_LS_SOLID, target),
        PreeditLine::None => (TF_LS_NONE, false),
    }
}

#[implement(ITfDisplayAttributeInfo)]
struct InputAttribute;

impl ITfDisplayAttributeInfo_Impl for InputAttribute_Impl {
    fn GetGUID(&self) -> Result<GUID> {
        Ok(GUID_DISPLAY_ATTRIBUTE_INPUT)
    }
    fn GetDescription(&self) -> Result<BSTR> {
        Ok(BSTR::from("Setsuna Input"))
    }
    fn GetAttributeInfo(&self, pda: *mut TF_DISPLAYATTRIBUTE) -> Result<()> {
        unsafe {
            if pda.is_null() {
                return Err(E_POINTER.into());
            }
            *pda = TF_DISPLAYATTRIBUTE {
                crText: TF_DA_COLOR {
                    r#type: TF_CT_NONE,
                    ..Default::default()
                },
                crBk: TF_DA_COLOR {
                    r#type: TF_CT_NONE,
                    ..Default::default()
                },
                lsStyle: line_of(line(), false).0,
                fBoldLine: line_of(line(), false).1.into(),
                crLine: TF_DA_COLOR {
                    r#type: TF_CT_NONE,
                    ..Default::default()
                },
                bAttr: TF_ATTR_INPUT,
            };
        }
        Ok(())
    }
    fn SetAttributeInfo(&self, _pda: *const TF_DISPLAYATTRIBUTE) -> Result<()> {
        Ok(())
    }
    fn Reset(&self) -> Result<()> {
        Ok(())
    }
}

#[implement(ITfDisplayAttributeInfo)]
struct ConvertedAttribute;

impl ITfDisplayAttributeInfo_Impl for ConvertedAttribute_Impl {
    fn GetGUID(&self) -> Result<GUID> {
        Ok(GUID_DISPLAY_ATTRIBUTE_CONVERTED)
    }
    fn GetDescription(&self) -> Result<BSTR> {
        Ok(BSTR::from("Setsuna Converted"))
    }
    fn GetAttributeInfo(&self, pda: *mut TF_DISPLAYATTRIBUTE) -> Result<()> {
        unsafe {
            if pda.is_null() {
                return Err(E_POINTER.into());
            }
            *pda = TF_DISPLAYATTRIBUTE {
                crText: TF_DA_COLOR {
                    r#type: TF_CT_NONE,
                    ..Default::default()
                },
                crBk: TF_DA_COLOR {
                    r#type: TF_CT_NONE,
                    ..Default::default()
                },
                lsStyle: line_of(line(), true).0,
                fBoldLine: line_of(line(), true).1.into(),
                crLine: TF_DA_COLOR {
                    r#type: TF_CT_NONE,
                    ..Default::default()
                },
                bAttr: TF_ATTR_TARGET_CONVERTED,
            };
        }
        Ok(())
    }
    fn SetAttributeInfo(&self, _pda: *const TF_DISPLAYATTRIBUTE) -> Result<()> {
        Ok(())
    }
    fn Reset(&self) -> Result<()> {
        Ok(())
    }
}

#[implement(ITfDisplayAttributeInfo)]
struct UncertainAttribute;

impl ITfDisplayAttributeInfo_Impl for UncertainAttribute_Impl {
    fn GetGUID(&self) -> Result<GUID> {
        Ok(GUID_DISPLAY_ATTRIBUTE_UNCERTAIN)
    }
    fn GetDescription(&self) -> Result<BSTR> {
        Ok(BSTR::from("Setsuna Uncertain"))
    }
    fn GetAttributeInfo(&self, pda: *mut TF_DISPLAYATTRIBUTE) -> Result<()> {
        unsafe {
            if pda.is_null() {
                return Err(E_POINTER.into());
            }
            *pda = TF_DISPLAYATTRIBUTE {
                crText: TF_DA_COLOR {
                    r#type: TF_CT_NONE,
                    ..Default::default()
                },
                crBk: TF_DA_COLOR {
                    r#type: TF_CT_NONE,
                    ..Default::default()
                },
                lsStyle: TF_LS_SQUIGGLE,
                fBoldLine: TRUE,
                crLine: TF_DA_COLOR {
                    r#type: TF_CT_COLORREF,
                    Anonymous: TF_DA_COLOR_0 {
                        cr: COLORREF(0x0000_66E0),
                    },
                },
                bAttr: TF_ATTR_INPUT,
            };
        }
        Ok(())
    }
    fn SetAttributeInfo(&self, _pda: *const TF_DISPLAYATTRIBUTE) -> Result<()> {
        Ok(())
    }
    fn Reset(&self) -> Result<()> {
        Ok(())
    }
}

#[implement(IEnumTfDisplayAttributeInfo)]
struct DisplayAttributeEnum {
    attrs: Vec<ITfDisplayAttributeInfo>,
    index: std::cell::Cell<usize>,
}

impl DisplayAttributeEnum {
    fn new(attrs: Vec<ITfDisplayAttributeInfo>) -> Self {
        Self {
            attrs,
            index: std::cell::Cell::new(0),
        }
    }
}

impl IEnumTfDisplayAttributeInfo_Impl for DisplayAttributeEnum_Impl {
    fn Clone(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        let cloned = DisplayAttributeEnum {
            attrs: self.attrs.clone(),
            index: self.index.clone(),
        };
        Ok(cloned.into())
    }

    fn Next(
        &self,
        celt: u32,
        rginfo: *mut Option<ITfDisplayAttributeInfo>,
        pcfetched: *mut u32,
    ) -> Result<()> {
        if rginfo.is_null() && celt > 0 {
            return Err(E_POINTER.into());
        }
        let mut fetched = 0u32;
        let idx = self.index.get();
        for i in 0..celt as usize {
            let pos = idx + i;
            if pos >= self.attrs.len() {
                break;
            }
            unsafe {
                rginfo.add(i).write(Some(self.attrs[pos].clone()));
            }
            fetched += 1;
        }
        self.index.set(idx + fetched as usize);
        unsafe {
            if !pcfetched.is_null() {
                *pcfetched = fetched;
            }
        }
        if fetched == celt {
            Ok(())
        } else {
            Err(S_FALSE.into())
        }
    }

    fn Reset(&self) -> Result<()> {
        self.index.set(0);
        Ok(())
    }

    fn Skip(&self, ulcount: u32) -> Result<()> {
        let new_idx = self.index.get() + ulcount as usize;
        self.index.set(new_idx.min(self.attrs.len()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(info: ITfDisplayAttributeInfo) -> (TF_DA_LINESTYLE, bool, TF_DA_ATTR_INFO) {
        let mut d = TF_DISPLAYATTRIBUTE::default();
        unsafe { info.GetAttributeInfo(&mut d).unwrap() };
        (d.lsStyle, d.fBoldLine.as_bool(), d.bAttr)
    }

    /// IME-F-19：設定の線の形でアプリに答える。標準は前からの形。字の役目（打っている字・選んでいる変換）と、紛らわしい所の波線は替えない
    #[test]
    fn the_line_follows_the_setting() {
        for (l, input, converted) in [
            (PreeditLine::Standard, (TF_LS_DOT, false), (TF_LS_SOLID, true)),
            (PreeditLine::Dotted, (TF_LS_DOT, false), (TF_LS_DOT, true)),
            (PreeditLine::Solid, (TF_LS_SOLID, false), (TF_LS_SOLID, true)),
            (PreeditLine::None, (TF_LS_NONE, false), (TF_LS_NONE, false)),
        ] {
            set_line(l);
            assert_eq!(shown(InputAttribute.into()), (input.0, input.1, TF_ATTR_INPUT), "{l:?}");
            assert_eq!(shown(ConvertedAttribute.into()), (converted.0, converted.1, TF_ATTR_TARGET_CONVERTED), "{l:?}");
            assert_eq!(shown(UncertainAttribute.into()), (TF_LS_SQUIGGLE, true, TF_ATTR_INPUT), "{l:?}");
        }
        set_line(PreeditLine::Standard);
    }
}
