//! 機械ごとの追記の記録（複数の機械で学習と登録した語をそろえる元）。
//!
//! - 書くのは自分の機械のファイル `学習/記録/<機械ID>.jsonl` だけ。1行が1つの出来事
//!   `{"t": ミリ秒, "dev": 機械ID, "n": 通し番号, "op": "選んだ|登録|外した", "作品", "読み", "書き方", "語": [[読み, 書き方], …]}`
//! - ほかの機械の出来事は、受け渡し（`sync-in`）で `学習/記録/<その機械ID>.jsonl` に足す。同じ (dev, n) は2回足さない
//! - 学習の数は、自分の `学習/<作品>.json`（いままでどおり）に、ほかの機械の「選んだ」を足して使う。登録した語は、いちばん新しい出来事が勝つ
//! - **決まった欄（`FIELDS`）しか持たない。** 打った文・文脈・アプリの名前・頼みの記録は入れない。読みが長い出来事（`MAX_READING` 字より上）は、
//!   文に近いので外へ渡さない（自分の機械の学習には入る）

use crate::paths;
use crate::text::clen;
use serde_json::{json, Map, Value};
use std::fs;
use std::io::Write;
use std::path::PathBuf;

pub const FIELDS: [&str; 8] = ["t", "dev", "n", "op", "作品", "読み", "書き方", "語"];
pub const OPS: [&str; 3] = ["選んだ", "登録", "外した"];
pub const MAX_READING: usize = 16;
pub const HEAD: &str = "#novel-ime-sync 1";

pub fn dir() -> PathBuf {
    paths::learn_dir().join("記録")
}

/// この機械の ID（無ければ作る）
pub fn machine_id() -> String {
    let p = paths::machine();
    // いま読めないだけなら、新しい ID で上書きしない（自分の記録が、ほかの機械の物に見えてしまう）
    let file = crate::data::read_bytes(&p);
    let busy = file.is_err();
    if let Some(id) = file.ok().flatten().and_then(|b| String::from_utf8(b).ok()).and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok()).and_then(|v| v.get("id").and_then(Value::as_str).map(String::from)) {
        if valid_dev(&id) {
            return id;
        }
    }
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    h.write_u32(std::process::id());
    let id = format!("{:016x}", h.finish());
    if let Some(d) = p.parent() {
        let _ = fs::create_dir_all(d);
    }
    if !busy {
        let _ = fs::write(&p, json!({"id": id}).to_string());
    }
    id
}

pub fn valid_dev(s: &str) -> bool {
    (8..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn own_path() -> PathBuf {
    dir().join(format!("{}.jsonl", machine_id()))
}

/// ファイルの出来事（壊れた行・欄が決まりと違う行は黙って飛ばす）
pub fn read(p: &std::path::Path) -> Vec<Value> {
    fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(valid)
        .collect()
}

/// 決まった欄だけで、要る欄がそろっているか
pub fn valid(v: &Value) -> bool {
    let Some(o) = v.as_object() else { return false };
    o.keys().all(|k| FIELDS.contains(&k.as_str()))
        && o.get("t").and_then(Value::as_u64).is_some()
        && o.get("n").and_then(Value::as_u64).is_some()
        && o.get("dev").and_then(Value::as_str).is_some_and(valid_dev)
        && o.get("op").and_then(Value::as_str).is_some_and(|x| OPS.contains(&x))
        && o.get("作品").and_then(Value::as_str).is_some()
        && o.get("読み").and_then(Value::as_str).is_some_and(|x| !x.is_empty())
        && o.get("書き方").and_then(Value::as_str).is_some_and(|x| !x.is_empty())
        && o.get("語").is_none_or(|w| w.as_array().is_some_and(|a| a.iter().all(|p| p.as_array().is_some_and(|q| q.len() == 2 && q.iter().all(Value::is_string)))))
}

fn key(v: &Value) -> (u64, String, u64) {
    (v["t"].as_u64().unwrap_or(0), v["dev"].as_str().unwrap_or("").to_string(), v["n"].as_u64().unwrap_or(0))
}

/// 自分の機械の出来事を1つ足す。失敗しても学習は止めない（記録が書けないだけ）
pub fn append(op: &str, work: &str, reading: &str, text: &str, words: Option<&[(String, String)]>) {
    // 本物の IME で打つ試し（統合の test/e2e/realIme）の作品は、番号が test- で始まる。ほかの機械へ運ぶ記録には書かない
    if is_test_work(work) {
        return;
    }
    let p = own_path();
    let n = read(&p).iter().filter_map(|v| v["n"].as_u64()).max().unwrap_or(0) + 1;
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let mut o = Map::new();
    o.insert("t".into(), t.into());
    o.insert("dev".into(), machine_id().into());
    o.insert("n".into(), n.into());
    o.insert("op".into(), op.into());
    o.insert("作品".into(), work.into());
    o.insert("読み".into(), reading.into());
    o.insert("書き方".into(), text.into());
    if let Some(w) = words {
        o.insert("語".into(), Value::Array(w.iter().map(|(r, s)| json!([r, s])).collect()));
    }
    let _ = fs::create_dir_all(dir());
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{}", Value::Object(o));
    }
}

/// この機械の出来事（通し番号の順）。壊れた学習のファイルを組み直すときに使う
pub fn own() -> Vec<Value> {
    let mut v = read(&own_path());
    v.sort_by_key(|x| x["n"].as_u64().unwrap_or(0));
    v
}

/// ほかの機械の出来事（時刻・機械・通し番号の順）
pub fn foreign() -> Vec<Value> {
    let me = format!("{}.jsonl", machine_id());
    let mut v: Vec<Value> = vec![];
    for e in fs::read_dir(dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.ends_with(".jsonl") && name != me {
            v.extend(read(&e.path()));
        }
    }
    v.sort_by_key(key);
    v
}

/// 自分とほかの機械の、ある作品の登録・外したの出来事（順に）
pub fn word_events(work: &str) -> Vec<Value> {
    let mut v: Vec<Value> = vec![];
    let al = crate::data::uid_aliases();
    for e in fs::read_dir(dir()).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().ends_with(".jsonl") {
            v.extend(read(&e.path()).into_iter().filter(|x| crate::data::same_work(&x["作品"], work, &al) && x["op"] != "選んだ"));
        }
    }
    v.sort_by_key(key);
    v
}

/// ほかの機械の記録が変わったかを見る印（ファイルの大きさの和）
pub fn foreign_stamp() -> u64 {
    let me = format!("{}.jsonl", machine_id());
    fs::read_dir(dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            n.ends_with(".jsonl") && n != me
        })
        .filter_map(|e| e.metadata().ok().map(|m| m.len()))
        .sum()
}

fn mark_path() -> PathBuf {
    dir().join("渡した.json")
}

/// 前に渡したところから、増えた分を文字で出す（`max_bytes` を超えない所まで）。`again` で前回と同じ所から出し直す。
/// 戻り：（出す文字, 出した行の数, 残りの行の数, 長くて渡さなかった行の数）
pub fn export(max_bytes: usize, again: bool) -> (String, usize, usize, usize) {
    let mk = fs::read_to_string(mark_path()).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(json!({}));
    let from = if again { mk["prev"].as_u64() } else { mk["n"].as_u64() }.unwrap_or(0);
    let mut evs: Vec<Value> = read(&own_path()).into_iter().filter(|v| v["n"].as_u64().unwrap_or(0) > from).collect();
    evs.sort_by_key(|v| v["n"].as_u64().unwrap_or(0));
    let me = machine_id();
    let mut body = String::new();
    let (mut sent, mut long, mut last) = (0, 0, from);
    let mut rest = 0;
    for v in &evs {
        let line = v.to_string();
        if body.len() + line.len() + 1 > max_bytes.saturating_sub(120) {
            rest += 1;
            continue;
        }
        if rest > 0 {
            rest += 1;
            continue;
        }
        last = v["n"].as_u64().unwrap_or(last);
        if clen(v["読み"].as_str().unwrap_or("")) > MAX_READING {
            long += 1;
            continue;
        }
        body.push_str(&line);
        body.push('\n');
        sent += 1;
    }
    let head = format!("{HEAD} dev={me} from={from} to={last} lines={sent}\n");
    let _ = fs::create_dir_all(dir());
    let _ = fs::write(mark_path(), json!({"n": last, "prev": from}).to_string());
    (head + &body + &format!("#end dev={me} to={last}\n"), sent, rest, long)
}

/// この機械の出来事の全部の写し（統合の拡張機能が運ぶ物。統合との取り決め）。`export` と同じ頭の行・欄で、
/// 読みの長い出来事は入れない。バイトの上限は無く、前に渡した所の印（`mark_path`）は動かさない。戻り：（文字, 入れた行, 読みが長くて外した行）
pub fn export_all() -> (String, usize, usize) {
    let mut evs = read(&own_path());
    evs.sort_by_key(|v| v["n"].as_u64().unwrap_or(0));
    let me = machine_id();
    let (mut body, mut sent, mut long, mut last) = (String::new(), 0, 0, 0);
    for v in &evs {
        last = last.max(v["n"].as_u64().unwrap_or(0));
        if clen(v["読み"].as_str().unwrap_or("")) > MAX_READING {
            long += 1;
            continue;
        }
        body.push_str(&v.to_string());
        body.push('\n');
        sent += 1;
    }
    (format!("{HEAD} dev={me} from=0 to={last} lines={sent}\n{body}#end dev={me} to={last}\n"), sent, long)
}

/// 受け取った文字を足す。戻り：（足した, もうあった, 自分の機械の分で飛ばした, 欄が決まりと違って捨てた）
pub fn import(text: &str) -> anyhow::Result<(usize, usize, usize, usize)> {
    anyhow::ensure!(text.trim_start_matches('\u{feff}').lines().any(|l| l.starts_with(HEAD)), "受け渡しの文字ではありません（{HEAD} の行が無い）");
    let me = machine_id();
    let (mut added, mut dup, mut own, mut bad) = (0, 0, 0, 0);
    let mut have: std::collections::HashMap<String, std::collections::HashSet<u64>> = Default::default();
    let _ = fs::create_dir_all(dir());
    for l in text.lines().map(|l| l.trim_start_matches('\u{feff}').trim()) {
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let Some(v) = serde_json::from_str::<Value>(l).ok().filter(valid) else {
            bad += 1;
            continue;
        };
        let dev = v["dev"].as_str().unwrap_or("").to_string();
        if dev == me {
            own += 1;
            continue;
        }
        let p = dir().join(format!("{dev}.jsonl"));
        let seen = have.entry(dev.clone()).or_insert_with(|| read(&p).iter().filter_map(|x| x["n"].as_u64()).collect());
        let n = v["n"].as_u64().unwrap_or(0);
        if !seen.insert(n) {
            dup += 1;
            continue;
        }
        let mut f = fs::OpenOptions::new().create(true).append(true).open(&p)?;
        writeln!(f, "{}", v)?;
        added += 1;
    }
    Ok((added, dup, own, bad))
}

/// 試しの作品か（作品の番号が `test-` で始まる。学習のファイルは書くが、記録には書かず、試しのあとで消す）
pub fn is_test_work(work: &str) -> bool {
    work.starts_with("test-")
}
