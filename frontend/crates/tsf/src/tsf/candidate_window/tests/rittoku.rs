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
