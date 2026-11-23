// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

/// オリジナルIME：核の「もしかして」が出す、
/// 読みの字を並べ替えた形・同じ字の重ねを1つ除いた形のひらがなは、2番目に残す。読みと関わりの無いひらがなは前のとおり落とす
#[test]
fn typo_fixes_in_hiragana_stay() {
    let out = arrange("もろちん", None, v(&["もろちん", "もちろん", "諸ちん"]));
    assert_eq!(out[1], "もちろん");
    let out = arrange("ここころ", None, v(&["ここころ", "こころ", "心"]));
    assert!(out.contains(&"こころ".to_string()));
    let out = arrange("もろちん", None, v(&["もろちん", "もろち", "諸ちん"]));
    assert!(!out.contains(&"もろち".to_string()));
}
