//! 文章から覚える。
//! 渡した文章を解析器で語に切り、「直前の語＋読み → 書き方」を数える（エンジンの学習 `Learn` の words と同じ形）。
//! ふだんの学習（候補を選んだ記録）とは別のファイル（学習のフォルダーの `文章\<作品>.json`）に、渡した文章ごとに置き、
//! あとから文章ごとに消せる。効きはふだんの学習の `WEIGHT` 倍。本文そのものは置かない（語と読みと直前の語の数だけ）。
//! 記録（record。ほかの機械への受け渡し）にも書かない
use crate::data::safe_name;
use crate::{hira, paths, Word};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// 文章から覚えた数を、ふだんの学習と合わせるときの重み
pub const WEIGHT: f64 = 0.5;

pub fn dir() -> PathBuf {
    paths::learn_dir().join("文章")
}
pub fn path(work: &str) -> PathBuf {
    dir().join(format!("{}.json", safe_name(work)))
}
/// ファイルの更新の印（動いているエンジンが読み直すかを決める）
pub fn stamp(work: &str) -> u64 {
    fs::metadata(path(work)).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos() as u64).unwrap_or(0)
}

/// 見るだけの読み（書き直す前は `read_to_write`）
fn read(p: &Path) -> Map<String, Value> {
    read_to_write(p).unwrap_or_default()
}
/// 書き直す前の読み：「無い」だけを空とみなす（読めない・壊れているまま書くと、前に覚えた文章が全部消える）
fn read_to_write(p: &Path) -> anyhow::Result<Map<String, Value>> {
    match crate::data::read_strict(p) {
        Ok(None) => Ok(Map::new()),
        Ok(Some(Value::Object(o))) => Ok(o),
        Ok(Some(_)) => anyhow::bail!("文章から学習した語のファイルの形式が正しくないため、処理を中止しました"),
        Err(e) => anyhow::bail!("文章から学習した語のファイルが{e}ため、処理を中止しました"),
    }
}
fn write(p: &Path, o: &Map<String, Value>) -> anyhow::Result<()> {
    crate::data::write_atomic(p, &serde_json::to_string(&Value::Object(o.clone()))?)
}

/// 渡した文章の印：名前（ファイルの道など）から作る短い印
pub fn tag_of(name: &str) -> String {
    // FNV-1a（版や機械によらず同じ値になるように）
    let mut h: u64 = 0xcbf29ce484222325;
    for b in name.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", h)[..10].to_string()
}

/// 文章の行を、覚える語の並びへ：ルビ《》は本体と読みの1語にし、ほかは解析器の語（読みはひらがな）。
/// `known`（同じ文章のほかの所でルビを付けた本体と読み）が出てきたら、ルビが無くてもその読みの1語にする（作者はルビを初めの1回だけ付ける）
pub fn words_of_line(line: &str, analyze: &dyn Fn(&str) -> Vec<Word>) -> Vec<Word> {
    words_of_line_with(line, analyze, &[])
}
/// 文章のルビの本体と読み（長い本体を先に）
pub fn ruby_pairs(text: &str) -> Vec<(String, String)> {
    let none = |_: &str| vec![];
    let mut v: Vec<(String, String)> = vec![];
    for line in text.lines() {
        for w in words_of_line_with(line, &none, &[]) {
            if !v.iter().any(|(s, _)| *s == w.s) {
                v.push((w.s, w.r));
            }
        }
    }
    v.sort_by_key(|(s, _)| std::cmp::Reverse(s.chars().count()));
    v
}
fn analyze_known(plain: &str, analyze: &dyn Fn(&str) -> Vec<Word>, known: &[(String, String)], out: &mut Vec<Word>) {
    if plain.is_empty() {
        return;
    }
    // いちばん前に出てくる本体（同じ位置なら長いほう）で切る
    let hit = known.iter().filter_map(|(s, r)| plain.find(s.as_str()).map(|i| (i, s, r))).min_by_key(|(i, s, _)| (*i, std::cmp::Reverse(s.len())));
    match hit {
        Some((i, s, r)) => {
            analyze_known(&plain[..i], analyze, known, out);
            out.push(Word { s: s.clone(), r: r.clone() });
            analyze_known(&plain[i + s.len()..], analyze, known, out);
        }
        None => out.extend(analyze(plain)),
    }
}
pub fn words_of_line_with(line: &str, analyze: &dyn Fn(&str) -> Vec<Word>, known: &[(String, String)]) -> Vec<Word> {
    let cs: Vec<char> = line.chars().collect();
    let mut out = vec![];
    let mut plain = String::new();
    let mut i = 0;
    let flush = |plain: &mut String, out: &mut Vec<Word>| {
        analyze_known(plain, analyze, known, out);
        plain.clear();
    };
    while i < cs.len() {
        if cs[i] == '《' {
            if let Some(e) = cs[i + 1..].iter().position(|&c| c == '》') {
                let reading = hira(&cs[i + 1..i + 1 + e].iter().collect::<String>());
                // 本体：直前の ｜ から、無ければ直前に続く漢字
                let body: String = match plain.rfind('｜') {
                    Some(b) => {
                        let s = plain[b + '｜'.len_utf8()..].to_string();
                        plain.truncate(b);
                        s
                    }
                    None => {
                        let pc: Vec<char> = plain.chars().collect();
                        let k = pc.iter().rposition(|c| !is_kanji(*c)).map(|k| k + 1).unwrap_or(0);
                        let s: String = pc[k..].iter().collect();
                        plain = pc[..k].iter().collect();
                        s
                    }
                };
                flush(&mut plain, &mut out);
                if !body.is_empty() && !reading.is_empty() {
                    out.push(Word { s: body, r: reading });
                }
                i += e + 2;
                continue;
            }
        }
        plain.push(cs[i]);
        i += 1;
    }
    plain = plain.replace('｜', "");
    flush(&mut plain, &mut out);
    out
}

fn bump(m: &mut Map<String, Value>, k: &str, s: &str) {
    let g = m.entry(k.to_string()).or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(g) = g {
        let n = g.get(s).and_then(Value::as_i64).unwrap_or(0) + 1;
        g.insert(s.to_string(), Value::from(n));
    }
}

/// 覚えた結果（数だけ。本文は返さない）
#[derive(Debug, PartialEq)]
pub struct Learned {
    pub tag: String,
    pub chars: usize,
    pub words: usize,
    pub keys: usize,
}

/// 文章 `text` を作品 `work` に覚える。同じ名前の文章をもう一度渡したら、前の分と入れ替える
pub fn learn(work: &str, name: &str, text: &str, analyze: &dyn Fn(&str) -> Vec<Word>) -> anyhow::Result<Learned> {
    let mut words = Map::new();
    let mut n = 0;
    let known = ruby_pairs(text);
    // ルビで読みを付けた語（作者が読みを示した語。作品辞書の語と同じく1位へ出す）：読み → {本体: 1}
    let mut ruby = Map::new();
    for (s, r) in &known {
        bump(&mut ruby, r, s);
    }
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut prev = String::new();
        for w in words_of_line_with(line, analyze, &known) {
            // 読みの無いもの・記号だけのものは数えない
            if w.r.is_empty() || w.s.chars().all(|c| !c.is_alphanumeric()) {
                prev = String::new();
                continue;
            }
            bump(&mut words, &format!("{prev}|{}", w.r), &w.s);
            prev = w.s;
            n += 1;
        }
    }
    let tag = tag_of(name);
    let p = path(work);
    let _lock = crate::data::write_lock();
    let mut all = read_to_write(&p)?;
    let keys = words.len();
    let mut src = Map::new();
    src.insert("name".into(), Value::from(name));
    src.insert("at".into(), Value::from(chrono::Local::now().to_rfc3339()));
    src.insert("chars".into(), Value::from(text.chars().count()));
    src.insert("words".into(), Value::Object(words));
    src.insert("ruby".into(), Value::Object(ruby));
    all.insert(tag.clone(), Value::Object(src));
    write(&p, &all)?;
    Ok(Learned { tag, chars: text.chars().count(), words: n, keys })
}

/// 渡した文章の一覧：（印, 名前, 日時, 字数, 覚えた語の種類）
pub fn list(work: &str) -> Vec<(String, String, String, u64, usize)> {
    read(&path(work))
        .iter()
        .map(|(t, v)| {
            let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            (t.clone(), s("name"), s("at"), v.get("chars").and_then(Value::as_u64).unwrap_or(0), v.get("words").and_then(Value::as_object).map_or(0, |m| m.len()))
        })
        .collect()
}

/// 印 `tag` の文章から覚えたものを消す（無ければ false）
pub fn forget(work: &str, tag: &str) -> anyhow::Result<bool> {
    let p = path(work);
    let _lock = crate::data::write_lock();
    let mut all = read_to_write(&p)?;
    if all.remove(tag).is_none() {
        return Ok(false);
    }
    write(&p, &all)?;
    Ok(true)
}

/// 作品の、渡した文章のルビの語（本体, 読み）。前の版で覚えた文章（欄が無い）からは出ない
pub fn ruby_terms(work: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    for (_, src) in read(&path(work)) {
        for (r, g) in src.get("ruby").and_then(Value::as_object).into_iter().flatten() {
            for s in g.as_object().into_iter().flatten().map(|(s, _)| s) {
                if !v.iter().any(|(a, b)| a == s && b == r) {
                    v.push((s.clone(), r.clone()));
                }
            }
        }
    }
    v
}

/// 作品の、渡した文章から覚えた数を全部足したもの（`WEIGHT` を掛ける前）
pub fn merged(work: &str) -> Map<String, Value> {
    let mut out: Map<String, Value> = Map::new();
    for (_, v) in read(&path(work)) {
        let Some(Value::Object(ws)) = v.get("words") else { continue };
        for (k, g) in ws {
            let Value::Object(g) = g else { continue };
            let e = out.entry(k.clone()).or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(e) = e {
                for (s, n) in g {
                    let cur = e.get(s).and_then(Value::as_f64).unwrap_or(0.0);
                    e.insert(s.clone(), Value::from(cur + n.as_f64().unwrap_or(0.0)));
                }
            }
        }
    }
    out
}

fn is_kanji(c: char) -> bool {
    matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}' | '々' | '〆' | 'ヶ') || ('\u{20000}'..='\u{2FFFF}').contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(s: &str) -> Vec<Word> {
        // 試しの解析器：「、」と空白で切り、読みは（かなならそのまま、ほかは「x」）
        s.split(['、', ' ']).filter(|x| !x.is_empty()).map(|x| Word { s: x.into(), r: if x.chars().all(|c| ('ぁ'..='ん').contains(&c)) { x.into() } else { "x".into() } }).collect()
    }

    #[test]
    fn ruby_becomes_one_word_with_its_reading() {
        let w = words_of_line("ここで｜叡智《えいち》の、話", &fake);
        assert_eq!(w.iter().map(|x| (x.s.as_str(), x.r.as_str())).collect::<Vec<_>>(), [("ここで", "ここで"), ("叡智", "えいち"), ("の", "の"), ("話", "x")]);
        let w = words_of_line("その、柚葵《ユズキ》は", &fake);
        assert_eq!(w.iter().map(|x| (x.s.as_str(), x.r.as_str())).collect::<Vec<_>>(), [("その", "その"), ("柚葵", "ゆずき"), ("は", "は")]);
        // 同じ文章の、ルビの無い所の同じ字も、ルビの読みで
        let text = "｜柚葵《ユズキ》は来た
その、柚葵は笑った";
        let known = ruby_pairs(text);
        assert_eq!(known, [("柚葵".to_string(), "ゆずき".to_string())]);
        let w = words_of_line_with("その、柚葵は笑った", &fake, &known);
        assert_eq!(w.iter().map(|x| (x.s.as_str(), x.r.as_str())).collect::<Vec<_>>(), [("その", "その"), ("柚葵", "ゆずき"), ("は笑った", "x")]);
        // 閉じない《は、そのまま字として
        assert_eq!(words_of_line("あ《い", &fake).len(), 1);
    }

    #[test]
    fn tag_is_stable() {
        assert_eq!(tag_of("a.txt"), tag_of("a.txt"));
        assert_ne!(tag_of("a.txt"), tag_of("b.txt"));
        assert_eq!(tag_of("a.txt").len(), 10);
    }
}
