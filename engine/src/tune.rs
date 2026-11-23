//! 辞書チューニング。
//!
//! - `novel-ime-core mcp`：手元の stdio の MCP サーバー（1行ごとの JSON-RPC 2.0。ネットへ口を開けない）。道具は読むことと案を置くことだけ：
//!   `dict_list`・`dict_review`・`dict_propose`・`dict_proposals`。辞書を変える道具は無い
//! - **既定は切**：設定（`%LOCALAPPDATA%\rittoku-ime\辞書チューニング.json` の `enabled`）で作者が入れたときだけ、道具が辞書を読む。頼むたびに読み直す
//! - 当てるのは核の命令（設定のアプリが、作者が認めたときに呼ぶ）：`dict-apply <案>`・`dict-reject <案>`・`dict-restore <控え>`・`dict-backups`。
//!   当てる前に、変える辞書の写しを控え（`辞書チューニング\控え\<時刻>\`）に置き、登録した語は記録にも出来事を書く（ほかの機械とそろう）
//! - 壊れた辞書（JSON が読めない）は直さない。読むときは「壊れている」と答え、その作品への案は受けない
//! - 渡さないもの：頼みの記録・殻の予測と選び直しの記録・文から学ぶ元の文・試しの置き場。答えに出るのは辞書の語・読み・数と、
//!   学習の直前の語（(c)：直前の語は本文のかけらで、クラウドの AI ならその会社へ渡る。道具の説明に書く）

use crate::{data, paths, pick};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// 道具の説明の終わりに必ず付ける断り
const NOTE: &str = "【渡るもの】この道具の答えは、呼んだ AI へ渡ります。クラウドの AI なら、その AI の会社へ渡ります。学習には直前の語（本文のかけら、1〜3語）が入っていて、それもその AI の会社へ渡ります。チャットやブラウザなど、作品の外で打った語の学習も渡ります。打った字の記録と本文そのもの、鍵や URL・パスワードのような字は渡しません。【変えること】辞書は読むだけです。辞書を変えるのは、作者が設定のアプリで1件ずつ認めた案だけです（当てる前に控えを置きます）。";
const LIST_MAX: usize = 500;
/// 作品の決まらないとき（共通）の並びを指す名前
const COMMON: &str = "共通";

pub fn cfg_path() -> PathBuf {
    paths::var_os("RITTOKU_TUNE_CONFIG").map(PathBuf::from).unwrap_or_else(|| paths::local_dir().join("辞書チューニング.json"))
}
pub fn enabled() -> bool {
    fs::read(cfg_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)).ok())
        .and_then(|v| v["enabled"].as_bool())
        .unwrap_or(false)
}
pub fn tune_dir() -> PathBuf {
    paths::var_os("RITTOKU_TUNE_DIR").map(PathBuf::from).unwrap_or_else(|| paths::local_dir().join("辞書チューニング"))
}
fn proposals_path() -> PathBuf {
    tune_dir().join("案.json")
}
fn backups_dir() -> PathBuf {
    tune_dir().join("控え")
}
/// ②並びの調整：`{"v":1,"works":{作品:{読み:{字: 1（上げる）| -1（下げる）}}}}`。この機械だけ（記録の決まった欄に無いので、ほかの機械へは運ばない）
fn priority_path() -> PathBuf {
    tune_dir().join("優先.json")
}
fn read_priority() -> Result<Value, String> {
    Ok(read_file_json(&priority_path())?.filter(Value::is_object).unwrap_or_else(|| json!({"v": 1, "works": {}})))
}
fn set_priority(work: &str, reading: &str, text: &str, v: i64) -> Result<(), String> {
    let mut p = read_priority()?;
    if !p["works"].is_object() {
        p["works"] = json!({});
    }
    let works = p["works"].as_object_mut().unwrap();
    let w = works.entry(work.to_string()).or_insert_with(|| json!({}));
    let r = w.as_object_mut().ok_or("優先.json の形が違う")?.entry(reading.to_string()).or_insert_with(|| json!({}));
    let r = r.as_object_mut().ok_or("優先.json の形が違う")?;
    if v == 0 {
        r.remove(text);
    } else {
        r.insert(text.to_string(), json!(v));
    }
    // 空になった読み・作品は消す
    if let Some(Value::Object(wm)) = works.get_mut(work) {
        wm.retain(|_, x| x.as_object().is_some_and(|o| !o.is_empty()));
        if wm.is_empty() {
            works.remove(work);
        }
    }
    write_atomic(&priority_path(), &p.to_string())
}

/// エンジンが並べるときに読む：（上げる字, 下げる字）。ファイルの時刻が変わったときだけ読み直す
pub fn priorities(work: &str, reading: &str) -> (Vec<String>, Vec<String>) {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(PathBuf, Option<std::time::SystemTime>, Value)>> = Mutex::new(None);
    let p = priority_path();
    let stamp = fs::metadata(&p).and_then(|m| m.modified()).ok();
    let mut c = CACHE.lock().unwrap();
    let fresh = matches!(&*c, Some((q, t, _)) if *q == p && *t == stamp);
    if !fresh {
        let v = if stamp.is_some() { read_priority().unwrap_or(json!({})) } else { json!({}) };
        *c = Some((p, stamp, v));
    }
    let v = &c.as_ref().unwrap().2;
    let (mut up, mut down) = (vec![], vec![]);
    for (s, n) in v["works"][work][reading].as_object().into_iter().flatten() {
        match n.as_i64() {
            Some(1) => up.push(s.clone()),
            Some(-1) => down.push(s.clone()),
            _ => {}
        }
    }
    (up, down)
}
/// 殻（Setsuna の設定のアプリ）の利用者辞書（読み<TAB>語<TAB>品詞<TAB>コメント。品詞「抑制単語」が表示しない候補）
pub fn user_dict_path() -> PathBuf {
    if let Some(p) = paths::var_os("RITTOKU_USER_DICT") {
        return PathBuf::from(p);
    }
    paths::roaming_dir().join("user_dictionary.txt")
}
const SUPPRESS: &str = "抑制単語";
/// 殻の、Ctrl+Delete で隠した候補（`hidden.jsonl`。1行に `{"reading","surface"}`、`"show": true` の行で戻す。殻の hidden.rs）
pub fn hidden_path() -> PathBuf {
    if let Some(p) = paths::var_os("RITTOKU_HIDDEN") {
        return PathBuf::from(p);
    }
    paths::roaming_dir().join("hidden.jsonl")
}
/// いま隠している（読み, 字）
fn hidden_pairs() -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    for l in fs::read_to_string(hidden_path()).unwrap_or_default().lines() {
        let Ok(x) = serde_json::from_str::<Value>(l) else { continue };
        let (Some(r), Some(s)) = (x["reading"].as_str(), x["surface"].as_str()) else { continue };
        let p = (r.to_string(), s.to_string());
        if x["show"] == true {
            v.retain(|q| *q != p);
        } else if !v.contains(&p) {
            v.push(p);
        }
    }
    v
}

fn is_hira(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| ('ぁ'..='ゖ').contains(&c) || c == 'ー' || c == 'ゝ' || c == 'ゞ')
}
fn has_kanji(s: &str) -> bool {
    s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c) || ('\u{3400}'..='\u{4dbf}').contains(&c) || c == '々')
}

/// JSON のファイル：無ければ Ok(None)、読めなければ Err（壊れている）
fn read_file_json(p: &Path) -> Result<Option<Value>, String> {
    match fs::read(p) {
        Err(_) => Ok(None),
        Ok(b) => serde_json::from_slice::<Value>(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b))
            .map(Some)
            .map_err(|_| format!("壊れている（JSON として読めない）：{}", p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default())),
    }
}

/// 作品の登録した語（自分の機械のファイルに、ほかの機械の出来事を当てたもの）。壊れていれば Err
fn words_of(work: &str) -> Result<Vec<(String, String)>, String> {
    match read_file_json(&data::words_path(work))? {
        None | Some(Value::Object(_)) => Ok(data::user_words(work)),
        Some(_) => Err("壊れている（登録した語の形でない）".into()),
    }
}
/// 作品の学習（自分の機械のファイル）
fn learn_of(work: &str) -> Result<Map<String, Value>, String> {
    let p = paths::learn_dir().join(format!("{}.json", data::safe_name(work)));
    match read_file_json(&p)? {
        None => Ok(Map::new()),
        Some(Value::Object(o)) => Ok(o),
        Some(_) => Err("壊れている（学習の形でない）".into()),
    }
}
fn json_names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".json").map(String::from))
        .filter(|n| !n.ends_with(".json"))
        .collect();
    v.sort();
    v
}
/// 登録した語のある作品
fn word_works() -> Vec<String> {
    json_names(&paths::words_dir())
}
/// 学習のある作品・アプリ（学習のフォルダーの、作品の学習でないファイルは除く）
/// 鍵や URL・パスワードを告げる語のような字（フロントエンドと同じ privacy の決まり）。どの答えにも出さない
fn secret(s: &str) -> bool {
    crate::privacy::is_sensitive(s)
}
/// 答えの項目から、鍵や URL のような字を含むものを外す（字・読み・直前の語・コメント・作品の鍵のどれか）
fn clean(items: &mut Vec<Value>) {
    items.retain(|i| !["text", "reading", "prev", "comment", "work", "title"].iter().any(|k| i[*k].as_str().is_some_and(secret)));
}
/// `{字: 数}` の形から、鍵や URL のような字を外す
fn clean_map(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.into_iter().filter(|(k, _)| !secret(k)).collect()),
        x => x,
    }
}
fn learn_works() -> Vec<String> {
    json_names(&paths::learn_dir())
        .into_iter()
        .filter(|n| !matches!(n.as_str(), "もしかして_断り" | "作品の番号" | "殻の取り込み" | "文章から覚えた"))
        .collect()
}

/// 作品の鍵をそろえる：「共通」は空、統合の作品の題・フォルダーの名前は番号（workUid）へ、古い名前は番号へ（`学習\作品の番号.json`）。
/// エンジンは番号で学習・登録した語・優先を引くので、題で来た案もそこへ当たるように
pub fn resolve_work(work: &str) -> String {
    let w = work.trim();
    if w == COMMON {
        return String::new();
    }
    let p = pick::state_dir().join("integration-works.json");
    if let Ok(Some(v)) = read_file_json(&p) {
        for x in v["works"].as_array().into_iter().flatten() {
            let uid = x["workUid"].as_str().unwrap_or("");
            let dir_name = x["workDir"].as_str().and_then(|d| Path::new(d).file_name().map(|f| f.to_string_lossy().to_string()));
            if !uid.is_empty() && (x["title"] == w || dir_name.as_deref() == Some(w)) {
                return uid.to_string();
            }
        }
    }
    data::uid_aliases().get(w).cloned().unwrap_or_else(|| w.to_string())
}

/// エンジンに作品の手がかり（作品辞書・フォルダー）を渡す（本物の IME と同じく、統合の作品辞書とよく使う語も効くように）
fn give_src(core: &mut crate::convert::Core, work: &str) {
    let p = pick::state_dir().join("integration-works.json");
    let Ok(Some(v)) = read_file_json(&p) else { return };
    if let Some(x) = v["works"].as_array().into_iter().flatten().find(|x| x["workUid"] == work) {
        let s = |k: &str| x[k].as_str().unwrap_or("").to_string();
        let path = |k: &str| x[k].as_str().filter(|d| !d.is_empty()).map(PathBuf::from);
        core.set_src(work, pick::WorkRef { uid: s("workUid"), title: s("title"), dir: path("workDir"), dict: path("dictionary"), hash: s("dictionaryHash") });
    }
}

/// 作品のフォルダー（統合の作品の一覧の workDir）
fn work_dir(work: &str) -> Option<PathBuf> {
    let p = pick::state_dir().join("integration-works.json");
    let Ok(Some(v)) = read_file_json(&p) else { return None };
    v["works"].as_array()?.iter().find(|w| w["workUid"] == work || w["title"] == work)?["workDir"].as_str().filter(|s| !s.is_empty()).map(PathBuf::from)
}

/// 作品の本文（作品の直下の .txt の【本文…】の後ろ。「 - 」で始まる写しは除く。番号の順）。段階0a の測りと同じ読み方
fn manuscript(dir: &Path) -> Vec<String> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "txt") && !p.file_name().is_some_and(|f| f.to_string_lossy().starts_with(" - ")))
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|p| fs::read_to_string(p).ok())
        .map(|raw| {
            let raw = raw.replace("\r\n", "\n");
            match raw.find("【本文") {
                Some(i) => raw[i..].split_once('\n').map(|(_, b)| b.to_string()).unwrap_or_default(),
                None => raw,
            }
        })
        .collect()
}

fn is_seg_char(c: char) -> bool {
    ('ぁ'..='ゖ').contains(&c) || ('ァ'..='ヺ').contains(&c) || c == 'ー' || has_kanji(&c.to_string()) || c == '〆' || c == 'ヶ'
}

/// 本文を、変換の区切り（字・読み・前の40字）と語（字・読み）にする。区切りは、かな・漢字・カタカナの続く語の並び（記号で切る）
fn segments_and_words(bodies: &[String], analyze: &dyn Fn(&str) -> Vec<crate::Word>) -> (Vec<(String, String, String)>, Vec<(String, String)>) {
    let (mut segs, mut words) = (vec![], vec![]);
    let tail = |s: &str, n: usize| -> String {
        let c: Vec<char> = s.chars().collect();
        c[c.len().saturating_sub(n)..].iter().collect()
    };
    for body in bodies {
        let known = crate::textlearn::ruby_pairs(body);
        let mut before = String::new();
        for line in body.lines() {
            let ws = crate::textlearn::words_of_line_with(line, analyze, &known);
            // seg：（字, 読み, 読みがそろっているか, 区切りの前の字）
            let mut seg: Option<(String, String, bool, String)> = None;
            let mut done = String::new();
            let mut close = |seg: &mut Option<(String, String, bool, String)>| {
                if let Some((t, r, ok, ctx)) = seg.take() {
                    if ok && is_hira(&r) && r.chars().count() <= 100 {
                        segs.push((t, r, tail(&ctx, 40)));
                    }
                }
            };
            for w in &ws {
                if !w.s.is_empty() && w.s.chars().all(is_seg_char) {
                    let e = seg.get_or_insert_with(|| (String::new(), String::new(), true, format!("{before}{done}")));
                    e.0.push_str(&w.s);
                    e.1.push_str(&w.r);
                    e.2 &= is_hira(&w.r);
                    // 拾う語は、漢字かカタカナだけの語（かなで終わる語の切れ端〔読ん・訪ね〕は登録する語ではない）
                    let kata = |c: char| ('ァ'..='ヺ').contains(&c) || c == 'ー';
                    let solid = w.s.chars().all(|c| kata(c) || has_kanji(&c.to_string()) || c == '〆' || c == 'ヶ');
                    if solid && w.s.chars().count() >= 2 && is_hira(&w.r) {
                        words.push((w.s.clone(), w.r.clone()));
                    }
                } else {
                    close(&mut seg);
                }
                done.push_str(&w.s);
            }
            close(&mut seg);
            before = tail(&format!("{before}{line}\n"), 200);
        }
    }
    (segs, words)
}

fn convert_top(core: &mut crate::convert::Core, work: &str, reading: &str, context: &str) -> Vec<String> {
    let q: crate::convert::ConvertReq = serde_json::from_value(json!({"reading": reading, "context": context, "work": work, "typo": false})).unwrap_or_default();
    core.convert(&q).map(|o| o.cands.into_iter().map(|c| c.text).collect()).unwrap_or_default()
}

/// dict_scan（③）：原稿にあって、エンジンで1番目に出ない語（読み・字・数だけ。文は返さない）
fn scan(args: &Value, core: &mut crate::convert::Core) -> Result<Value, String> {
    let work = &resolve_work(args["work"].as_str().filter(|w| !w.is_empty()).ok_or("work（作品）を指してください")?);
    give_src(core, work);
    let dir = work_dir(work).ok_or("作品のフォルダーが分からない（統合の作品の一覧に無い）")?;
    let min = args["min_count"].as_u64().unwrap_or(3) as usize;
    let limit = args["limit"].as_u64().map(|n| n as usize).unwrap_or(100).min(300);
    let bodies = manuscript(&dir);
    if bodies.is_empty() {
        return Err("作品のフォルダーに本文の .txt が無い".into());
    }
    let an = |s: &str| core.base.analyze(s);
    let (_, ws) = segments_and_words(&bodies, &an);
    let mut counts: Vec<((String, String), usize)> = vec![];
    for w in ws {
        match counts.iter_mut().find(|(k, _)| *k == w) {
            Some(e) => e.1 += 1,
            None => counts.push((w, 1)),
        }
    }
    let dict = dict_of(work);
    let reg = words_of(work)?;
    counts.retain(|((s, r), n)| *n >= min && !dict.iter().any(|(ds, _, _)| ds == s) && !reg.iter().any(|(rs, rr)| rs == s && rr == r));
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    let mut items = vec![];
    for ((s, r), n) in counts.into_iter().take(limit * 3) {
        if items.len() >= limit {
            break;
        }
        let cands = convert_top(core, work, &r, "");
        let rank = cands.iter().position(|c| *c == s);
        if rank != Some(0) {
            items.push(json!({"text": s, "reading": r, "count": n, "rank": rank.map(|i| i + 1)}));
        }
    }
    clean(&mut items);
    Ok(json!({"work": work, "total": items.len(), "items": items, "note": "rank は、その読みで変換したときの候補の何番目か（null は候補に無い）。統合の作品の固有名詞は、統合の設定資料に足すのが先"}))
}

fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &dst.join(e.file_name()))?;
        } else {
            fs::copy(&p, dst.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// 本文の区切りの1位の当たり（区切りの数, 当たった数）
fn hit_rate(core: &mut crate::convert::Core, work: &str, segs: &[(String, String, String)]) -> (usize, usize) {
    let mut hit = 0;
    for (t, r, c) in segs {
        if convert_top(core, work, r, c).first() == Some(t) {
            hit += 1;
        }
    }
    (segs.len(), hit)
}

/// dict_measure（④）：本文の区切りの1位の当たりを、いまと、案を当てたつもりの写しで数える。本物の置き場は変えない
fn measure(args: &Value, core: &mut crate::convert::Core) -> Result<Value, String> {
    let work = &resolve_work(args["work"].as_str().filter(|w| !w.is_empty()).ok_or("work（作品）を指してください")?);
    give_src(core, work);
    let dir = work_dir(work).ok_or("作品のフォルダーが分からない（統合の作品の一覧に無い）")?;
    let max = args["segments"].as_u64().map(|n| n as usize).unwrap_or(300).clamp(10, 2000);
    let bodies = manuscript(&dir);
    let an = |s: &str| core.base.analyze(s);
    let (segs, _) = segments_and_words(&bodies, &an);
    // 漢字かカタカナを含む区切りを、本文の全体から均して選ぶ
    let pool: Vec<(String, String, String)> = segs.into_iter().filter(|(t, _, _)| has_kanji(t) || t.chars().any(|c| ('ァ'..='ヺ').contains(&c))).collect();
    if pool.is_empty() {
        return Err("測れる区切りが無い".into());
    }
    let step = (pool.len() as f64 / max as f64).max(1.0);
    let pick: Vec<(String, String, String)> = (0..max.min(pool.len())).map(|i| pool[((i as f64) * step) as usize].clone()).collect();
    let (n, before) = hit_rate(core, work, &pick);
    let mut out = json!({"work": work, "segments": n, "before": before, "before_rate": before as f64 / n as f64});
    if let Some(id) = args["proposal"].as_str().filter(|s| !s.is_empty()) {
        let p = read_proposals()?.into_iter().find(|p| p["id"] == id).ok_or(format!("案が無い：{id}"))?;
        let changes: Vec<Value> = p["changes"].as_array().cloned().unwrap_or_default().iter().map(check_change).collect::<Result<_, _>>()?;
        // 仮の置き場へ写して、そこへ当てる（試しの身なり：本物の学習・登録した語・記録・優先には書かない）
        let sim = std::env::temp_dir().join(format!("rittoku-measure-{}-{}", std::process::id(), chrono::Local::now().format("%H%M%S%3f")));
        // 新しい名前（RITTOKU_*）が先に効くので、両方の名前を替える
        let keys = ["NOVEL_IME_WORDS", "RITTOKU_WORDS", "NOVEL_IME_LEARN", "RITTOKU_LEARN", "RITTOKU_TUNE_DIR", "RITTOKU_HIDDEN", "NOVEL_IME_REQLOG", "RITTOKU_REQLOG", "RITTOKU_TRIAL"];
        let saved: Vec<Option<std::ffi::OsString>> = keys.iter().map(std::env::var_os).collect();
        let (wd, ld, td) = (paths::words_dir(), paths::learn_dir(), tune_dir());
        let r = (|| -> Result<Value, String> {
            copy_dir(&wd, &sim.join("単語")).map_err(|e| e.to_string())?;
            copy_dir(&ld, &sim.join("学習")).map_err(|e| e.to_string())?;
            copy_into(&td.join("優先.json"), &sim.join("チューニング").join("優先.json"))?;
            for (k, v) in [
                ("NOVEL_IME_WORDS", sim.join("単語")),
                ("RITTOKU_WORDS", sim.join("単語")),
                ("NOVEL_IME_LEARN", sim.join("学習")),
                ("RITTOKU_LEARN", sim.join("学習")),
                ("RITTOKU_TUNE_DIR", sim.join("チューニング")),
                ("RITTOKU_HIDDEN", sim.join("hidden.jsonl")),
                ("NOVEL_IME_REQLOG", sim.join("頼みの記録.tsv")),
                ("RITTOKU_REQLOG", sim.join("頼みの記録.tsv")),
                ("RITTOKU_TRIAL", PathBuf::from("1")),
            ] {
                std::env::set_var(k, v);
            }
            // 替わったかを確かめる：どれか1つでも仮の置き場の下でなければ、当てずにやめる（本物へ書かない）
            for (what, got) in [("登録した語", paths::words_dir()), ("学習", paths::learn_dir()), ("チューニング", tune_dir()), ("隠した候補", hidden_path())] {
                if !got.starts_with(&sim) {
                    return Err(format!("測る置き場へ替えられなかった（{what}：{}）。当てずにやめました", got.display()));
                }
            }
            let mut skipped = 0;
            let mut effects = vec![];
            for c in &changes {
                match c["op"].as_str().unwrap_or("") {
                    "hide" | "unhide" => skipped += 1,
                    _ => do_change(c, &mut effects)?,
                }
            }
            let (_, after) = hit_rate(core, work, &pick);
            Ok(json!({"after": after, "skipped": skipped}))
        })();
        for (k, v) in keys.iter().zip(saved) {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
        let _ = fs::remove_dir_all(&sim);
        let r = r?;
        out["proposal"] = json!(id);
        out["after"] = r["after"].clone();
        out["after_rate"] = json!(r["after"].as_u64().unwrap_or(0) as f64 / n as f64);
        out["skipped_changes"] = r["skipped"].clone();
    }
    out["note"] = json!("1位の当たり＝本文の区切りを変換して、1位が本文の字と同じだった数。表示しない候補（hide）は候補の窓の側なので測りに入らない");
    Ok(out)
}

/// 設定のアプリの口（`dict-measure <案>`）：案の作品で、当てる前と当てたつもりの当たり
pub fn measure_proposal(id: &str, core: &mut crate::convert::Core) -> Result<Value, String> {
    let p = read_proposals()?.into_iter().find(|p| p["id"] == id).ok_or(format!("案が無い：{id}"))?;
    let work = p["changes"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|c| c["work"].as_str().filter(|w| !w.is_empty()).map(String::from))
        .ok_or("この案には作品が無い（表示しない候補だけの案は測れない）")?;
    measure(&json!({"work": work, "proposal": id}), core)
}

/// 統合の作品の一覧（作品の番号・題・作品辞書の置き場）
fn integration_works() -> Vec<(String, String, Option<PathBuf>)> {
    let p = pick::state_dir().join("integration-works.json");
    let Ok(Some(v)) = read_file_json(&p) else { return vec![] };
    v["works"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| {
            let uid = w["workUid"].as_str()?.to_string();
            Some((uid, w["title"].as_str().unwrap_or("").to_string(), w["dictionary"].as_str().filter(|s| !s.is_empty()).map(PathBuf::from)))
        })
        .collect()
}
/// 作品辞書（統合が書き出す。読むだけ）：（字, 読み, よく使う語か）
fn dict_of(work: &str) -> Vec<(String, String, bool)> {
    let Some(p) = integration_works().into_iter().find(|(u, t, _)| u == work || t == work).and_then(|(_, _, d)| d) else { return vec![] };
    let mut out: Vec<(String, String, bool)> = data::dict_terms(&p).map(|(t, _)| t).unwrap_or_default().into_iter().map(|(s, r)| (s, r, false)).collect();
    out.extend(data::dict_frequent(&p).into_iter().map(|(s, r)| (s, r, true)));
    out
}

/// 利用者辞書の行（読み, 語, 品詞, コメント）
fn user_dict() -> Vec<(String, String, String, String)> {
    fs::read_to_string(user_dict_path())
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let c: Vec<&str> = l.trim_end_matches('\r').split('\t').collect();
            (c.len() >= 2).then(|| (c[0].to_string(), c[1].to_string(), c.get(2).unwrap_or(&"").to_string(), c.get(3).unwrap_or(&"").to_string()))
        })
        .collect()
}

fn matches_q(q: &str, a: &str, b: &str) -> bool {
    q.is_empty() || a.contains(q) || b.contains(q)
}

/// dict_list
fn list(args: &Value) -> Result<Value, String> {
    let kind = args["kind"].as_str().unwrap_or("words");
    let q = args["query"].as_str().unwrap_or("");
    let limit = args["limit"].as_u64().map(|n| n as usize).unwrap_or(200).min(LIST_MAX);
    let work_key = args["work"].as_str().filter(|w| !w.is_empty()).map(resolve_work);
    let work = work_key.as_deref();
    let mut items: Vec<Value> = vec![];
    match kind {
        "works" => {
            let mut names: Vec<String> = word_works();
            names.extend(learn_works());
            names.extend(integration_works().into_iter().map(|(u, _, _)| u));
            names.sort();
            names.dedup();
            for n in names {
                let title = integration_works().into_iter().find(|(u, _, _)| *u == n).map(|(_, t, _)| t).unwrap_or_default();
                items.push(json!({"work": n, "title": title}));
            }
        }
        "words" => {
            for w in work.map(|w| vec![w.to_string()]).unwrap_or_else(word_works) {
                for (s, r) in words_of(&w)? {
                    if matches_q(q, &s, &r) {
                        items.push(json!({"work": w, "text": s, "reading": r}));
                    }
                }
            }
        }
        "hidden" | "userdict" => {
            if kind == "hidden" {
                for (r, s) in hidden_pairs() {
                    if matches_q(q, &s, &r) {
                        items.push(json!({"text": s, "reading": r, "from": "隠した候補"}));
                    }
                }
            }
            for (r, s, pos, c) in user_dict() {
                if (pos == SUPPRESS) == (kind == "hidden") && matches_q(q, &s, &r) {
                    items.push(json!({"text": s, "reading": r, "pos": pos, "comment": c, "from": "利用者辞書"}));
                }
            }
        }
        "learn" => {
            for w in work.map(|w| vec![w.to_string()]).unwrap_or_else(learn_works) {
                let l = learn_of(&w)?;
                if let Some(Value::Object(m)) = l.get("words") {
                    for (k, g) in m {
                        let (prev, r) = k.split_once('|').unwrap_or(("", k));
                        for (s, n) in g.as_object().into_iter().flatten() {
                            if matches_q(q, s, r) {
                                items.push(json!({"work": w, "prev": prev, "reading": r, "text": s, "count": n}));
                            }
                        }
                    }
                }
            }
        }
        "dict" => {
            let w = work.ok_or("作品辞書は work（作品の番号か題）を指してください")?;
            for (s, r, freq) in dict_of(w) {
                if matches_q(q, &s, &r) {
                    items.push(json!({"work": w, "text": s, "reading": r, "frequent": freq}));
                }
            }
            clean(&mut items);
            let total = items.len();
            items.truncate(limit);
            return Ok(json!({"kind": kind, "readonly": true, "total": total, "items": items}));
        }
        _ => return Err(format!("知らない種類：{kind}（works・words・hidden・userdict・learn・dict）")),
    }
    clean(&mut items);
    let total = items.len();
    items.truncate(limit);
    Ok(json!({"kind": kind, "total": total, "items": items}))
}

/// 学習で確定した書き方（作品の whole と words の全部）の集まり
fn learned_texts(work: &str) -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    if let Ok(l) = learn_of(work) {
        for key in ["whole", "words"] {
            for (_, g) in l.get(key).and_then(Value::as_object).into_iter().flatten() {
                for (s, n) in g.as_object().into_iter().flatten() {
                    if n.as_f64().unwrap_or(0.0) > 0.0 {
                        set.insert(s.clone());
                    }
                }
            }
        }
    }
    set
}

/// dict_review：気になる語を理由つきで
fn review(args: &Value) -> Result<Value, String> {
    let works = args["work"].as_str().filter(|w| !w.is_empty()).map(|w| vec![resolve_work(w)]).unwrap_or_else(word_works);
    let mut items: Vec<Value> = vec![];
    let mut push = |kind: &str, work: &str, s: &str, r: &str, why: String| items.push(json!({"kind": kind, "work": work, "text": s, "reading": r, "why": why}));
    for w in &works {
        let ws = words_of(w)?;
        let dict = dict_of(w);
        let learned = learned_texts(w);
        for (s, r) in &ws {
            if dict.iter().any(|(ds, dr, _)| ds == s && dr == r) {
                push("重なり", w, s, r, "作品辞書にも同じ字と読みがある".into());
            }
            let others: Vec<&String> = ws.iter().filter(|(s2, r2)| r2 == r && s2 != s).map(|(s2, _)| s2).collect();
            if !others.is_empty() {
                push("表記ゆれ", w, s, r, format!("同じ読みで別の字も登録している（{}）", others.iter().map(|x| x.as_str()).collect::<Vec<_>>().join("・")));
            }
            let (sc, rc) = (s.chars().count(), r.chars().count());
            if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
                push("誤登録らしい", w, s, r, "字に空白か制御文字がある".into());
            } else if !is_hira(r) {
                push("誤登録らしい", w, s, r, "読みがひらがなでない".into());
            } else if has_kanji(s) && rc * 2 < sc {
                push("誤登録らしい", w, s, r, "読みが字に比べて短すぎる".into());
            } else if !has_kanji(s) && crate::hira(s) == *r {
                push("誤登録らしい", w, s, r, "字が読みと同じ（かなのまま。登録しなくても出る）".into());
            }
            if !learned.contains(s) {
                push("使われていない", w, s, r, "この作品の学習に、この字で確定した回数が無い".into());
            }
        }
    }
    clean(&mut items);
    Ok(json!({"total": items.len(), "items": items}))
}

/// 案の1つの変更を確かめる。直したあとの形を返す
/// ⑤ 学習の傾向：
/// 作品・アプリごとの学習（読み → 確定した字と回数）を見比べ、
///   shared：2つ以上の所で同じ字を選んだ読み（ほかの所へも上げる案の材料）
///   strong：1つの作品で `min_count` 回以上選び、ほかの作品にはその読みの学習が無いもの（兄弟の作品へ写す案の材料）
/// を返す。targets は、その読みをまだ学んでいない所（案の raise を当てる先）。違う字を選んでいる所は conflicts に分け、targets に入れない。読むだけ
fn learn_trends(args: &Value) -> Result<Value, String> {
    let min = args["min_count"].as_i64().unwrap_or(3).max(1);
    let limit = args["limit"].as_u64().unwrap_or(100).min(LIST_MAX as u64) as usize;
    let titles: std::collections::HashMap<String, String> = integration_works().into_iter().map(|(u, t, _)| (u, t)).collect();
    let name = |k: &str| if k == data::safe_name("") { COMMON.to_string() } else { k.to_string() };
    // 鍵 → 読み → （いちばん多い字, 回数）
    let mut by: Vec<(String, std::collections::HashMap<String, (String, i64)>)> = vec![];
    for k in learn_works() {
        let Ok(l) = learn_of(&k) else { continue };
        let mut m = std::collections::HashMap::new();
        for (r, g) in l.get("whole").and_then(Value::as_object).into_iter().flatten() {
            let top = g.as_object().into_iter().flatten().filter_map(|(s, n)| n.as_i64().map(|n| (s.clone(), n))).filter(|(s, _)| !secret(s)).max_by_key(|(_, n)| *n);
            if let Some(t) = top.filter(|_| !secret(r)) {
                m.insert(r.clone(), t);
            }
        }
        by.push((name(&k), m));
    }
    let is_work = |k: &str| k != COMMON && !k.starts_with("app-");
    let label = |k: &str| json!({"key": k, "title": titles.get(k).cloned().unwrap_or_default()});
    let mut readings: Vec<&String> = by.iter().flat_map(|(_, m)| m.keys()).collect();
    readings.sort();
    readings.dedup();
    let (mut shared, mut strong) = (vec![], vec![]);
    for r in readings {
        let had: Vec<(&String, &(String, i64))> = by.iter().filter_map(|(k, m)| m.get(r).map(|t| (k, t))).collect();
        let mut texts: Vec<&String> = had.iter().map(|(_, (t, _))| t).collect();
        texts.sort();
        texts.dedup();
        for t in texts {
            let at: Vec<Value> = had.iter().filter(|(_, (x, _))| x == t).map(|(k, (_, n))| json!({"key": k, "title": titles.get(*k).cloned().unwrap_or_default(), "count": n})).collect();
            let conflicts: Vec<Value> = had.iter().filter(|(_, (x, _))| x != t).map(|(k, (x, n))| json!({"key": k, "text": x, "count": n})).collect();
            let free: Vec<&String> = by.iter().map(|(k, _)| k).filter(|k| !had.iter().any(|(h, _)| h == k)).collect();
            let total: i64 = had.iter().filter(|(_, (x, _))| x == t).map(|(_, (_, n))| n).sum();
            if at.len() >= 2 {
                shared.push(json!({"reading": r, "text": t, "count": total, "chosen_at": at, "conflicts": conflicts, "targets": free.iter().map(|k| label(k)).collect::<Vec<_>>()}));
            } else if at.len() == 1 && total >= min && had.iter().any(|(k, (x, _))| x == t && is_work(k)) {
                let targets: Vec<Value> = free.iter().filter(|k| is_work(k)).map(|k| label(k)).collect();
                if !targets.is_empty() {
                    strong.push(json!({"reading": r, "text": t, "count": total, "chosen_at": at, "conflicts": conflicts, "targets": targets}));
                }
            }
        }
    }
    let key = |v: &Value| std::cmp::Reverse(v["count"].as_i64().unwrap_or(0));
    shared.sort_by_key(key);
    strong.sort_by_key(key);
    shared.truncate(limit);
    strong.truncate(limit);
    clean(&mut shared);
    clean(&mut strong);
    Ok(json!({"places": by.iter().map(|(k, m)| json!({"key": k, "title": titles.get(k).cloned().unwrap_or_default(), "readings": m.len()})).collect::<Vec<_>>(),
              "shared": shared, "strong": strong,
              "how": "ほかの所へ反映するときは dict_propose に op raise（work に targets の key、text・reading）を置く。作者が1件ずつ認めたものだけが当たる"}))
}

fn check_change(c: &Value) -> Result<Value, String> {
    let op = c["op"].as_str().unwrap_or("");
    let s = |k: &str| c[k].as_str().unwrap_or("").trim().to_string();
    let (work, text, reading) = (if c["work"].is_string() { resolve_work(&s("work")) } else { String::new() }, s("text"), crate::hira(&s("reading")));
    let need_work = || -> Result<(), String> {
        if work.is_empty() {
            return Err("work（作品）がない".into());
        }
        words_of(&work).map(|_| ()).map_err(|e| format!("{work}：{e}。壊れた辞書への案は受けません"))
    };
    let need = |t: &str, r: &str| -> Result<(), String> {
        if t.is_empty() || t.chars().any(|ch| ch.is_control()) {
            return Err("text（字）が空か、制御文字がある".into());
        }
        if !is_hira(r) {
            return Err(format!("reading（読み）がひらがなでない：{r}"));
        }
        Ok(())
    };
    match op {
        "word_add" | "word_remove" => {
            need_work()?;
            need(&text, &reading)?;
            Ok(json!({"op": op, "work": work, "text": text, "reading": reading}))
        }
        "word_fix" => {
            need_work()?;
            need(&text, &reading)?;
            let (tt, tr) = (s("to_text"), crate::hira(&s("to_reading")));
            need(&tt, &tr)?;
            Ok(json!({"op": op, "work": work, "text": text, "reading": reading, "to_text": tt, "to_reading": tr}))
        }
        "hide" | "unhide" => {
            need(&text, &reading)?;
            Ok(json!({"op": op, "text": text, "reading": reading}))
        }
        "raise" | "lower" | "unprioritize" => {
            if !c["work"].as_str().is_some_and(|w| !w.trim().is_empty()) {
                return Err("work（作品。作品を決めない並びは「共通」）がない".into());
            }
            need(&text, &reading)?;
            read_priority().map_err(|e| format!("優先の置き場：{e}"))?;
            // 「共通」は resolve_work で空（作品の決まらないときの鍵）になっている
            Ok(json!({"op": op, "work": work, "text": text, "reading": reading}))
        }
        _ => Err(format!("知らない操作：{op}（word_add・word_remove・word_fix・hide・unhide・raise・lower・unprioritize）")),
    }
}

fn read_proposals() -> Result<Vec<Value>, String> {
    match read_file_json(&proposals_path())? {
        None => Ok(vec![]),
        Some(Value::Array(a)) => Ok(a),
        Some(_) => Err("案のファイルが壊れている".into()),
    }
}
fn write_atomic(p: &Path, s: &str) -> Result<(), String> {
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let tmp = p.with_extension("tmp");
    fs::write(&tmp, s).map_err(|e| e.to_string())?;
    fs::rename(&tmp, p).map_err(|e| e.to_string())
}
fn write_proposals(v: &[Value]) -> Result<(), String> {
    write_atomic(&proposals_path(), &serde_json::to_string_pretty(&Value::Array(v.to_vec())).map_err(|e| e.to_string())?)
}

/// dict_propose：案を置くだけ（辞書は変えない）
fn propose(args: &Value, client: &str) -> Result<Value, String> {
    let reason = args["reason"].as_str().unwrap_or("").trim().to_string();
    let changes = args["changes"].as_array().filter(|a| !a.is_empty()).ok_or("changes（変更の並び）がない")?;
    if changes.len() > 50 {
        return Err("1つの案の変更は50まで".into());
    }
    let checked: Vec<Value> = changes.iter().map(check_change).collect::<Result<_, _>>()?;
    let mut all = read_proposals()?;
    let now = chrono::Local::now();
    let id = format!("p{}-{}", now.format("%Y%m%d%H%M%S"), all.len() + 1);
    all.push(json!({"id": id, "at": now.to_rfc3339(), "client": client, "reason": reason, "changes": checked, "status": "待ち"}));
    write_proposals(&all)?;
    Ok(json!({"id": id, "status": "待ち", "changes": checked.len(), "note": "案を置きました。辞書は変えていません。作者が設定のアプリで認めたときだけ当たります"}))
}

/// dict_order：読みごとの、優先度・学習の回数・登録した語・作品辞書の語
fn order(args: &Value) -> Result<Value, String> {
    let work = &resolve_work(args["work"].as_str().filter(|w| !w.is_empty()).ok_or("work（作品。作品を決めない並びは「共通」）を指してください")?);
    let reading = crate::hira(args["reading"].as_str().unwrap_or("").trim());
    if !is_hira(&reading) {
        return Err("reading（読み）はひらがなで".into());
    }
    let pr = read_priority()?;
    let l = learn_of(work)?;
    let words: Vec<String> = words_of(work)?.into_iter().filter(|(_, r)| *r == reading).map(|(s, _)| s).collect();
    let dict: Vec<String> = dict_of(work).into_iter().filter(|(_, r, _)| *r == reading).map(|(s, _, _)| s).collect();
    Ok(json!({
        "work": work, "reading": reading,
        "priority": clean_map(pr["works"][work][&reading].clone()),
        "learned": clean_map(l.get("whole").and_then(|w| w.get(&reading)).cloned().unwrap_or(json!({}))),
        "words": words.into_iter().filter(|w| !secret(w)).collect::<Vec<_>>(), "dict": dict.into_iter().filter(|w| !secret(w)).collect::<Vec<_>>(),
        "note": "priority：1 は上げる（学習があれば2番目、無ければ1番目）、-1 は下げる（1ページ目の終わり、9番目へ。消えはしない）。learned は作者がこの読みで確定した字と回数（学習が先に効く）",
    }))
}

fn proposals(args: &Value) -> Result<Value, String> {
    let all = read_proposals()?;
    let status = args["status"].as_str().filter(|s| !s.is_empty());
    let items: Vec<Value> = all.into_iter().filter(|p| status.is_none_or(|s| p["status"] == s)).collect();
    Ok(json!({"total": items.len(), "items": items}))
}

// ---- 当てる（核の命令。設定のアプリが、作者が認めたときに呼ぶ） ----

fn copy_into(src: &Path, dst: &Path) -> Result<(), String> {
    if src.is_file() {
        if let Some(d) = dst.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        fs::copy(src, dst).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 案の変更が触るファイルの写しを、控えに置く。戻り：控えのフォルダー
fn backup(changes: &[Value], id: &str) -> Result<PathBuf, String> {
    let dir = backups_dir().join(format!("{}_{id}", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut works: Vec<String> = changes.iter().filter_map(|c| c["work"].as_str().map(String::from)).collect();
    works.sort();
    works.dedup();
    let mut manifest = json!({"id": id, "words": [], "user_dict": false});
    for w in &works {
        let p = data::words_path(w);
        let name = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        copy_into(&p, &dir.join("単語").join(&name))?;
        manifest["words"].as_array_mut().unwrap().push(json!({"work": w, "file": name, "existed": p.is_file()}));
    }
    if changes.iter().any(|c| matches!(c["op"].as_str(), Some("hide" | "unhide"))) {
        let p = hidden_path();
        copy_into(&p, &dir.join("hidden.jsonl"))?;
        manifest["hidden"] = json!(true);
        manifest["hidden_existed"] = json!(p.is_file());
    }
    if changes.iter().any(|c| matches!(c["op"].as_str(), Some("raise" | "lower" | "unprioritize"))) {
        let p = priority_path();
        copy_into(&p, &dir.join("優先.json"))?;
        manifest["priority"] = json!(true);
        manifest["priority_existed"] = json!(p.is_file());
    }
    write_atomic(&dir.join("控え.json"), &manifest.to_string())?;
    Ok(dir)
}

/// 登録した語を、ある形にする（足す・外す）。記録にも出来事を書く（toggle_word）。戻り：変えたか
fn set_word(work: &str, text: &str, reading: &str, want: bool) -> Result<bool, String> {
    let has = words_of(work)?.iter().any(|(s, r)| s == text && r == reading);
    if has == want {
        return Ok(false);
    }
    data::toggle_word(work, text, reading).map_err(|e| e.to_string())?;
    Ok(true)
}

/// 隠した候補に足す・戻す（殻と同じく、1行足す）。戻り：変えたか
fn set_hidden(text: &str, reading: &str, want: bool) -> Result<bool, String> {
    use std::io::Write;
    let has = hidden_pairs().iter().any(|(r, s)| r == reading && s == text);
    if has == want {
        return Ok(false);
    }
    let p = hidden_path();
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let line = if want { json!({"reading": reading, "surface": text}) } else { json!({"reading": reading, "surface": text, "show": true}) };
    let mut f = fs::OpenOptions::new().create(true).append(true).open(&p).map_err(|e| e.to_string())?;
    writeln!(f, "{line}").map_err(|e| e.to_string())?;
    Ok(true)
}

/// 優先度のいまの値（0 は無し）
fn priority_of(work: &str, reading: &str, text: &str) -> Result<i64, String> {
    Ok(read_priority()?["works"][work][reading][text].as_i64().unwrap_or(0))
}

/// 案の1つの変更を当て、実際に変えたもの（effects）を足す。変えなかった（もうその形だった）ものは足さない
fn do_change(c: &Value, effects: &mut Vec<Value>) -> Result<(), String> {
    let s = |k: &str| c[k].as_str().unwrap_or("").to_string();
    let mut word = |w: String, t: String, r: String, to: bool, effects: &mut Vec<Value>| -> Result<(), String> {
        if set_word(&w, &t, &r, to)? {
            effects.push(json!({"kind": "word", "work": w, "text": t, "reading": r, "to": to}));
        }
        Ok(())
    };
    let mut prio = |v: i64, effects: &mut Vec<Value>| -> Result<(), String> {
        let prev = priority_of(&s("work"), &s("reading"), &s("text"))?;
        if prev != v {
            set_priority(&s("work"), &s("reading"), &s("text"), v)?;
            effects.push(json!({"kind": "priority", "work": s("work"), "text": s("text"), "reading": s("reading"), "prev": prev, "to": v}));
        }
        Ok(())
    };
    match c["op"].as_str().unwrap_or("") {
        "word_add" => word(s("work"), s("text"), s("reading"), true, effects)?,
        "word_remove" => word(s("work"), s("text"), s("reading"), false, effects)?,
        "word_fix" => {
            word(s("work"), s("text"), s("reading"), false, effects)?;
            word(s("work"), s("to_text"), s("to_reading"), true, effects)?;
        }
        "hide" | "unhide" => {
            let to = c["op"] == "hide";
            if set_hidden(&s("text"), &s("reading"), to)? {
                effects.push(json!({"kind": "hidden", "text": s("text"), "reading": s("reading"), "to": to}));
            }
        }
        "raise" => prio(1, effects)?,
        "lower" => prio(-1, effects)?,
        "unprioritize" => prio(0, effects)?,
        _ => {}
    }
    Ok(())
}

/// 変えたものを逆にする（新しいものから）。戻り：逆にした数
fn undo(effects: &[Value]) -> Result<usize, String> {
    let mut n = 0;
    for e in effects.iter().rev() {
        let s = |k: &str| e[k].as_str().unwrap_or("").to_string();
        let to = e["to"].as_bool();
        let changed = match e["kind"].as_str().unwrap_or("") {
            "word" => set_word(&s("work"), &s("text"), &s("reading"), !to.unwrap_or(true))?,
            "hidden" => set_hidden(&s("text"), &s("reading"), !to.unwrap_or(true))?,
            "priority" => {
                let prev = e["prev"].as_i64().unwrap_or(0);
                let now = priority_of(&s("work"), &s("reading"), &s("text"))?;
                // 当てたあとに別の案で変わっていれば、触らない（その案の分は残す）
                if now == e["to"].as_i64().unwrap_or(0) && now != prev {
                    set_priority(&s("work"), &s("reading"), &s("text"), prev)?;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        n += usize::from(changed);
    }
    Ok(n)
}

/// 案を当てる。当てる前に控えを置き、途中で失敗したら、それまでに変えた分を逆にして戻す。戻り：当てた変更の数と控え
pub fn apply(id: &str) -> Result<Value, String> {
    let mut all = read_proposals()?;
    let i = all.iter().position(|p| p["id"] == id).ok_or(format!("案が無い：{id}"))?;
    match all[i]["status"].as_str() {
        Some("待ち") => {}
        Some(s) => return Err(format!("この案は「{s}」なので当てない")),
        None => return Err("案の形が違う".into()),
    }
    let changes: Vec<Value> = all[i]["changes"].as_array().cloned().unwrap_or_default();
    // 当てる前に、もう一度確かめる（壊れた辞書・形の違う変更は当てない）
    let changes: Vec<Value> = changes.iter().map(check_change).collect::<Result<_, _>>()?;
    let dir = backup(&changes, id)?;
    let mut effects: Vec<Value> = vec![];
    let r = (|| -> Result<(), String> {
        for c in &changes {
            do_change(c, &mut effects)?;
        }
        // 当てたあとに確かめる：登録した語・優先は読めるか
        read_priority().map_err(|e| format!("当てたあとに優先.json が読めない：{e}"))?;
        for c in changes.iter().filter(|c| c["op"].as_str().is_some_and(|o| o.starts_with("word_"))) {
            if let Some(w) = c["work"].as_str() {
                words_of(w).map_err(|e| format!("当てたあとに {w} が読めない：{e}"))?;
            }
        }
        Ok(())
    })();
    if let Err(e) = r {
        let back = undo(&effects).map(|n| format!("変えた {n} 件を戻しました")).unwrap_or_else(|e2| format!("戻すのにも失敗：{e2}。控え {} を見てください", dir.display()));
        return Err(format!("当てられませんでした：{e}（{back}）"));
    }
    all[i]["status"] = json!("当てた");
    all[i]["applied_at"] = json!(chrono::Local::now().to_rfc3339());
    all[i]["backup"] = json!(dir.file_name().map(|f| f.to_string_lossy().to_string()));
    all[i]["effects"] = json!(effects);
    write_proposals(&all)?;
    Ok(json!({"applied": changes.len(), "changed": effects.len(), "backup": dir.display().to_string()}))
}

/// 設定のアプリの口：入れているか（`on`・`off` で書く。ほかの欄は残す）
pub fn config(set: Option<&str>) -> Result<Value, String> {
    let p = cfg_path();
    if let Some(s) = set {
        let on = match s {
            "on" => true,
            "off" => false,
            _ => return Err("on か off".into()),
        };
        let mut v = match read_file_json(&p)? {
            Some(Value::Object(o)) => Value::Object(o),
            _ => json!({}),
        };
        v["enabled"] = json!(on);
        write_atomic(&p, &v.to_string())?;
    }
    Ok(json!({"enabled": enabled(), "path": p.display().to_string()}))
}

/// 設定のアプリの口：案の全部
pub fn all_proposals() -> Result<Value, String> {
    proposals(&json!({}))
}

pub fn reject(id: &str) -> Result<Value, String> {
    let mut all = read_proposals()?;
    let i = all.iter().position(|p| p["id"] == id).ok_or(format!("案が無い：{id}"))?;
    if all[i]["status"] != "待ち" {
        return Err(format!("この案は「{}」", all[i]["status"].as_str().unwrap_or("")));
    }
    all[i]["status"] = json!("断った");
    write_proposals(&all)?;
    Ok(json!({"rejected": id}))
}

/// 当てた案を取り消す（控えの名前で指す）。その案が実際に変えたものだけを逆にする（ファイルごとは戻さない。
/// 当てたあとに作者が登録した語・隠した候補・別の案の分は残す）。取り消す前にも、いまの控えを置く。登録した語は記録にも出来事を書く
pub fn restore(name: &str) -> Result<Value, String> {
    if name.contains(['/', '\\']) || name.contains("..") {
        return Err("控えの名前が違う".into());
    }
    let dir = backups_dir().join(name);
    let m = read_file_json(&dir.join("控え.json"))?.ok_or(format!("控えが無い：{name}"))?;
    let id = m["id"].as_str().ok_or("控えに案の id が無い")?.to_string();
    let mut all = read_proposals()?;
    let i = all.iter().position(|p| p["id"] == id).ok_or(format!("案が無い：{id}"))?;
    if all[i]["status"] != "当てた" {
        return Err(format!("この案は「{}」なので取り消さない", all[i]["status"].as_str().unwrap_or("")));
    }
    let effects: Vec<Value> = all[i]["effects"].as_array().cloned().ok_or("この案には、変えたものの記録が無い")?;
    // 取り消す前の控え（取り消しそのものも、あとで見直せるように）
    let touched: Vec<Value> = effects.iter().map(|e| json!({"op": match e["kind"].as_str() { Some("hidden") => "hide", Some("priority") => "raise", _ => "word_add" }, "work": e["work"]})).collect();
    let before = backup(&touched, &format!("{id}-取り消す前"))?;
    let n = undo(&effects)?;
    all[i]["status"] = json!("取り消した");
    all[i]["undone_at"] = json!(chrono::Local::now().to_rfc3339());
    write_proposals(&all)?;
    Ok(json!({"restored": name, "changed": n, "backup": before.display().to_string()}))
}

pub fn backups() -> Value {
    let mut v: Vec<String> = fs::read_dir(backups_dir()).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    v.sort();
    json!({"backups": v})
}

// ---- MCP（stdio、1行ごとの JSON-RPC 2.0） ----

fn tools() -> Value {
    let t = |name: &str, desc: &str, schema: Value| json!({"name": name, "description": format!("{desc}\n{NOTE}"), "inputSchema": schema});
    let s = |k: &str| json!({"type": "string", "description": k});
    json!([
        t("dict_list", "六徳 IME の辞書を一覧します（読むだけ）。kind：works（作品の一覧）・words（登録した語）・hidden（表示しない候補：Ctrl+Delete で隠した候補と、利用者辞書の抑制単語）・userdict（利用者辞書のほかの語）・learn（学習：直前の語・読み・確定した字・回数）・dict（統合が書き出した作品辞書。読むだけで、直すのは統合の設定資料）。",
          json!({"type": "object", "properties": {"kind": s("works|words|hidden|userdict|learn|dict"), "work": s("作品の番号か題（無ければ全部）"), "query": s("字か読みの一部"), "limit": {"type": "integer", "description": "最大の件数（既定 200、500 まで）"}}, "required": ["kind"]})),
        t("dict_review", "登録した語のうち、気になるものを理由つきで並べます（読むだけ）：重なり（作品辞書にもある）・表記ゆれ（同じ読みで別の字）・誤登録らしい（読みや字の形がおかしい）・使われていない（学習に確定の回数が無い）。",
          json!({"type": "object", "properties": {"work": s("作品の番号か題（無ければ全部）")}})),
        t("dict_propose", "辞書の整理の案を置きます。辞書は変えません。作者が設定のアプリで1件ずつ認めた案だけが当たります。changes の op：word_add・word_remove（work・text・reading）、word_fix（work・text・reading・to_text・to_reading）、hide・unhide（text・reading。Ctrl+Delete で隠した候補に足す・戻す）、raise・lower・unprioritize（work・text・reading。候補の並びで上げる・下げる・元に戻す。作品を決めない並びは work に「共通」。作者が確定した学習のほうが先に効く）。読みはひらがな。",
          json!({"type": "object", "properties": {"reason": s("作者に見せる理由"), "changes": {"type": "array", "items": {"type": "object"}}}, "required": ["reason", "changes"]})),
        t("dict_order", "読みごとに、候補の並びの手がかりを見ます（読むだけ）：上げる・下げるの優先度、作者がその読みで確定した字と回数（学習）、登録した語、作品辞書の語。",
          json!({"type": "object", "properties": {"work": s("作品の番号か題"), "reading": s("ひらがなの読み")}, "required": ["work", "reading"]})),
        t("dict_scan", "③ 作品の原稿（統合の作品のフォルダーの本文）を、この機械の中で読み、エンジンで1番目に出ない語を、読み・字・出てくる数だけで返します。本文の文そのものは返しません。作品辞書と登録した語にある語は外します。作品の固有名詞は、統合の設定資料に足すのが先です。",
          json!({"type": "object", "properties": {"work": s("作品の番号か題"), "min_count": {"type": "integer", "description": "これより少なく出る語は外す（既定 3）"}, "limit": {"type": "integer", "description": "最大の件数（既定 100）"}}, "required": ["work"]})),
        t("dict_measure", "④ 作品の原稿の区切りを変換して、1位が本文の字と同じだった数（当たり）を数えます。proposal（案の id）を渡すと、その案を当てたつもりの写しでも数え、当てる前と比べます。本物の辞書・学習は変えません。返すのは数だけです。",
          json!({"type": "object", "properties": {"work": s("作品の番号か題"), "proposal": s("比べる案の id（無ければ、いまの当たりだけ）"), "segments": {"type": "integer", "description": "測る区切りの数（既定 300）"}}, "required": ["work"]})),
        t("dict_learn_trends", "⑤ 作品・アプリごとの学習（読みごとに作者が確定した字と回数）を見比べます（読むだけ）。shared：2つ以上の所で同じ字を選んだ読み。strong：1つの作品で何度も選び、ほかの作品にはまだ学習の無い読み。targets はまだその読みを学んでいない所、conflicts は違う字を選んでいる所。ほかへ反映する案は dict_propose の raise で置きます（作者が認めたものだけ当たる）。",
          json!({"type": "object", "properties": {"min_count": {"type": "integer", "description": "strong に入れる回数の下限（既定 3）"}, "limit": {"type": "integer", "description": "最大の件数（既定 100）"}}})),
        t("dict_proposals", "置いた案と、作者が認めたか（待ち・当てた・断った）を見ます（読むだけ）。",
          json!({"type": "object", "properties": {"status": s("待ち|当てた|断った（無ければ全部）")}})),
    ])
}

fn call(name: &str, args: &Value, client: &str) -> Result<Value, String> {
    if !enabled() {
        return Err("辞書チューニングは設定で切っています。作者が六徳 IME の設定のアプリで入れたときだけ答えます".into());
    }
    match name {
        "dict_list" => list(args),
        "dict_review" => review(args),
        "dict_propose" => propose(args, client),
        "dict_order" => order(args),
        "dict_proposals" => proposals(args),
        "dict_learn_trends" => learn_trends(args),
        _ => Err(format!("知らない道具：{name}")),
    }
}

fn log(v: Value) {
    // 記録には道具の名前と件数・成否だけ（中身は書かない）
    eprintln!("{v}");
}

pub fn serve_mcp(load: &dyn Fn() -> anyhow::Result<crate::convert::Core>) {
    let mut core: Option<crate::convert::Core> = None;
    use std::io::{BufRead, Write};
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    let mut client = String::new();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            let _ = writeln!(out, "{}", json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "JSON でない"}}));
            let _ = out.flush();
            continue;
        };
        let id = req.get("id").cloned();
        let method = req["method"].as_str().unwrap_or("");
        let result: Result<Value, (i64, String)> = match method {
            "initialize" => {
                client = req["params"]["clientInfo"]["name"].as_str().unwrap_or("").chars().take(64).collect();
                let pv = req["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18").to_string();
                Ok(json!({"protocolVersion": pv, "capabilities": {"tools": {}}, "serverInfo": {"name": "rittoku-dict", "version": env!("CARGO_PKG_VERSION")}, "instructions": NOTE}))
            }
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = req["params"]["name"].as_str().unwrap_or("");
                let args = req["params"]["arguments"].clone();
                let r = if matches!(name, "dict_scan" | "dict_measure") && enabled() {
                    // ③④はエンジン（モデル）を使う。要るときに1回だけ読み込む
                    if core.is_none() {
                        match load() {
                            Ok(c) => core = Some(c),
                            Err(e) => {
                                log(json!({"tool": name, "ok": false, "load": false}));
                                let _ = writeln!(out, "{}", json!({"jsonrpc": "2.0", "id": id.clone().unwrap_or(Value::Null), "result": {"content": [{"type": "text", "text": format!("エンジンを読み込めない：{e}")}], "isError": true}}));
                                let _ = out.flush();
                                continue;
                            }
                        }
                    }
                    let c = core.as_mut().unwrap();
                    if name == "dict_scan" { scan(&args, c) } else { measure(&args, c) }
                } else {
                    call(name, &args, &client)
                };
                log(json!({"tool": name, "ok": r.is_ok(), "items": r.as_ref().ok().and_then(|v| v["total"].as_u64())}));
                Ok(match r {
                    Ok(v) => json!({"content": [{"type": "text", "text": v.to_string()}], "isError": false}),
                    Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
                })
            }
            m if m.starts_with("notifications/") => continue,
            _ => Err((-32601, format!("知らない頼み：{method}"))),
        };
        let Some(id) = id else { continue };
        let reply = match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, message)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}),
        };
        if writeln!(out, "{reply}").and_then(|_| out.flush()).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_says_what_leaves_and_none_changes_the_dictionary() {
        let t = tools();
        for x in t.as_array().unwrap() {
            let d = x["description"].as_str().unwrap();
            assert!(d.contains("直前の語") && d.contains("会社"), "{}", x["name"]);
            let n = x["name"].as_str().unwrap();
            assert!(!["apply", "delete", "remove", "restore"].iter().any(|k| n.contains(k)), "{n}");
        }
    }

    #[test]
    fn a_change_needs_kana_readings_and_a_known_op() {
        assert!(check_change(&json!({"op": "hide", "text": "佐倉", "reading": "さくら"})).is_ok());
        assert!(check_change(&json!({"op": "hide", "text": "佐倉", "reading": "sakura"})).is_err());
        assert!(check_change(&json!({"op": "hide", "text": "佐倉", "reading": ""})).is_err(), "隠した候補は読みが要る");
        assert!(check_change(&json!({"op": "nuke"})).is_err());
        assert!(check_change(&json!({"op": "hide", "text": ""})).is_err());
    }

    #[test]
    fn backup_names_cannot_leave_the_backup_folder() {
        assert!(restore("..\\x").is_err());
        assert!(restore("a/b").is_err());
    }
}
