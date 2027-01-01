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

/// 前の字が空白だけで、全角の空白を含む（文書の頭の段落の字下げ）。日本語の文を書き始める所と読む
pub(crate) fn only_ideographic_space(before: &str) -> bool {
    before.contains('\u{3000}') && before.chars().all(char::is_whitespace)
}

/// 日本語のあとに半角の空白がある所：`head_latin` の重みを足さずに読むときの前の字
pub(crate) const SPACED_HEAD: &str = "。 ";

/// 読み辞書の1語として、これより重い読みは日本語の言葉と見ない（数え：まで 6.6・待て 13.2・野手〔のて〕19.1。
/// 15 を超えるよく使う英単語で、日本語でもふつうの言葉は無かった）
const HEAD_WORD_COST: f32 = 15.0;

impl MixedModel {
    /// 段落の頭で are・made が英字のまま残る件：日本語のあとの空白が
    /// 全角なら、次の英単語へ移る重みに、日本語の文の頭に英単語が来る珍しさ（かなのモデルの `^^` のあとの `@`）を足す。
    /// 空白なしの所はカーソルの前のかなから同じ重みを足していて、空白があるときだけ抜けていた。
    /// 半角の空白は英語を打つ合図なので、足さない
    pub(crate) fn head_latin(&self, before: Option<&str>) -> f64 {
        let ideographic = before.is_some_and(|b| {
            b.chars()
                .rev()
                .take_while(|c| c.is_whitespace())
                .any(|c| c == '\u{3000}')
        });
        if ideographic {
            self.tables.kana_cost('^', '^', '@')
        } else {
            0.0
        }
    }

    /// 日本語の区切りの頭（`start`）から `at` の w までが、よく使う英単語（few・show・window）：その w は笑いではない
    pub(crate) fn word_to_w(&self, chars: &[char], start: usize, at: usize) -> bool {
        chars[start..=at].iter().all(|c| c.is_ascii_alphabetic()) && self.common_word(&chars[start..=at])
    }

    /// `a..b` の2字の英単語（ok）を中に持つ、もっと長いよく使う英単語（took）が、日本語の区切り `span` の中にある
    pub(crate) fn inside_a_longer_word(&self, chars: &[char], span: Span, a: usize, b: usize) -> bool {
        (span.start.max(a.saturating_sub(12))..=a).any(|x| {
            (b..=span.end.min(b + 12)).any(|y| {
                y - x > b - a
                    && chars[x..y].iter().all(|c| c.is_ascii_alphabetic())
                    && self.common_word(&chars[x..y])
            })
        })
    }

    pub(crate) fn common_word(&self, chars: &[char]) -> bool {
        let word: String = chars.iter().map(|c| c.to_ascii_lowercase()).collect();
        if self.known(&word).is_some_and(|f| f >= self.params.letter_word_floor) {
            return true;
        }
        // `known` は日本語の文での頻度が主。英文でよく使う語（few・took）は、英文の側の頻度で見る
        self.tables.word(&word).is_some_and(|(_, en)| f64::from(en) >= 1e-5 * self.tables.en_total())
    }

    /// 段落の頭（`head_latin` の重みを足す所）で打った先頭の語が、足さなければ英単語で、そのよく使う英単語の読みが
    /// 読み辞書に1語として無い（か、とてもまれな）とき：日本語と取り違えたのではないので、英字のまま残す（note・house）
    pub(crate) fn english_at_head(
        &self,
        typed: &str,
        before: Option<&str>,
        fin: bool,
        lexicon: Option<&Lexicon>,
    ) -> bool {
        let Some(lexicon) = lexicon else {
            return false;
        };
        let japanese = |b: &str| only_ideographic_space(b) || context_lang(b) == Some(Lang::Ja);
        if !before.is_some_and(|b| japanese(b) && self.head_latin(Some(b)) > 0.0) {
            return false;
        }
        let head = |fin: bool| {
            let (spans, _) = self.segment_masked(typed, Some(SPACED_HEAD), fin, None);
            spans.first().copied().filter(|s| s.lang == Lang::En && s.start == 0)
        };
        let Some(first) = head(fin) else {
            return false;
        };
        // 打ち終えるとかなに読む語（mode「もで」）は、打っている間もかなにする：Enter で見えた字と替わらない
        if !fin && head(true).is_none_or(|done| done.end != first.end) {
            return false;
        }
        let chars: Vec<char> = typed.chars().take(first.end).collect();
        let word: String = chars.iter().collect();
        if !word.chars().all(|c| c.is_ascii_lowercase())
            || self.known(&word).is_none_or(|f| f < self.params.kana_word_floor)
        {
            return false;
        }
        let mut kana = String::new();
        for unit in romaji_units(&chars, true) {
            match unit.kind {
                UnitKind::Kana(k) => kana.push_str(&k),
                // ローマ字で読み切れない語は、重みを足しても英字のまま残る
                _ => return false,
            }
        }
        lexicon.words(&kana, 1).first().is_none_or(|(_, cost)| *cost > HEAD_WORD_COST)
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    /// 元の重み（試しのデータ）と、Rittoku が配っている重み（元の 0.2.1。あとから足された5つの項目が無い）
    fn models() -> [(&'static str, MixedModel); 2] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/mixed");
        let newer = MixedModel::load(&dir).unwrap();
        let mut shipped = MixedModel::load(&dir).unwrap();
        let off = MixedParams::default();
        shipped.params.pending_small = off.pending_small;
        shipped.params.unit = off.unit;
        shipped.params.letter_word_floor2 = off.letter_word_floor2;
        shipped.params.camel = off.camel;
        shipped.params.laugh = off.laugh;
        [("元の重み", newer), ("配る重み", shipped)]
    }

    /// 打っている途中（`fin` が偽）と、Enter で打ち終えたあと（真）の字
    fn shown(m: &MixedModel, typed: &str, before: &str, fin: bool) -> String {
        let (chars, spans) = m.cased(typed, Some(before), fin, Casing::default());
        let (text, pending) = render_parts(&chars, &spans, fin, &HashMap::new());
        text + &pending
    }

    /// 段落の頭で全角の空白を打ったあとの
    /// 日本語の言葉（あれ・まで・待て）が、同じ綴りの英単語（are・made・mate）に取られていた
    #[test]
    fn japanese_after_an_ideographic_space_stays_japanese() {
        for (name, m) in models() {
            for before in ["歩いた。　", "「そう」　", "　", "　　"] {
                for (typed, kana) in [
                    ("are", "あれ"),
                    ("made", "まで"),
                    ("mate", "まて"),
                    ("toge", "とげ"),
                    ("ine", "いね"),
                ] {
                    for fin in [false, true] {
                        assert_eq!(
                            shown(&m, typed, before, fin),
                            kana,
                            "{name} {before:?} {typed} fin={fin}"
                        );
                    }
                }
            }
        }
    }

    /// 同じ所でも、ローマ字で読めない英単語と、Shift で打った英単語は英字のまま。英文の続きと、日本語のあとの
    /// 半角の空白（英語の合図）は、元のまま英語に読む
    #[test]
    fn english_after_a_space_stays_english() {
        for (name, m) in models() {
            for before in ["歩いた。　", "　"] {
                for typed in ["google", "windows", "twitter", "Note", "Game"] {
                    assert_eq!(shown(&m, typed, before, true).to_lowercase(), typed.to_lowercase(), "{name} {before:?}");
                }
            }
            assert_eq!(shown(&m, "made", "I ", true), "made", "{name}");
            assert_eq!(shown(&m, "game", "The ", true), "game", "{name}");
            assert_eq!(shown(&m, "note", "リリース ", true), "note", "{name}");
        }
    }

    /// 段落の頭でも、読み辞書に1語として無い読みのよく使う英単語（note「のて」・house「ほうせ」）は、英字のまま
    /// （note のような、日本語の言葉でない英単語は残す）。辞書にある読み（まで・待て）はかな。
    /// 続けて打った宝石（houseki）も、途中の house に引かれない
    #[test]
    fn an_english_word_that_is_no_japanese_word_stays_english_at_the_head() {
        let table = "まで\tまで\t6.0\tpart\n待て\tまて\t13.0\tverb\nの\tの\t3.0\tpart\nて\tて\t3.0\tpart\n\
                     野手\tのて\t19.0\tnoun\nも\tも\t3.0\tpart\nで\tで\t3.0\tpart\n宝石\tほうせき\t10.0\tnoun\n";
        let path = std::env::temp_dir().join(format!("rittoku-mixed-head-{}.lexicon", std::process::id()));
        std::fs::write(&path, Lexicon::build(table, None).unwrap()).unwrap();
        let lexicon = Lexicon::open(&path).unwrap();
        for (name, m) in models() {
            for before in ["歩いた。　", "　"] {
                for (typed, want) in [
                    ("note", "note"),
                    ("house", "house"),
                    ("made", "まで"),
                    ("mate", "まて"),
                    ("houseki", "ほうせき"),
                    // 0.11.5 は もで。日本語の言葉でないので、英字に（D0160。`clear_english`）
                    ("mode", "mode"),
                ] {
                    for fin in [false, true] {
                        let (chars, spans) =
                            m.cased_with(typed, Some(before), fin, Casing::default(), Some(&lexicon));
                        let (text, pending) = render_parts(&chars, &spans, fin, &HashMap::new());
                        assert_eq!(text + &pending, want, "{name} {before:?} {typed} fin={fin}");
                    }
                }
            }
        }
        // 英文のあとの全角の空白は、日本語の段落の頭ではない：読みは辞書なしのときと同じ
        let (_, m) = &models()[1];
        let lex = |typed: &str| {
            let spans = m.segment_with(typed, Some("This is a pen.　"), true, Some(&lexicon));
            spans.iter().map(|s| s.lang).collect::<Vec<_>>()
        };
        assert!(!m.english_at_head("note", Some("This is a pen.　"), true, Some(&lexicon)));
        assert_eq!(lex("made"), [Lang::Ja]);
        drop(lexicon);
        let _ = std::fs::remove_file(&path);
    }

    /// 元のいまの重みで、w で終わる英単語の w が笑いに、took の中の ok が
    /// 1語に読まれていた。笑い（たなあwww・ねw）と、日本語のあとの ok は、元の重みのとおり
    #[test]
    fn a_word_ending_in_w_is_no_laugh_and_ok_is_not_cut_out_of_a_word() {
        let (_, m) = &models()[0];
        for before in ["その", "歩いた。　", "歩いた。"] {
            for typed in ["few", "show", "window", "review", "follow"] {
                let got = shown(m, typed, before, true);
                assert!(!got.ends_with('w') || got == typed, "{before:?} {typed} → {got}");
            }
            for typed in ["took", "look", "book"] {
                let got = shown(m, typed, before, true);
                assert!(!got.contains("OK"), "{before:?} {typed} → {got}");
            }
            for (typed, want) in [
                ("tanaawww", "たなあwww"),
                ("hanasenaindesukedonew", "はなせないんですけどねw"),
                ("sugoiw", "すごいw"),
                ("itametejunbiokdesu", "いためてじゅんびOKです"),
            ] {
                assert_eq!(shown(m, typed, before, true), want, "{before:?}");
            }
        }
    }
}
