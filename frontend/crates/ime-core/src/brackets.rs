//! rittoku: 閉じカッコのキー（」）を、開きカッコの種類に合わせる。
//! ここは字だけを見る決まり。アプリの字を読む所は、フロントエンド（crates/tsf）

/// （開き, 閉じ）
pub const PAIRS: &[(char, char)] = &[
    ('「', '」'),
    ('『', '』'),
    ('（', '）'),
    ('【', '】'),
    ('〈', '〉'),
    ('《', '》'),
    ('〔', '〕'),
    ('［', '］'),
    ('｛', '｝'),
    ('｢', '｣'),
];

pub fn closer_of(c: char) -> Option<char> {
    PAIRS.iter().find(|p| p.0 == c).map(|p| p.1)
}
pub fn is_closer(c: char) -> bool {
    PAIRS.iter().any(|p| p.1 == c)
}

/// まだ閉じていない開きカッコを閉じる字（外側から順。終わりがいちばん内側）と、`text` の中に相手の開きが無い閉じカッコの位置（字の番号）。
/// 種類の合わない閉じは、外側に合う開きがあればそこまで閉じたとみなす（『「あ』：「 は閉じ忘れ）
fn unmatched(text: &str) -> (Vec<char>, Vec<usize>) {
    let (mut open, mut lone) = (Vec::new(), Vec::new());
    for (i, c) in text.chars().enumerate() {
        if let Some(close) = closer_of(c) {
            open.push(close);
        } else if is_closer(c) {
            match open.iter().rposition(|&o| o == c) {
                Some(at) => open.truncate(at),
                None => lone.push(i),
            }
        }
    }
    (open, lone)
}

/// カーソルの前の字 `before` の、いちばん内側の閉じていない開きカッコを閉じる字
pub fn closer_for(before: &str) -> Option<char> {
    unmatched(before).0.pop()
}

/// カーソルの前の字 `before` のうち、同じ行の分。`whole`：文書の頭まで読めた。行の頭まで読めていなければ None
pub fn line_of(before: &str, whole: bool) -> Option<&str> {
    match before.rfind(['\n', '\r', '\u{2029}']) {
        Some(i) => before[i..].char_indices().nth(1).map_or(Some(""), |(n, _)| Some(&before[i + n..])),
        None => whole.then_some(before),
    }
}

/// `text` を確定するとき、その終わりの閉じカッコのうち、すぐ後ろにもうある字で足りる数（書かずに、カーソルをその後ろへ動かす）。
/// 「今日は|」 で 」 を打っても 」」 にしない。`before`・`after` は、確定する所の前と後ろの、同じ行の字（読めないときは None：何もしない）。
/// 後ろの閉じカッコに、まだ閉じていない別の開きカッコの相手がいるとき（「「あ|」）は、書く
pub fn step_over(before: Option<&str>, text: &str, after: Option<&str>) -> usize {
    let (Some(before), Some(after)) = (before, after) else { return 0 };
    let next: Vec<char> = after.chars().take_while(|&c| is_closer(c)).collect();
    let mut left = unmatched(&format!("{before}{text}")).0;
    left.reverse();
    if next.is_empty() || left.starts_with(&next) {
        return 0;
    }
    let chars: Vec<char> = text.chars().collect();
    let lone = unmatched(text).1;
    // `text` の終わりに続く、相手が `text` の中に無い閉じカッコ
    let run = (0..chars.len()).rev().take_while(|i| lone.contains(i)).count();
    (1..=run.min(next.len())).rev().find(|&n| chars[chars.len() - n..] == next[..n]).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_innermost_open_bracket_is_closed() {
        for (before, want) in [
            ("彼は『", Some('』')),
            ("（注", Some('）')),
            ("【題", Some('】')),
            ("「今日は『題", Some('』')),
            ("「今日は『題』", Some('」')),
            ("「今日は」", None),
            ("今日は", None),
            ("", None),
            // 閉じ忘れの内側は、外側が閉じたら終わり
            ("『「あ』", None),
            ("（『「あ』", Some('）')),
            // 相手の無い閉じは数えない
            ("あ」『い", Some('』')),
        ] {
            assert_eq!(closer_for(before), want, "{before}");
        }
    }

    #[test]
    fn a_bracket_already_there_is_stepped_over() {
        for (before, text, after, want) in [
            ("「", "今日は」", "", 0),
            ("「", "今日は」", "」", 1),
            ("「今日は", "」", "」", 1),
            ("「今日は", "」", "」と言った。", 1),
            ("『", "あ』", "』", 1),
            // 種類が違えば書く
            ("「", "あ」", "』", 0),
            // 入れ子：1つずつ・2つまとめて
            ("「『", "あ』", "』」", 1),
            ("「『", "あ』」", "』」", 2),
            ("「『", "あ』」", "」", 1),
            // 後ろの 」 が、外側の「 の相手なら書く
            ("「「", "あ」", "」", 0),
            ("「", "「あ」", "」", 0),
            // 相手が確定する字の中にある
            ("と", "「あ」", "」", 0),
            // 前の行で開いた「 の終わり
            ("と言う", "」", "」", 1),
            ("「", "今日は", "」", 0),
        ] {
            assert_eq!(step_over(Some(before), text, Some(after)), want, "{before}/{text}/{after}");
        }
        assert_eq!(step_over(None, "あ」", Some("」")), 0);
        for (before, whole, want) in [
            ("前\n「い「", false, Some("「い「")),
            ("前\r\n", false, Some("")),
            ("前\u{2029}「", false, Some("「")),
            ("「い「", true, Some("「い「")),
            ("", true, Some("")),
            // 行の頭まで読めていなければ、外側の「 が見えていないかもしれない
            ("い「", false, None),
        ] {
            assert_eq!(line_of(before, whole), want, "{before:?}");
        }
        assert_eq!(step_over(Some("「"), "あ」", None), 0);
    }
}
