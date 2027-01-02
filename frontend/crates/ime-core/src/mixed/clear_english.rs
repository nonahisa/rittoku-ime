// rittoku: 英単語と言い切れる打ち方は、英字のまま残す（
// 選択肢の答え D0160：note・game・blog は英字のまま最初に出し、Enter でそのまま入る。made・sake・are のように日本語にも読める打ち方は、日本語を先に）
use super::*;

/// ローマ字で全部かなに読めてしまうが、そのかなが日本語の言葉でない英単語。頻度や読み辞書の重みでは線が引けない
/// （のて は「野手」19.1、人の名前の りな・まな も同じ重さ）ので、語を並べて持つ（右はスペースで出すカタカナ）。
/// 入れない物：日本語にも読める語（home 褒め・hero へろ・name 舐め・same 冷め・site して・side 師で・use 失せ・more 漏れ・human 不満・mouse 申せ・shine 死ね・
/// suite 空いて）、よく打つ日本語の打ち始め（main 毎日・sense 先生・undo 運動・button ぶっ飛んだ・area あれ、あの）、人の名前、カタカナ語がそのまま読める語（zero・piano）
const WORDS: &[(&str, &str)] = &[
    ("begin", "ビギン"), ("base", "ベース"), ("bike", "バイク"), ("blog", "ブログ"), ("camera", "カメラ"), ("case", "ケース"),
    ("chain", "チェーン"), ("code", "コード"), ("damage", "ダメージ"), ("data", "データ"), ("drama", "ドラマ"), ("event", "イベント"),
    ("fake", "フェイク"), ("fame", "フェイム"), ("fate", "フェイト"), ("female", "フィメール"), ("figure", "フィギュア"), ("file", "ファイル"),
    ("fire", "ファイア"), ("game", "ゲーム"), ("garage", "ガレージ"), ("gate", "ゲート"), ("gauge", "ゲージ"), ("genre", "ジャンル"),
    ("guide", "ガイド"), ("guitar", "ギター"), ("horizon", "ホライズン"), ("house", "ハウス"), ("idea", "アイデア"), ("image", "イメージ"),
    ("info", "インフォ"), ("inside", "インサイド"), ("join", "ジョイン"), ("joke", "ジョーク"), ("june", "ジューン"), ("lake", "レイク"),
    ("lane", "レーン"), ("late", "レイト"), ("leave", "リーブ"), ("lemon", "レモン"), ("life", "ライフ"), ("like", "ライク"),
    ("line", "ライン"), ("lion", "ライオン"), ("live", "ライブ"), ("logo", "ロゴ"), ("lose", "ルーズ"), ("love", "ラブ"),
    ("machine", "マシン"), ("magazine", "マガジン"), ("maintain", "メンテイン"), ("maison", "メゾン"), ("manage", "マネージ"),
    ("mansion", "マンション"), ("massage", "マッサージ"), ("message", "メッセージ"), ("mission", "ミッション"), ("mode", "モード"),
    ("moon", "ムーン"), ("motion", "モーション"), ("movie", "ムービー"), ("music", "ミュージック"), ("nature", "ネイチャー"),
    ("negative", "ネガティブ"), ("noise", "ノイズ"), ("note", "ノート"), ("onion", "オニオン"), ("orange", "オレンジ"), ("oven", "オーブン"),
    ("page", "ページ"), ("phone", "フォン"), ("pipe", "パイプ"), ("poison", "ポイズン"), ("pose", "ポーズ"), ("position", "ポジション"),
    ("potato", "ポテト"), ("radio", "ラジオ"), ("range", "レンジ"), ("reason", "リーズン"), ("region", "リージョン"), ("remake", "リメイク"),
    ("remote", "リモート"), ("rename", "リネーム"), ("resume", "レジュメ"), ("retire", "リタイア"), ("rope", "ロープ"), ("rose", "ローズ"),
    ("rule", "ルール"), ("sale", "セール"), ("scene", "シーン"), ("seven", "セブン"), ("shade", "シェード"), ("shape", "シェイプ"),
    ("size", "サイズ"), ("stage", "ステージ"), ("store", "ストア"), ("tape", "テープ"), ("tattoo", "タトゥー"), ("tension", "テンション"),
    ("texture", "テクスチャ"), ("theme", "テーマ"), ("time", "タイム"), ("title", "タイトル"), ("token", "トークン"), ("tokyo", "トーキョー"),
    ("tube", "チューブ"), ("union", "ユニオン"), ("upon", "アポン"), ("usage", "ユーセージ"), ("video", "ビデオ"), ("voice", "ボイス"),
    ("vote", "ボート"), ("wave", "ウェーブ"), ("white", "ホワイト"), ("wide", "ワイド"), ("wife", "ワイフ"), ("wiki", "ウィキ"),
    ("wine", "ワイン"), ("wipe", "ワイプ"), ("wire", "ワイヤー"), ("wise", "ワイズ"), ("woman", "ウーマン"), ("women", "ウィメン"),
    ("zone", "ゾーン"),
];

/// 終わりの子音が読み残る英単語（たb・ひt）。打っている途中は日本語の打ちかけ（食べる・ひと）と見分けが付かないので、
/// 打ち終えたとき（Enter・Space）か、続きに助詞が来たときだけ英字にする
const LEFT_LETTER: &[(&str, &str)] = &[
    ("tab", "タブ"), ("tag", "タグ"), ("hit", "ヒット"), ("six", "シックス"), ("kind", "カインド"), ("hair", "ヘア"), ("hour", "アワー"),
    ("sent", "セント"), ("matter", "マター"), ("deal", "ディール"), ("god", "ゴッド"), ("bad", "バッド"), ("tax", "タックス"),
    ("monday", "マンデー"), ("wait", "ウェイト"), ("bus", "バス"), ("item", "アイテム"),
];

/// 打っている途中でよく通る日本語の綴り（誰にでもできる の mode、のだ、たぶん の data）なので、「の」のあとでは見ない語
const HEAD_ONLY: &[&str] = &["mode", "data", "base", "house", "gate", "size", "rose", "tension", "like", "line", "live", "late", "lane", "lake", "life", "lion", "logo", "lose", "love"];

/// 英単語のあとに続く助詞・言い切りの綴り
const AFTER: &[&str] = &[
    "wo", "ga", "ha", "ni", "no", "to", "de", "mo", "he", "ya", "ka", "kara", "made", "yori", "da", "tte", "suru", "shite", "shita",
];

/// 読み辞書の1語として、これより軽い読みは日本語の言葉（`HEAD_WORD_COST` と同じ線）
const JAPANESE_WORD: f32 = 15.0;

/// 打った字の中の英単語（字の位置）と、そのカタカナ
pub(crate) struct ClearWord {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) katakana: &'static str,
}

impl MixedModel {
    /// 打った字のうち、英単語と言い切れる所（`a..b`）。打ち始めか、「の」のあと（この・その・私の）で、打った字の終わりまでか助詞が続くときだけ。
    /// 続きを合わせると日本語の言葉になる物（gamen 画面・houseki 宝石・rosen 路線）は日本語
    pub(crate) fn clear_english(&self, chars: &[char], fin: bool, lexicon: &Lexicon) -> Option<ClearWord> {
        let text: String = chars.iter().collect();
        if !text.is_ascii() {
            return None;
        }
        // 「の」のあとは、いちばん後ろの物から見る。「もの」の「の」（けもの・ばけもの・着物＋の手）は助詞でないので見ない（こどもの は助詞）
        let particle = |t: &str| t.ends_with("no") && (!t.ends_with("mono") || t.ends_with("domono"));
        let starts = std::iter::once(0).chain((3..chars.len()).rev().filter(|&i| particle(&text[..i])));
        for a in starts {
            let rest = &text[a..];
            let words = WORDS.iter().map(|w| (*w, false)).chain(LEFT_LETTER.iter().map(|w| (*w, true)));
            for ((word, katakana), left) in words {
                let Some(after) = rest.strip_prefix(word) else { continue };
                if a > 0 && HEAD_ONLY.contains(&word) || left && !fin && after.is_empty() {
                    continue;
                }
                if after.is_empty() || follows(word, after, fin || left) && !longer_japanese(lexicon, rest, word) {
                    return Some(ClearWord { start: a, end: a + word.len(), katakana });
                }
            }
        }
        None
    }
}

impl MixedModel {
    /// `spans` に `clear_english` を当てた形。元の読みが、その語より長い英単語（timedelta）に読んでいれば元のまま
    pub(crate) fn with_clear_english(&self, typed: &str, before: Option<&str>, fin: bool, lexicon: &Lexicon, spans: Vec<Span>) -> Vec<Span> {
        let chars: Vec<char> = typed.chars().collect();
        let Some(ClearWord { start: a, end: b, .. }) = self.clear_english(&chars, fin, lexicon) else {
            return spans;
        };
        if spans.iter().any(|s| s.lang == Lang::En && s.start <= a && s.end >= b) {
            return spans;
        }
        let mask: Vec<Option<Lang>> = (0..chars.len())
            .map(|i| match i {
                _ if (a..b).contains(&i) => Some(Lang::En),
                _ => chars[i].is_ascii_alphabetic().then_some(Lang::Ja),
            })
            .collect();
        self.segment_masked(typed, before, fin, Some(&mask)).0
    }
}

/// `after` が助詞で始まるか、打っている途中の助詞の頭の子音か（読み残る英単語は `whole` で呼び、子音だけでは英字にしない。hitsuyou 必要・hairyo 配慮 の途中）
fn follows(word: &str, after: &str, whole: bool) -> bool {
    // hit + to は ひっと（ヒット）。n で終わる語のあとの母音・y は、な行の続き
    // 句読点・数字（note, ・note2）。長音（のてー）は日本語
    if !after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '-') {
        return true;
    }
    if after.as_bytes()[0] == *word.as_bytes().last().unwrap() && !word.ends_with('n') {
        return false;
    }
    if !whole && AFTER.iter().any(|p| p.len() > after.len() && p.starts_with(after)) {
        return true;
    }
    AFTER.iter().any(|p| after.starts_with(p))
}

/// `rest` を日本語に読むと、`word` の所を越えて続く日本語の言葉が頭にある（がめん 画面）
fn longer_japanese(lexicon: &Lexicon, rest: &str, word: &str) -> bool {
    let kana_of = |s: &str| {
        let chars: Vec<char> = s.chars().collect();
        let mut out = String::new();
        for unit in romaji_units(&chars, true) {
            match unit.kind {
                UnitKind::Kana(k) => out.push_str(&k),
                _ => break,
            }
        }
        out
    };
    let (all, own) = (kana_of(rest), kana_of(word).chars().count());
    let ends = all.char_indices().map(|(i, c)| i + c.len_utf8()).skip(own).take(6);
    ends.map(|e| &all[..e]).any(|k| lexicon.words(k, 1).first().is_some_and(|(_, cost)| *cost <= JAPANESE_WORD))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "の\tの\t3.0\tpart\nて\tて\t3.0\tpart\nに\tに\t3.0\tpart\nを\tを\t3.0\tpart\nで\tで\t3.0\tpart\nも\tも\t3.0\tpart\n\
        野手\tのて\t19.0\tnoun\nこの\tこの\t5.0\tpart\nまで\tまで\t6.0\tpart\n酒\tさけ\t9.0\tnoun\nあれ\tあれ\t7.9\tnoun\n\
        褒め\tほめ\t11.6\tverb\n画面\tがめん\t9.0\tnoun\n宝石\tほうせき\t10.0\tnoun\n路線\tろせん\t10.0\tnoun\n出来る\tできる\t7.0\tverb\n\
        誰\tだれ\t7.0\tnoun\n食べる\tたべる\t9.0\tverb\nヒット\tひっと\t9.0\tnoun\nなの\tなの\t3.0\tpart\n";

    /// 作者 ：英単語と分かる打ち方は、どこで打っても英字のまま。打っている間に見える字と、Enter で入る字も同じ
    #[test]
    fn a_clear_english_word_stays_in_letters_and_what_is_japanese_too_stays_japanese() {
        let path = std::env::temp_dir().join(format!("rittoku-clear-english-{}.lexicon", std::process::id()));
        std::fs::write(&path, Lexicon::build(TABLE, None).unwrap()).unwrap();
        let lexicon = Lexicon::open(&path).unwrap();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
        let m = MixedModel::load(&dir).unwrap();
        for before in [None, Some(""), Some("　"), Some("その"), Some("歩いた。"), Some("歩いた。　"), Some("「")] {
            let shown = |typed: &str, fin: bool| {
                let (chars, spans) = m.cased_with(typed, before, fin, Casing::default(), Some(&lexicon));
                let (text, pending) = render_parts(&chars, &spans, fin, &HashMap::new());
                text + &pending
            };
            for (typed, want) in [
                ("note", "note"),
                ("game", "game"),
                ("blog", "blog"),
                ("notewo", "noteを"),
                ("gamenikatsu", "gameにかつ"),
                ("gametoka", "gameとか"),
                ("kononote", "このnote"),
                ("kononoteni", "このnoteに"),
                // 日本語にも読める打ち方
                ("made", "まで"),
                ("sake", "さけ"),
                ("are", "あれ"),
                ("home", "ほめ"),
                // 続けると日本語の言葉
                ("houseki", "ほうせき"),
                ("rosenwo", "ろせんを"),
                ("gamenwo", "がめんを"),
                ("darenidemodekiru", "だれにでもできる"),
                ("taberu", "たべる"),
                ("hitto", "ひっと"),
            ] {
                for fin in [false, true] {
                    assert_eq!(shown(typed, fin), want, "{before:?} {typed} fin={fin}");
                }
            }
            assert_eq!(shown("gamen", true), "がめん", "{before:?}");
            // 打っている途中の 必要・配慮 が、一瞬でも英単語に見えない
            for typed in ["hits", "hitsu", "hairy", "hairyo", "tabet"] {
                assert!(!["hit", "hair", "tab"].iter().any(|w| shown(typed, false).contains(w)), "{before:?} {typed}: {}", shown(typed, false));
            }
            // 読み残る英単語は、打ち終えてから
            assert_eq!(shown("tab", true), "tab", "{before:?}");
            assert_eq!(shown("hit", true), "hit", "{before:?}");
        }
        drop(lexicon);
        let _ = std::fs::remove_file(&path);
    }

    /// 並べた語に、日本語の言葉の綴りが混ざっていない（12-29 の選択肢の答えの②）
    #[test]
    fn the_list_has_no_word_that_is_japanese_too() {
        for w in ["made", "sake", "are", "home", "name", "same", "site", "make", "take", "more", "some", "one", "here", "hero", "human", "side", "shine", "suite", "main", "sense"] {
            assert!(!WORDS.iter().chain(LEFT_LETTER).any(|(x, _)| *x == w), "{w}");
        }
    }
}

impl MixedModel {
    /// 日本語のあと（彼は・「）で打った英単語が、読めない子音の残る日本語に崩れたとき（mailde まいlで・jsonga jそんが）、文の頭と同じ重みで
    /// 読み直し、よく使う英単語になって崩れが無くなるなら、そちらを採る。
    /// 読み切れるローマ字は途中に子音を残さないので、ふつうの日本語はここへ来ない。打っている途中の終わりの子音（まいl）は、まだ崩れと見ない
    pub(crate) fn mend_broken_english(&self, typed: &str, before: Option<&str>, fin: bool, spans: Vec<Span>) -> Vec<Span> {
        let chars: Vec<char> = typed.chars().collect();
        if before.is_none_or(|b| b.is_empty()) || !broken(&chars, &spans, fin) {
            return spans;
        }
        let (again, cost) = self.segment_masked(typed, Some(SPACED_HEAD), fin, None);
        let again = self.letter_words(typed, Some(SPACED_HEAD), fin, again, cost);
        let whole = |s: &Span| s.end - s.start >= 3 && self.common_word(&chars[s.start..s.end]);
        let better = again.iter().any(|s| s.lang == Lang::En)
            && again.iter().filter(|s| s.lang == Lang::En).all(whole)
            && !broken(&chars, &again, fin);
        if better { again } else { spans }
    }
}

/// 日本語の区切りの途中に、かなに読めない英字が残っているか（打っている途中の、打った字の終わりは数えない）
fn broken(chars: &[char], spans: &[Span], fin: bool) -> bool {
    spans.iter().filter(|s| s.lang == Lang::Ja).any(|s| {
        let part = &chars[s.start..s.end];
        romaji_units(part, fin || s.end < chars.len()).iter().any(|u| {
            !matches!(u.kind, UnitKind::Kana(_)) && part[u.start].is_ascii_alphabetic() && (fin || s.start + u.end < chars.len())
        })
    })
}
