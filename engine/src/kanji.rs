//! 音訓と学年から字を探す。
//!
//! 表は `kanji.tsv`（常用漢字表の字・旧字・音・訓と、学年別漢字配当表の学年。 で作る）。
//! 読みの分からない字を、知っている音か訓と、習う学年から探す窓の、エンジンの側の口。窓の形はまだ決めていない（作者への問い）。
//! 変換の道（候補の並び）には使わない。

use std::sync::OnceLock;

/// 表の1字
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kanji {
    pub ch: char,
    /// 常用漢字表の括弧の中の旧字（無ければ空）
    pub old: String,
    /// 学年別漢字配当表の学年（1〜6）。小学校で習わない字は 0
    pub grade: u8,
    /// 音（カタカナ）
    pub on: Vec<String>,
    /// 訓（ひらがな）
    pub kun: Vec<String>,
}

/// 読みの当たり方。並びはこの順（同じ読みの字が先、読みの頭が合う字があと）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Match {
    /// 音か訓が読みと同じ
    Exact,
    /// 音か訓の頭が読みと同じ（いき → 生〔いきる〕）
    Prefix,
}

/// 探した結果の1字
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub kanji: &'static Kanji,
    pub by: Match,
    /// 当たった音か訓（音はカタカナのまま）。読みを渡さなかったときは空
    pub reading: String,
}

/// 探す条件
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Query {
    /// 音か訓（ひらがなでもカタカナでもよい）。空なら読みで絞らない
    pub yomi: String,
    /// 学年の下限と上限（1〜6、7 は小学校で習わない字）。無ければ絞らない
    pub min_grade: Option<u8>,
    pub max_grade: Option<u8>,
}

pub fn table() -> &'static [Kanji] {
    static T: OnceLock<Vec<Kanji>> = OnceLock::new();
    T.get_or_init(|| parse(include_str!("kanji.tsv")))
}

fn parse(text: &str) -> Vec<Kanji> {
    let list = |s: &str| -> Vec<String> { s.split(',').filter(|x| !x.is_empty()).map(str::to_string).collect() };
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            Some(Kanji {
                ch: f.first()?.chars().next()?,
                old: f.get(1)?.to_string(),
                grade: f.get(2)?.parse().ok()?,
                on: list(f.get(3)?),
                kun: list(f.get(4).copied().unwrap_or("")),
            })
        })
        .collect()
}

/// カタカナをひらがなへ（ほかの字はそのまま）
pub fn to_hira(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'ァ'..='ヶ' => char::from_u32(c as u32 - 0x60).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// 学年の並びの順（小学校で習わない 0 は 7 として、いちばんあと）
fn grade_rank(g: u8) -> u8 {
    if g == 0 {
        7
    } else {
        g
    }
}

pub fn search(q: &Query) -> Vec<Hit> {
    let yomi = to_hira(q.yomi.trim());
    let lo = q.min_grade.unwrap_or(1);
    let hi = q.max_grade.unwrap_or(7);
    let mut hits: Vec<Hit> = table()
        .iter()
        .filter(|k| (lo..=hi).contains(&grade_rank(k.grade)))
        .filter_map(|k| {
            if yomi.is_empty() {
                return Some(Hit { kanji: k, by: Match::Exact, reading: String::new() });
            }
            let mut best: Option<(Match, &String)> = None;
            for r in k.on.iter().chain(&k.kun) {
                let h = to_hira(r);
                let m = if h == yomi {
                    Match::Exact
                } else if h.starts_with(&yomi) {
                    Match::Prefix
                } else {
                    continue;
                };
                if best.is_none_or(|(b, _)| m < b) {
                    best = Some((m, r));
                }
            }
            best.map(|(by, r)| Hit { kanji: k, by, reading: r.clone() })
        })
        .collect();
    // 当たり方 → 学年 → 表の順（常用漢字表の音の順）
    hits.sort_by_key(|h| (h.by, grade_rank(h.kanji.grade)));
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(hits: &[Hit]) -> String {
        hits.iter().map(|h| h.kanji.ch).collect()
    }

    #[test]
    fn the_table_has_every_joyo_kanji() {
        let t = table();
        assert_eq!(t.len(), 2136);
        let sei = t.iter().find(|k| k.ch == '生').unwrap();
        assert_eq!(sei.grade, 1);
        assert_eq!(sei.on, ["セイ", "ショウ"]);
        assert!(sei.kun.iter().any(|k| k == "いきる"));
        let aku = t.iter().find(|k| k.ch == '悪').unwrap();
        assert_eq!((aku.old.as_str(), aku.grade), ("惡", 3));
        assert_eq!(t.iter().filter(|k| k.grade == 1).count(), 80);
        assert_eq!(t.iter().filter(|k| (1..=6).contains(&k.grade)).count(), 1026);
    }

    #[test]
    fn on_readings_match_in_hiragana_or_katakana() {
        let a = search(&Query { yomi: "せい".into(), ..Query::default() });
        let b = search(&Query { yomi: "セイ".into(), ..Query::default() });
        assert_eq!(a, b);
        assert!(a.iter().all(|h| h.by == Match::Exact));
        assert!(chars(&a).contains('生'));
        assert!(chars(&a).contains('静'));
    }

    #[test]
    fn exact_readings_come_before_prefixes_and_lower_grades_first() {
        let hits = search(&Query { yomi: "いき".into(), ..Query::default() });
        let first_prefix = hits.iter().position(|h| h.by == Match::Prefix).unwrap();
        assert!(hits[..first_prefix].iter().all(|h| h.by == Match::Exact));
        assert!(chars(&hits[..first_prefix]).contains('息'));
        assert!(hits.iter().any(|h| h.kanji.ch == '生' && h.by == Match::Prefix && h.reading == "いきる"));
        for w in hits[..first_prefix].windows(2) {
            assert!(grade_rank(w[0].kanji.grade) <= grade_rank(w[1].kanji.grade));
        }
    }

    #[test]
    fn grades_narrow_the_list() {
        let low = search(&Query { yomi: "せい".into(), min_grade: None, max_grade: Some(2) });
        assert!(low.iter().all(|h| (1..=2).contains(&h.kanji.grade)));
        assert!(chars(&low).contains('生'));
        let first = search(&Query { yomi: String::new(), min_grade: Some(1), max_grade: Some(1) });
        assert_eq!(first.len(), 80);
        let outside = search(&Query { yomi: String::new(), min_grade: Some(7), max_grade: Some(7) });
        assert_eq!(outside.len(), 2136 - 1026);
    }

    #[test]
    fn an_unknown_reading_finds_nothing() {
        assert!(search(&Query { yomi: "ゔゔゔ".into(), ..Query::default() }).is_empty());
    }
}
