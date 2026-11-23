// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

/// オリジナルIME（IME-F-07）：変換中でも、執筆の道具のキーは取らない。F8・Shift+F8（メモ）と
/// Ctrl+T（MS-IME の半角英数）はアプリのもの。F6・F7・F9・F10 は取る（Q-05 (a)）
#[test]
fn the_writing_tools_keys_are_not_taken_while_composing() {
    assert_eq!(classify_default(0x77, false), None, "F8");
    assert_eq!(classify_default(0x77, true), None, "Shift+F8");
    assert_eq!(ctrl_form(0x54), None, "Ctrl+T");
    assert_eq!(classify_default(0x75, false), Some(KeyKind::ConvertTo(Form::Hiragana)), "F6");
    assert_eq!(classify_default(0x78, false), Some(KeyKind::ConvertTo(Form::FullAlnum)), "F9");
}

/// オリジナルIME（IME-F-08）：変換中に執筆の道具のキーを押したら、変換中の字を確定してからアプリへ渡す
#[test]
fn writing_tools_keys_commit_before_going_to_the_app() {
    let m = |ctrl, alt, shift| Mods { ctrl, alt, shift, win: false };
    assert!(commits_before_passing(0x54, m(true, true, false)), "Ctrl+Alt+T");
    assert!(commits_before_passing(0x50, m(true, true, false)), "Ctrl+Alt+P");
    assert!(commits_before_passing(0xBF, m(true, false, false)), "Ctrl+/");
    assert!(commits_before_passing(0x77, m(false, false, false)), "F8");
    assert!(commits_before_passing(0x77, m(false, false, true)), "Shift+F8");
    assert!(commits_before_passing(0x26, m(false, true, false)), "Alt+↑");
    assert!(commits_before_passing(0x28, m(false, true, false)), "Alt+↓");
    assert!(commits_before_passing(0x46, m(true, false, false)), "Ctrl+F");
    assert!(commits_before_passing(0x53, m(true, false, false)), "Ctrl+S");
    assert!(commits_before_passing(0x54, m(true, false, false)), "Ctrl+T");
    // ほかは今までどおり（変換中の字はそのまま、キーはアプリへ）
    assert!(!commits_before_passing(0x43, m(true, false, false)), "Ctrl+C");
    assert!(!commits_before_passing(0x5A, m(true, false, false)), "Ctrl+Z");
    assert!(!commits_before_passing(0x11, m(true, true, false)), "Ctrl と Alt だけ");
    assert!(!commits_before_passing(0x54, Mods { win: true, ..m(true, true, false) }), "Windows キーつき");
    assert!(!commits_before_passing(0x41, m(false, false, false)), "a");
}
