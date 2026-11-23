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
