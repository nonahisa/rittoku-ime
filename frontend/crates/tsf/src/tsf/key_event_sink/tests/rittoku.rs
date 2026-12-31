// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

#[test]
fn a_shown_window_is_written_whichever_way_it_opens() {
    let actions = vec![
        Action::UpdatePreedit { text: "『彼は".into() },
        Action::ShowCandidates { list: vec!["『彼は".into(), "「彼は".into(), "a\"b".into()], selected: 0 },
    ];
    let lines = shown_candidates_lines(&actions, true);
    assert_eq!(lines.len(), 1);
    // the time it opened goes last, so the list still reads as before (殻の合図.ps1)
    let (shown, at) = lines[0].rsplit_once(" at_ms=").unwrap();
    assert_eq!(shown, r#"candidates: ShowCandidates { list: ["『彼は", "「彼は", "a\"b"], selected: 0 }"#);
    assert!(at.parse::<u128>().unwrap() > 1_700_000_000_000);
    assert!(shown_candidates_lines(&[Action::HideCandidates], true).is_empty());
}

#[test]
fn a_shown_window_keeps_its_words_out_unless_typed_text_is_logged() {
    let actions = vec![Action::ShowCandidates { list: vec!["秘密".into(), "ひみつ".into()], selected: 1 }];
    let lines = shown_candidates_lines(&actions, false);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with("candidates: n=2 selected=1 at_ms="), "{}", lines[0]);
    assert!(!lines[0].contains("秘密") && !lines[0].contains("ひみつ"));
}

#[test]
fn a_key_that_types_a_char_is_logged_as_char() {
    assert_eq!(super::key_for_log(0x41), "char");
    assert_eq!(super::key_for_log(0x35), "char");
    assert_eq!(super::key_for_log(0x0D), "0xd");
}

/// 」の手前の Enter で自分が送った Enter は、1回だけそのまま通す（2回外へ出て、カーソルが1行余分に進んだ）
#[test]
fn the_enter_sent_to_step_out_passes_once() {
    use super::{own_enter_passes, OwnEnter};
    use std::time::{Duration, Instant};
    let now = Instant::now();
    let sent = || Some(OwnEnter { until: now + Duration::from_millis(1000), tested: false });
    // OnTestKeyDown と OnKeyDown の両方が来るアプリ
    let mut s = sent();
    assert!(own_enter_passes(&mut s, true, now));
    assert!(own_enter_passes(&mut s, false, now), "同じ Enter の OnKeyDown");
    assert!(!own_enter_passes(&mut s, true, now), "次の Enter は、いつもどおり");
    assert!(!own_enter_passes(&mut s, false, now));
    // 通した Enter の OnKeyDown が来ないアプリ：次の Enter は別の物
    let mut s = sent();
    assert!(own_enter_passes(&mut s, true, now));
    assert!(!own_enter_passes(&mut s, true, now));
    assert!(!own_enter_passes(&mut s, false, now));
    // OnKeyDown だけが来るアプリ
    let mut s = sent();
    assert!(own_enter_passes(&mut s, false, now));
    assert!(!own_enter_passes(&mut s, false, now));
    // 届かないまま時間が過ぎたら忘れる
    let mut s = sent();
    assert!(!own_enter_passes(&mut s, true, now + Duration::from_millis(1001)));
    assert!(s.is_none());
    assert!(!own_enter_passes(&mut None, true, now));
}

#[test]
fn right_after_stepping_out_the_pair_keys_go_to_the_app() {
    use super::just_stepped;
    use std::time::{Duration, Instant};
    let now = Instant::now();
    assert!(!just_stepped(None, now));
    assert!(just_stepped(Some(now), now + Duration::from_millis(50)));
    assert!(!just_stepped(Some(now), now + Duration::from_millis(200)));
}

/// 本物の TSF の文脈（窓も文字の置き場も無い）。入力方式は起こさない指定で、スレッドを有効にする
fn bare_context() -> (ITfDocumentMgr, ITfContext, u32) {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let tm: ITfThreadMgr = CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER).unwrap();
        let mut client = 0;
        tm.cast::<ITfThreadMgrEx>().unwrap().ActivateEx(&mut client, TF_TMAE_NOACTIVATETIP).unwrap();
        let mut context = None;
        let mut cookie = 0;
        let document = tm.CreateDocumentMgr().unwrap();
        document.CreateContext(client, 0, None, &mut context, &mut cookie).unwrap();
        let context = context.unwrap();
        document.Push(&context).unwrap();
        (document, context, client)
    }
}

/// Chrome・Edge のパスワード欄は IS_PASSWORD でなく IS_PRIVATE で来て、止める印は文脈の「キー入力なし」に付く。
/// シークレットウィンドウのふつうの欄は IS_PRIVATE だけなので、日本語を打てるまま
#[test]
fn a_chromium_password_field_takes_no_ime_input() {
    let (_document, context, client) = bare_context();
    let incognito = field_in(&context, &[IS_PRIVATE]);
    assert!(incognito.private && !incognito.secret && !incognito.starts_off, "シークレットウィンドウのふつうの欄");
    assert_eq!(field_in(&context, &[IS_DEFAULT]), Field::default());
    let compartments: ITfCompartmentMgr = context.cast().unwrap();
    for guid in [GUID_COMPARTMENT_KEYBOARD_DISABLED, GUID_COMPARTMENT_EMPTYCONTEXT] {
        let mark = unsafe { compartments.GetCompartment(&guid) }.unwrap();
        crate::tsf::mode::write_open(&mark, client, true).unwrap();
        let password = field_in(&context, &[IS_PRIVATE]);
        assert!(password.secret && password.starts_off && password.private, "パスワード欄");
        // 入力欄の無い所（ページの余白）：キーは通すが、あ／A の表示は替えない
        let page = field_in(&context, &[]);
        assert!(page.secret && page.private && !page.starts_off, "入力欄の無い所");
        assert!(field_at_caret(&context, client).secret, "字の置き場を読めなくても、印だけで分かる");
        assert!(text_before_caret(&context, client).1.secret);
        assert!(pair_key_at(&context, client, true).is_none());
        crate::tsf::mode::write_open(&mark, client, false).unwrap();
        assert_eq!(field_in(&context, &[IS_DEFAULT]), Field::default(), "印が外れたら、ふつうの欄");
    }
}
