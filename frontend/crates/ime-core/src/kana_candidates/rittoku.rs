// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// オリジナルIME：核の「もしかして」が出すひらがなの形か（読みの字を並べ替えた形、または読みから同じ字の重ねを1つ除いた形）。
/// これだけは、読みと違うひらがなでも落とさない
pub(crate) fn is_typo_fix(reading: &[char], c: &str) -> bool {
    let cs: Vec<char> = c.chars().collect();
    if cs.len() == reading.len() {
        let (mut a, mut b) = (reading.to_vec(), cs.clone());
        a.sort_unstable();
        b.sort_unstable();
        return a == b && cs.as_slice() != reading;
    }
    cs.len() + 1 == reading.len()
        && (1..reading.len()).any(|i| reading[i] == reading[i - 1] && {
            let mut r = reading.to_vec();
            r.remove(i);
            r == cs
        })
}

/// オリジナルIME：`c` が `reading` の「もしかして」のひらがなの直しか（`is_typo_fix` を字の並びで）
pub fn is_typo_fix_of(reading: &str, c: &str) -> bool {
    is_hiragana(reading) && is_hiragana(c) && is_typo_fix(&reading.chars().collect::<Vec<_>>(), c)
}

/// オリジナルIME：スペースで「もしかして」を確かめ直す読みか（核の `typo_variants` と同じ、ひらがなだけの3〜12字）
pub fn typo_checkable(reading: &str) -> bool {
    let n = reading.chars().count();
    (3..=12).contains(&n) && is_hiragana(reading)
}
