//! rittoku: 音訓と学年から字を探す。
//!
//! 表は `kanji.tsv`（常用漢字表の字・旧字・音・訓と、学年別漢字配当表の学年）。rittoku-ime-dev の で作り、
//! ここへ写す（rittoku-ime-dev の core/src/kanji.tsv と同じ中身）。変換には使わない。

use serde_json::{json, Value};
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
    Exact,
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

pub fn table() -> &'static [Kanji] {
    static T: OnceLock<Vec<Kanji>> = OnceLock::new();
    T.get_or_init(|| parse(include_str!("kanji.tsv")))
}

fn parse(text: &str) -> Vec<Kanji> {
    let list = |s: &str| -> Vec<String> {
        s.split(',').filter(|x| !x.is_empty()).map(str::to_string).collect()
    };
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
fn to_hira(s: &str) -> String {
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

/// `yomi`（ひらがな。空なら読みで絞らない）と学年の範囲（1〜7、7 は小学校の外）で探す。
/// 並びは当たり方 → 学年 → 表の順（常用漢字表の音の順）
pub fn search(yomi: &str, lo: u8, hi: u8) -> Vec<Hit> {
    let yomi = to_hira(yomi);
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
    hits.sort_by_key(|h| (h.by, grade_rank(h.kanji.grade)));
    hits
}

/// 画面の `{"type": "kanji", "yomi", "min_grade", "max_grade"}` への答え。
/// 読みはひらがな・カタカナ・ローマ字（ユーザー辞書の読みと同じ直し方）
pub fn answer(message: &Value) -> Value {
    let typed = message["yomi"].as_str().unwrap_or_default().trim();
    let grade = |key: &str, default: u8| {
        message[key].as_u64().map_or(default, |g| g.clamp(1, 7) as u8)
    };
    let (lo, hi) = (grade("min_grade", 1), grade("max_grade", 7));
    let (lo, hi) = (lo.min(hi), lo.max(hi));
    let yomi = if typed.is_empty() {
        String::new()
    } else if typed.chars().any(|c| c.is_ascii_alphabetic()) {
        match setsuna_core::user_dict::normalize_reading(typed) {
            Some(r) => r,
            None => return json!({"type": "kanji", "rows": [], "status": "読みとして認識できません。"}),
        }
    } else {
        to_hira(typed)
    };
    if yomi.is_empty() && lo == 1 && hi == 7 {
        return json!({"type": "kanji", "rows": [], "status": "読みか学年を選んでください。"});
    }
    let limit = message["limit"].as_u64().unwrap_or(300).clamp(1, 3000) as usize;
    let hits = search(&yomi, lo, hi);
    let total = hits.len();
    let rows: Vec<Value> = hits
        .into_iter()
        .take(limit)
        .map(|h| {
            let k = h.kanji;
            json!({
                "char": k.ch.to_string(),
                "old": k.old,
                "grade": if k.grade == 0 { "中学以降".to_string() } else { format!("{}年", k.grade) },
                "on": k.on.join("・"),
                "kun": k.kun.join("・"),
                "match": match h.by { Match::Exact => "同じ", Match::Prefix => "頭が同じ" },
                "reading": h.reading,
            })
        })
        .collect();
    json!({"type": "kanji", "yomi": yomi, "rows": rows, "total": total, "status": Value::Null})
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
        assert!(sei.kun.iter().any(|k| k == "いきる"));
        assert_eq!(t.iter().filter(|k| k.grade == 1).count(), 80);
        assert_eq!(t.iter().filter(|k| (1..=6).contains(&k.grade)).count(), 1026);
    }

    #[test]
    fn exact_readings_come_before_prefixes_and_lower_grades_first() {
        let hits = search("いき", 1, 7);
        let first_prefix = hits.iter().position(|h| h.by == Match::Prefix).unwrap();
        assert!(hits[..first_prefix].iter().all(|h| h.by == Match::Exact));
        assert!(chars(&hits[..first_prefix]).contains('息'));
        assert!(hits.iter().any(|h| h.kanji.ch == '生' && h.by == Match::Prefix && h.reading == "いきる"));
        for w in hits[..first_prefix].windows(2) {
            assert!(grade_rank(w[0].kanji.grade) <= grade_rank(w[1].kanji.grade));
        }
        assert_eq!(search("セイ", 1, 7), search("せい", 1, 7));
    }

    #[test]
    fn the_page_gets_rows_for_a_reading_in_kana_or_romaji_and_a_grade() {
        let kana = answer(&json!({"type": "kanji", "yomi": "せい", "max_grade": 2}));
        let rows = kana["rows"].as_array().unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().any(|r| r["char"] == "生" && r["grade"] == "1年"));
        assert!(rows.iter().all(|r| r["grade"] == "1年" || r["grade"] == "2年"));
        let romaji = answer(&json!({"type": "kanji", "yomi": "sei", "max_grade": 2}));
        assert_eq!(romaji["rows"], kana["rows"]);
        let first = answer(&json!({"type": "kanji", "yomi": "", "min_grade": 1, "max_grade": 1}));
        assert_eq!(first["total"], 80);
        let outside = answer(&json!({"type": "kanji", "yomi": "", "min_grade": 7, "max_grade": 7}));
        assert_eq!(outside["total"], 2136 - 1026);
        assert!(outside["rows"][0]["grade"] == "中学以降");
    }

    #[test]
    fn nothing_asked_or_an_unknown_reading_gives_no_rows() {
        let none = answer(&json!({"type": "kanji", "yomi": ""}));
        assert!(none["rows"].as_array().unwrap().is_empty());
        assert!(none["status"].is_string());
        let unknown = answer(&json!({"type": "kanji", "yomi": "ゔゔゔ"}));
        assert!(unknown["rows"].as_array().unwrap().is_empty());
    }
}
