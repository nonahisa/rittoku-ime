// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// オリジナルIME：小さいかなの綴り（xe・la・xtu など）
/// だけの英字の区切りは、かなにする。英語の語としてはまず打たれず、打つたびに英字のまま残ると
/// 打ち直しに見える。x で始まる小さいかなの綴りで始まる英字の区切り（xeni・xtuta）も、かなにする
/// （x で始まる英語の語はまれ。l で始まる語は多い：like・love）
pub const SMALL_KANA_ROMAJI: &[&str] = &[
    "xa", "xi", "xu", "xe", "xo", "la", "li", "lu", "le", "lo", "xya", "xyu", "xyo", "lya", "lyu",
    "lyo", "xtu", "ltu", "xtsu", "ltsu", "xwa", "lwa", "xka", "xke", "lka", "lke",
];

pub(crate) fn small_kana(chars: &[char], spans: &mut [Span]) {
    for s in spans.iter_mut() {
        if s.lang != Lang::En {
            continue;
        }
        let word: String = chars[s.start..s.end].iter().collect();
        let x_start = SMALL_KANA_ROMAJI
            .iter()
            .any(|k| k.starts_with('x') && word.starts_with(k));
        if SMALL_KANA_ROMAJI.contains(&word.as_str()) || x_start {
            s.lang = Lang::Ja;
        }
    }
}

impl MixedModel {
    /// 六徳 IME（作者の `IMENo`）：大文字の略語（2字以上）を Shift で打ったまま、助詞の頭の字まで大文字にした形
    /// （IMENo・PCWo・AIGa）は、その字を小文字にして読む。続きが助詞そのもの（No）か、助詞で始まり英語の語でないもの（Notsukai）のとき。
    /// 字の数は変わらない（位置は `typed` のまま）
    pub(crate) fn shift_slip(&self, typed: &str) -> String {
        let mut chars: Vec<char> = typed.chars().collect();
        let mut k = 0;
        while k < chars.len() {
            if !chars[k].is_ascii_uppercase() {
                k += 1;
                continue;
            }
            let run_start = k;
            while k < chars.len() && chars[k].is_ascii_uppercase() {
                k += 1;
            }
            // run_start..k は大文字。最後の1字のあとに小文字が続き、その前に2字以上の大文字
            let last = k - 1;
            if last - run_start < 2 || k >= chars.len() || !chars[k].is_ascii_lowercase() {
                continue;
            }
            let mut end = k;
            while end < chars.len() && chars[end].is_ascii_lowercase() {
                end += 1;
            }
            let token: String = chars[last..end].iter().map(|c| c.to_ascii_lowercase()).collect();
            let slip = PARTICLES.contains(&token.as_str())
                || PARTICLES.iter().any(|p| token.starts_with(p)) && !self.knows(&token);
            if slip {
                chars[last] = chars[last].to_ascii_lowercase();
            }
            k = end;
        }
        chars.into_iter().collect()
    }
}
