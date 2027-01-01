// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

#[test]
fn long_lookahead_lines_are_cut() {
    assert_eq!(cut("あいう", 5), "あいう");
    assert_eq!(cut("あいうえおかき", 5), "あいうえ…");
    assert_eq!(cut("", 5), "");
}

#[test]
fn the_typo_fix_row_says_moshikashite() {
    let c: Vec<String> = ["もろちん", "もちろん", "モロチン", "諸ちん"].iter().map(|s| s.to_string()).collect();
    assert_eq!(notes_for(&c, &[false, true]), ["ひらがな", "もしかして", "[全] カタカナ", ""]);
    assert_eq!(notes_for(&c, &[]), ["ひらがな", "ひらがな", "[全] カタカナ", ""]);
}

/// 覚えた行には「学」。固定した行は「固」が勝つ。字の形の添え書きは、そのあとに続く
#[test]
fn a_learned_row_is_marked_unless_it_is_pinned() {
    let c: Vec<String> = ["笠", "傘", "カサ"].iter().map(|s| s.to_string()).collect();
    let plain = notes_for(&c, &[]);
    let got = notes_with_marks(&c, &[], &[1], &[0, 1, 2]);
    assert_eq!((got[0].as_str(), got[1].as_str()), ("学", "固"));
    assert_eq!(got[2], format!("学 {}", plain[2]));
    assert_eq!(notes_with_marks(&c, &[], &[], &[]), plain);
}
