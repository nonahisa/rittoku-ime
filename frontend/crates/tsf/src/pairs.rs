//! 括弧の対（オリジナルIME）。
//!
//! - 開き括弧を確定したら、閉じ括弧を後ろに足し、間にカーソルを置く。ライブ変換では「は
//!   変換中の字に入るので、確定するのは「今日は のような形が多い。そこで、確定した字のうち
//!   閉じていない開き括弧の分だけ、閉じ括弧を内側から順に足す（「」の候補を確定したときは何も足さない）
//! - すぐ後ろにもう閉じ括弧があれば足さない（アプリが後ろの字を見せないときは、足す）
//! - 間が空のまま開き括弧を Backspace で消したら、閉じ括弧も消す（Ctrl+Z は、確定と同じ1回の書き込みなので、アプリの元に戻すで両方消える）
//! - 変換していないとき、閉じ括弧の手前の Enter は、閉じ括弧の後ろへ出てから改行（アプリへ Enter を流す。Chromium では → と Enter を送る。
//!   「その場で改行する」へ一度替えてから、この形へ戻した）
//!
//! ここは Windows の部品を使わない決まりだけ（`bench` の試しの exe からも読む）。

/// 対にする括弧（開き, 閉じ）
pub const PAIRS: &[(char, char)] = &[
    ('「', '」'),
    ('『', '』'),
    ('（', '）'),
    ('【', '】'),
    ('〈', '〉'),
    ('《', '》'),
];

pub fn closer_of(c: char) -> Option<char> {
    PAIRS.iter().find(|p| p.0 == c).map(|p| p.1)
}

pub fn is_closer(c: char) -> bool {
    PAIRS.iter().any(|p| p.1 == c)
}

/// `text` を確定するときに後ろへ足す閉じ括弧（内側から順）。`after` は、確定する所の後ろの、その行の終わりまでの字
/// （アプリが見せないときは None）。`line_before` は、確定する所の行の初めからの字（アプリが見せないときは None）。足さないときは空。
///
/// 閉じ括弧を足すのは、開き括弧が行の頭にあるときだけ。
/// 行の頭とは、行の初めから開き括弧までが空白（全角の空白・半角の空白・タブ）と開き括弧だけのこと。確定する字のうち、行の頭にない開き括弧
/// （「彼は「今日は」の「）には足さない。行の前の字が読めないときは、行の頭か分からないので足さない
///
/// rittoku（があるときに、文頭「を打ち込むと文頭で「」となる。受けるかっこがあれば、閉じないでほしい」）：
/// 行の後ろに、受ける閉じ括弧（後ろの字の中で対になっていない閉じ括弧）があれば、その閉じ括弧は足さない
pub fn closers_for(text: &str, after: Option<&str>, line_before: Option<&str>) -> String {
    let blank = |c: char| c == ' ' || c == '\u{3000}' || c == '\t';
    let Some(before) = line_before else { return String::new() };
    let mut at_head = before.chars().all(blank);
    let mut open: Vec<char> = Vec::new();
    for c in text.chars() {
        if let Some(close) = closer_of(c) {
            if at_head {
                open.push(close);
            }
        } else if is_closer(c) && open.last() == Some(&c) {
            open.pop();
        } else if !blank(c) {
            at_head = false;
        }
    }
    // 後ろの字の、対になっていない閉じ括弧（受ける閉じ括弧）
    let mut waiting: Vec<char> = Vec::new();
    let mut inner: Vec<char> = Vec::new();
    for c in after.unwrap_or_default().chars() {
        if let Some(close) = closer_of(c) {
            inner.push(close);
        } else if is_closer(c) {
            if inner.last() == Some(&c) {
                inner.pop();
            } else {
                waiting.push(c);
            }
        }
    }
    // 内側の開き括弧から順に、受ける閉じ括弧を当てる
    let mut closers = String::new();
    for close in open.iter().rev() {
        if let Some(i) = waiting.iter().position(|w| w == close) {
            waiting.remove(i);
        } else {
            closers.push(*close);
        }
    }
    closers
}

/// 変換していないときの Backspace・Enter を、括弧の対のために IME が受けるか
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairKey {
    /// 開き括弧と閉じ括弧を両方消す（Backspace）
    DeletePair,
    /// 閉じ括弧の後ろへ出て、Enter はアプリへ流す
    StepOut,
}

/// `before`・`after` はカーソルのすぐ前と後ろの字（選んだ範囲が無いとき）
/// Enter は、すぐ後ろが閉じ括弧なら、閉じ括弧の後ろへ出てから改行（StepOut）。
/// 前の「その場で改行する」を改めた
pub fn pair_key(enter: bool, before: Option<char>, after: Option<char>) -> Option<PairKey> {
    let after = after?;
    if enter {
        return is_closer(after).then_some(PairKey::StepOut);
    }
    let close = closer_of(before?)?;
    (close == after).then_some(PairKey::DeletePair)
}

/// オリジナルIME：文書の最後の行で、次の行へ進むキー（横書きの ↓・縦書きの ←）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrow {
    Down,
    Left,
}

/// 末尾の空行の数（`before` の終わりに続く改行の数。CR LF・LF・CR のどれも1つと数える。空白だけの行は空行に数えない）
pub fn trailing_blank_lines(before: &str) -> usize {
    let mut n = 0;
    let mut s = before;
    loop {
        if let Some(r) = s.strip_suffix("\r\n") {
            s = r;
        } else if let Some(r) = s.strip_suffix('\n').or_else(|| s.strip_suffix('\r')) {
            s = r;
        } else {
            break;
        }
        n += 1;
    }
    n
}

/// 最終行で下のキーを押したら改行を足す。空行が2行続いたら止める（縦書きは ←）：
/// 文書の最後の行の末尾で次の行へ進むキーを押したとき、改行を足すか。
/// - ↓ は、縦書きと分かっているとき（`vertical` が Some(true)）は次の字へ進むキーなので足さない。分からないときは横書きとみる
/// - ← は、縦書きと分かったときだけ。分からないときは、横書きの ← を奪わないよう足さない
/// - `at_end`（カーソルの後ろに字が無い）と `before`（カーソルの前の字）が、どちらもアプリから読めたときだけ。読めなければ何もしない
/// - 末尾の空行が2行になったら止める
pub fn tail_newline(arrow: Arrow, vertical: Option<bool>, before: Option<&str>, at_end: Option<bool>) -> bool {
    let next_line = match arrow {
        Arrow::Down => vertical != Some(true),
        Arrow::Left => vertical == Some(true),
    };
    if !next_line || at_end != Some(true) {
        return false;
    }
    let Some(before) = before else { return false };
    trailing_blank_lines(before) < 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closers() {
        assert_eq!(closers_for("「", None, Some("")), "」");
        assert_eq!(closers_for("「今日は", None, Some("")), "」");
        assert_eq!(closers_for("彼は「今日は", None, Some("")), "");
        assert_eq!(closers_for("「」", None, Some("")), "");
        assert_eq!(closers_for("「『", None, Some("")), "』」");
        assert_eq!(closers_for("「", Some("」"), Some("")), "");
        assert_eq!(closers_for("「", Some("。"), Some("")), "」");
        assert_eq!(closers_for("今日は", None, Some("")), "");
        // 行の頭（字下げの全角の空白）・行の途中・行の前の字が読めない
        assert_eq!(closers_for("「", None, Some("　")), "」");
        assert_eq!(closers_for("「", None, Some("彼は")), "");
        assert_eq!(closers_for("「", None, None), "");
        // 受ける閉じ括弧が行の後ろにあれば足さない
        assert_eq!(closers_for("「", Some("本文」"), Some("")), "");
        assert_eq!(closers_for("「", Some("本文」と言った。"), Some("")), "");
        assert_eq!(closers_for("「", Some("あ」「い」"), Some("")), "");
        // 後ろの括弧が対になっているだけなら足す
        assert_eq!(closers_for("「", Some("「あ」と言った"), Some("")), "」");
        assert_eq!(closers_for("「", Some("本文"), Some("")), "」");
        // 種類の違う閉じ括弧は受けない
        assert_eq!(closers_for("「", Some("本文』"), Some("")), "」");
        assert_eq!(closers_for("「『", Some("本文』"), Some("")), "」");
        assert_eq!(closers_for("「『", Some("本文』」"), Some("")), "");
        assert_eq!(closers_for("「『", Some("本文」"), Some("")), "』");
    }

    #[test]
    fn keys() {
        assert_eq!(
            pair_key(false, Some('「'), Some('」')),
            Some(PairKey::DeletePair)
        );
        assert_eq!(pair_key(false, Some('「'), Some('』')), None);
        // 閉じ括弧の手前の Enter は、閉じ括弧の後ろへ出てから改行
        assert_eq!(pair_key(true, Some('は'), Some('」')), Some(PairKey::StepOut));
        assert_eq!(pair_key(true, Some('』'), Some('」')), Some(PairKey::StepOut));
        assert_eq!(pair_key(true, Some('「'), Some('」')), Some(PairKey::StepOut));
        assert_eq!(pair_key(true, Some('は'), Some('。')), None);
        assert_eq!(pair_key(true, None, None), None);
    }
}
