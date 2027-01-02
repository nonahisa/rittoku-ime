//! rittoku: くっつく濁点（結合の濁点 U+3099）の付いたかなを候補に足す（D0311「Aだが、他の濁点もお願い。」）。
//!
//! 「え゛」（U+309B）は2字ぶんで、縦書きでは濁点が次のマスへ離れる。「え゙」（え＋U+3099）は、持っている書体なら1マスに重なる。
//! 入口は2つ：読み「えだくてん」と、字が「え゛」の候補（「え゛」を選んで変換したとき・かな入力で「え゛」と打ったとき）。
//! 勝手に置き換えないよう、2番目に足すだけにする。1番目にすると「に濁点」「の濁点」のような、ふつうの言葉を奪う。
//! 濁点の字がもともとあるかな（か→が・う→ゔ・カタカナのワ→ヷ）には付けない。

use unicode_normalization::UnicodeNormalization;

const MARK: char = '\u{3099}';
const NAME: &str = "だくてん";
/// 字が離れる濁点（全角・半角）
const LOOSE: [char; 2] = ['\u{309B}', '\u{FF9E}'];
/// 候補の上からいくつを写して足すか
const COPIED: usize = 3;

/// 濁点の字が無いかな（濁点や半濁点の付いた字・踊り字・長音には付けない）
fn takes_mark(c: char) -> bool {
    let plain = matches!(c, 'ぁ'..='ゖ' | 'ァ'..='ヺ') && c.nfd().count() == 1;
    plain && [c, MARK].into_iter().nfc().count() == 2
}

/// 「え゛」を「え゙」にした字。替える所が無ければ None
fn joined(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let (mut last, mut changed) = (None, false);
    for c in text.chars() {
        if LOOSE.contains(&c) && last.is_some_and(takes_mark) {
            out.push(MARK);
            changed = true;
        } else {
            out.push(c);
        }
        last = Some(c);
    }
    changed.then_some(out)
}

/// 読み「えだくてん」の字。続けて打つ「えだくてんっ」「あだくてんあだくてん」も。ほかの字が混ざる読み（かなにだくてんをつける）は、
/// 濁点という言葉を書いているので None
fn spelled(reading: &str) -> Option<String> {
    let mut out = String::new();
    let (mut rest, mut any) = (reading, false);
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match rest.strip_prefix(NAME).filter(|_| takes_mark(c)) {
            Some(after) => {
                out.extend([c, MARK]);
                rest = after;
                any = true;
            }
            None if matches!(c, 'っ' | 'ー' | '、' | '。' | '！' | '？' | '!' | '?' | '…' | '「' | '」') => out.push(c),
            None => return None,
        }
    }
    any.then_some(out)
}

/// カタカナの形。濁点の字がある形になるかな（ワ→ヷ）が混ざれば None
fn katakana(text: &str) -> Option<String> {
    let kata: String = text.chars().map(|c| if matches!(c, 'ぁ'..='ゖ') { char::from_u32(c as u32 + 0x60).unwrap_or(c) } else { c }).collect();
    (kata.nfc().count() == kata.chars().count()).then_some(kata)
}

/// `text` が、読み「えだくてん」から足した形か（文節の候補で、読みと字が合わないと見て落とさないため）
pub fn spells(reading: &str, text: &str) -> bool {
    text.contains(MARK) && spelled(reading).is_some_and(|h| h == text || katakana(&h).as_deref() == Some(text))
}

/// `list` の2番目に、くっつく濁点の形を足す。`original`：選んで変換している元の字。変換モデルは「゛」を読めず、「彼のえ゛」を
/// 文ごと崩すことがあるので、元の字とその濁点の形は、候補に無くても足す
pub fn insert(reading: &str, original: Option<&str>, mut list: Vec<String>) -> Vec<String> {
    // モデルの崩れた形（「彼の繪 」＋濁点）。「゛」は送るときの正規化で、空白と濁点に分かれる
    if reading.contains(LOOSE) && list.iter().any(|c| !c.contains(" \u{3099}")) {
        list.retain(|c| !c.contains(" \u{3099}"));
    }
    let spelled = spelled(reading);
    let kata = spelled.as_deref().and_then(katakana);
    let mut add: Vec<String> = Vec::new();
    let chosen = original.and_then(|o| Some([joined(o)?, o.to_string()])).into_iter().flatten();
    for c in spelled.into_iter().chain(kata).chain(chosen).chain(list.iter().take(COPIED).filter_map(|c| joined(c))) {
        if !list.contains(&c) && !add.contains(&c) {
            add.push(c);
        }
    }
    let at = list.len().min(1);
    list.splice(at..at, add);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(reading: &str, list: &[&str]) -> Vec<String> {
        insert(reading, None, list.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn every_kana_without_a_voiced_letter_takes_the_mark() {
        let takes: String = ('ぁ'..='ゖ').chain('ァ'..='ヺ').filter(|&c| takes_mark(c)).collect();
        assert_eq!(
            takes,
            "ぁあぃいぅぇえぉおっなにぬねのまみむめもゃやゅゆょよらりるれろゎわゐゑをんゕゖ\
             ァアィイゥェエォオッナニヌネノマミムメモャヤュユョヨラリルレロヮンヵヶ"
        );
    }

    #[test]
    fn the_reading_offers_it_second() {
        assert_eq!(with("えだくてん", &["エダクテン", "え濁点"]), ["エダクテン", "え\u{3099}", "エ\u{3099}", "え濁点"]);
        assert_eq!(with("えだくてんっ", &["枝くてんっ"]), ["枝くてんっ", "え\u{3099}っ", "エ\u{3099}ッ"]);
        assert_eq!(with("あだくてんあだくてん", &["x"])[1], "あ\u{3099}あ\u{3099}");
        assert_eq!(with("んだくてん", &["x"]), ["x", "ん\u{3099}", "ン\u{3099}"]);
        assert_eq!(with("っだくてん", &["x"])[1], "っ\u{3099}");
        assert!(spells("えだくてん", "え\u{3099}") && spells("えだくてん", "エ\u{3099}"));
        assert!(!spells("えだくてん", "え濁点") && !spells("あ", "え\u{3099}"));
        // ワの濁点の字（ヷ）はもともとある
        assert_eq!(with("わだくてん", &["x"]), ["x", "わ\u{3099}"]);
        for other in ["かだくてん", "うだくてん", "だくてん", "かなにだくてんをつける", "えだく", "がだくてん", "えだくてんかだくてん", ""] {
            assert_eq!(with(other, &["x"]), ["x"], "{other}");
        }
    }

    #[test]
    fn a_loose_mark_gets_a_joined_copy_and_stays() {
        assert_eq!(with("え゛", &["え゛", "エ゛"]), ["え゛", "え\u{3099}", "エ\u{3099}", "エ゛"]);
        assert_eq!(with("かれのえ゛", &["彼のえ゛"]), ["彼のえ゛", "彼のえ\u{3099}"]);
        assert_eq!(with("エﾞ", &["エﾞ"]), ["エﾞ", "エ\u{3099}"]);
        for same in ["か゛", "え", "゛", "何゛", "え\u{3099}"] {
            assert_eq!(with(same, &[same]), [same], "{same}");
        }
        assert_eq!(with("え゛", &["え゛", "え\u{3099}"]), ["え゛", "え\u{3099}"], "重ねない");
        // 選んで変換：モデルが崩しても、元の字と濁点の形は出る
        let broken = vec!["かれのえ゛".to_string(), "彼の繪 \u{3099}".to_string()];
        assert_eq!(insert("かれのえ゛", Some("彼のえ゛"), broken), ["かれのえ゛", "彼のえ\u{3099}", "彼のえ゛", "かれのえ\u{3099}"]);
        assert_eq!(insert("かさ", Some("傘"), vec!["笠".into()]), ["笠"]);
    }
}
