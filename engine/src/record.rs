//! 機械ごとの追記の記録（複数の機械で学習と登録した語をそろえる元）。
//!
//! - 書くのは自分の機械のファイル `学習/記録/<機械ID>.jsonl` だけ。1行が1つの出来事
//!   `{"t": ミリ秒, "dev": 機械ID, "n": 通し番号, "op": "選んだ|忘れた|登録|外した", "作品", "読み", "書き方", "語": [[読み, 書き方], …]}`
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
/// `忘れた`：その読みと書き方の、それまでの「選んだ」を数えない（Ctrl+Delete。。前のバージョンの機械は、この行を読み飛ばす）
pub const OPS: [&str; 4] = ["選んだ", "忘れた", "登録", "外した"];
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
        // 置き換えで書く（じかに書くと、途中で止まったときに空で残り、番号が替わって自分の学習を2回数える）
        let _ = crate::data::write_atomic(&p, &json!({"id": id}).to_string());
    }
    id
}

pub fn valid_dev(s: &str) -> bool {
    (8..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn own_path() -> PathBuf {
    dir().join(format!("{}.jsonl", machine_id()))
}

/// ファイルの出来事（壊れた行・欄が決まりと違う行は黙って飛ばす）。見るだけのとき
pub fn read(p: &std::path::Path) -> Vec<Value> {
    read_strict(p).unwrap_or_default()
}
/// 書き足す・写しを作る前の読み：「無い」だけを空とみなす。いま読めないのを空とみなすと、通し番号が1から振り直され、
/// ほかの機械では「もうある行」として捨てられる（点検）。読めない字は、その行だけを飛ばす
fn read_strict(p: &std::path::Path) -> std::io::Result<Vec<Value>> {
    let b = crate::data::read_bytes(p)?.unwrap_or_default();
    Ok(b.split(|c| *c == b'\n').filter_map(|l| serde_json::from_slice::<Value>(l).ok()).filter(valid).collect())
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

/// 自分の機械の出来事を1つ足す。書けなければ Err（学習を止めるかは呼ぶ側が決める）
pub fn append(op: &str, work: &str, reading: &str, text: &str, words: Option<&[(String, String)]>) -> std::io::Result<()> {
    append_times(op, work, reading, text, words, 1)
}
/// 同じ出来事を `times` 回分、1回で足す（［元に戻す］）
pub fn append_times(op: &str, work: &str, reading: &str, text: &str, words: Option<&[(String, String)]>, times: u32) -> std::io::Result<()> {
    // 本物の IME で打つ試し（統合の test/e2e/realIme）の作品は、番号が test- で始まる。ほかの機械へ運ぶ記録には書かない
    if is_test_work(work) {
        return Ok(());
    }
    let p = own_path();
    // 番号は、知らない種類の行（あとのバージョンが書いた物）も数える。飛ばすと番号が重なり、ほかの機械へ届かない
    let b = crate::data::read_bytes(&p)?.unwrap_or_default();
    let n = b.split(|c| *c == b'\n').filter_map(|l| serde_json::from_slice::<Value>(l).ok()?["n"].as_u64()).max().unwrap_or(0) + 1;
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
    let lines: Vec<String> = (0..u64::from(times))
        .map(|i| {
            o.insert("n".into(), (n + i).into());
            Value::Object(o.clone()).to_string()
        })
        .collect();
    if lines.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir())?;
    add_line(&p, &lines.join("\n"))
}
/// 1行を足す。前の行が書きかけで終わっていたら、改行してから足す（つなげると、足した行まで読めなくなる）
fn add_line(p: &std::path::Path, line: &str) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = fs::OpenOptions::new().create(true).read(true).append(true).open(p)?;
    let mut last = [b'\n'];
    if f.metadata()?.len() > 0 {
        f.seek(SeekFrom::End(-1))?;
        f.read_exact(&mut last)?;
    }
    let head = if last[0] == b'\n' { "" } else { "\n" };
    f.write_all(format!("{head}{line}\n").as_bytes())
}

/// この機械の出来事（通し番号の順）。壊れた学習のファイルを組み直すときに使う
pub fn own() -> Vec<Value> {
    let mut v = read(&own_path());
    v.sort_by_key(|x| x["n"].as_u64().unwrap_or(0));
    v
}

/// 「作品・アプリの学習を消去」の印（`記録/消した.json`）。`at` は消した時刻（ミリ秒）、`n` は機械ごとの、そのとき届いていたいちばん大きい通し番号。
/// これより前の「選んだ」は数えない（消しても、受け渡しで届いた分や、壊れたときの組み直しで戻ってこないように）
#[derive(Default)]
pub struct Cleared {
    at: u64,
    n: Map<String, Value>,
}
/// 消したことが無ければ空。いま読めなければ Err（「消していない」とみなすと、消した分が戻る）
pub fn cleared() -> anyhow::Result<Cleared> {
    let p = cleared_path();
    match crate::data::read_strict(&p) {
        Ok(None) => Ok(Cleared::default()),
        Ok(Some(v)) if v["at"].is_u64() => Ok(Cleared { at: v["at"].as_u64().unwrap_or(0), n: v["n"].as_object().cloned().unwrap_or_default() }),
        // 壊れていたら、書いた時刻を消した時刻とみなす
        Ok(Some(_)) | Err(crate::data::Unread::Broken) => Ok(Cleared { at: cleared_stamp().ok_or_else(|| anyhow::anyhow!("学習を消した印の時刻がいま読めない"))? / 1_000_000, n: Map::new() }),
        Err(e) => Err(anyhow::anyhow!("学習を消した印が{e}")),
    }
}
/// 印の更新の時刻（ナノ秒。無ければ 0）。動いているエンジンが、消されたかを1打ごとに見る（中身は読まない）。
/// いま読めないだけなら None（「無い」とみなすと、消されたことになって、まだ書けていない確定を捨てる）
pub fn cleared_stamp() -> Option<u64> {
    match fs::metadata(cleared_path()).and_then(|m| m.modified()) {
        Ok(t) => t.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_nanos() as u64),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(0),
        Err(_) => None,
    }
}
pub(crate) fn cleared_path() -> PathBuf {
    dir().join("消した.json")
}
/// いままでに届いている「選んだ」を、全部消したことにする
pub fn mark_cleared() -> anyhow::Result<()> {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    fs::create_dir_all(dir())?;
    let mut n = Map::new();
    n.insert(machine_id(), 0.into());
    for e in fs::read_dir(dir())? {
        let p = e?.path();
        let Some(dev) = p.file_name().and_then(|x| x.to_str()).and_then(|x| x.strip_suffix(".jsonl")).map(String::from) else { continue };
        n.insert(dev, read_strict(&p)?.iter().filter_map(|v| v["n"].as_u64()).max().unwrap_or(0).into());
    }
    crate::data::write_atomic(&cleared_path(), &json!({"at": at, "n": n}).to_string())
}
impl Cleared {
    /// 消したあとの「選んだ」か。自分の機械の分は通し番号だけで見る。ほかの機械の分は時刻でも見る（消したあとに、前の分が届くことがある）
    fn after(&self, v: &Value, me: &str) -> bool {
        let dev = v["dev"].as_str().unwrap_or("");
        let old = self.n.get(dev).and_then(Value::as_u64);
        let by_n = old.is_some_and(|n| v["n"].as_u64().unwrap_or(0) <= n);
        let by_t = v["t"].as_u64().unwrap_or(0) <= self.at;
        !(by_n || by_t && (dev != me || old.is_none()))
    }
    /// 「選んだ」のうち、消したあとの分だけ。あとで「忘れた」ものも除く
    pub fn chosen(&self, evs: Vec<Value>) -> Vec<Value> {
        let me = machine_id();
        let forgot: Vec<Value> = own().into_iter().chain(foreign()).filter(|v| v["op"] == "忘れた").collect();
        let evs = evs.into_iter().filter(|v| v["op"] == "選んだ" && self.after(v, &me)).collect();
        not_forgotten(evs, &forgot)
    }
}

/// 「選んだ」から、同じ作品・読み・書き方をあとで「忘れた」ものを除く
fn not_forgotten(evs: Vec<Value>, forgot: &[Value]) -> Vec<Value> {
    if forgot.is_empty() {
        return evs;
    }
    let al = crate::data::uid_aliases();
    let gone = |v: &Value| {
        forgot.iter().any(|f| {
            f["読み"] == v["読み"]
                && f["書き方"] == v["書き方"]
                // 同じ機械の中は通し番号で（時計が戻っても、消したあとに選んだ分を除かない）
                && if f["dev"] == v["dev"] { f["n"].as_u64() >= v["n"].as_u64() } else { f["t"].as_u64() >= v["t"].as_u64() }
                && (f["作品"] == v["作品"] || crate::data::same_work(&v["作品"], f["作品"].as_str().unwrap_or(""), &al))
        })
    };
    evs.into_iter().filter(|v| !gone(v)).collect()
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
            v.extend(read(&e.path()).into_iter().filter(|x| matches!(x["op"].as_str(), Some("登録" | "外した")) && crate::data::same_work(&x["作品"], work, &al)));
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
/// 戻り：（出す文字, 出した行の数, 残りの行の数, 長くて渡さなかった行の数, 渡せたときに書く印）。
/// 印は、文字を渡せてから呼ぶ側が `mark_sent` で書く（先に書くと、渡せなかった分が次から出ない）
pub fn export(max_bytes: usize, again: bool) -> std::io::Result<(String, usize, usize, usize, Value)> {
    let mk = fs::read_to_string(mark_path()).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(json!({}));
    let from = if again { mk["prev"].as_u64() } else { mk["n"].as_u64() }.unwrap_or(0);
    let mut evs: Vec<Value> = read_strict(&own_path())?.into_iter().filter(|v| v["n"].as_u64().unwrap_or(0) > from).collect();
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
    Ok((head + &body + &format!("#end dev={me} to={last}\n"), sent, rest, long, json!({"n": last, "prev": from})))
}
/// `export` の文字を渡せたあとに、渡した所の印を書く
pub fn mark_sent(mark: &Value) -> anyhow::Result<()> {
    crate::data::write_atomic(&mark_path(), &mark.to_string())
}

/// この機械の出来事の全部の写し（統合の拡張機能が運ぶ物。統合との取り決め）。`export` と同じ頭の行・欄で、
/// 読みの長い出来事は入れない。バイトの上限は無く、前に渡した所の印（`mark_path`）は動かさない。戻り：（文字, 入れた行, 読みが長くて外した行）
pub fn export_all() -> std::io::Result<(String, usize, usize)> {
    let mut evs = read_strict(&own_path())?;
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
    Ok((format!("{HEAD} dev={me} from=0 to={last} lines={sent}\n{body}#end dev={me} to={last}\n"), sent, long))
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
        // いま読めないのを「まだ無い」とみなすと、同じ学習を2回足す
        if !have.contains_key(&dev) {
            have.insert(dev.clone(), read_strict(&p)?.iter().filter_map(|x| x["n"].as_u64()).collect());
        }
        let seen = have.entry(dev.clone()).or_default();
        let n = v["n"].as_u64().unwrap_or(0);
        if !seen.insert(n) {
            dup += 1;
            continue;
        }
        add_line(&p, &v.to_string())?;
        added += 1;
    }
    Ok((added, dup, own, bad))
}

/// 試しの作品か（作品の番号が `test-` で始まる。学習のファイルは書くが、記録には書かず、試しのあとで消す）
pub fn is_test_work(work: &str) -> bool {
    work.starts_with("test-")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: u64) -> String {
        json!({"t": n, "dev": "0123456789abcdef", "n": n, "op": "選んだ", "作品": "共通", "読み": "かみ", "書き方": "紙"}).to_string()
    }
    fn at(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rittoku-record-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d.join("記録.jsonl")
    }

    #[test]
    fn one_unreadable_line_does_not_empty_the_record() {
        let p = at("utf8");
        let mut b = (line(1) + "\n").into_bytes();
        b.extend_from_slice(b"\xff\xfe\x81\n");
        b.extend_from_slice((line(2) + "\n").as_bytes());
        fs::write(&p, b).unwrap();
        assert_eq!(read_strict(&p).unwrap().iter().filter_map(|v| v["n"].as_u64()).collect::<Vec<_>>(), [1, 2]);
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn a_line_added_after_a_cut_line_can_be_read() {
        let p = at("cut");
        fs::write(&p, line(1) + "\n{\"t\": 2, \"de").unwrap();
        add_line(&p, &line(3)).unwrap();
        add_line(&p, &line(4)).unwrap();
        assert_eq!(read_strict(&p).unwrap().iter().filter_map(|v| v["n"].as_u64()).collect::<Vec<_>>(), [1, 3, 4]);
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    /// 忘れる前の「選んだ」だけが除かれ、忘れたあとに選んだ分・別の書き方・別の作品は残る
    #[test]
    fn a_forgotten_choice_is_not_counted_until_it_is_chosen_again() {
        let ev = |t: u64, op: &str, work: &str, text: &str| json!({"t": t, "dev": "0123456789abcdef", "n": t, "op": op, "作品": work, "読み": "ください", "書き方": text});
        let evs = vec![ev(1, "選んだ", "a", "くダサい"), ev(2, "選んだ", "a", "ください"), ev(3, "選んだ", "b", "くダサい"), ev(5, "選んだ", "a", "くダサい")];
        let forgot = [ev(4, "忘れた", "a", "くダサい")];
        assert!(forgot.iter().all(valid));
        let left: Vec<u64> = not_forgotten(evs, &forgot).iter().filter_map(|v| v["t"].as_u64()).collect();
        assert_eq!(left, [2, 3, 5]);
    }

    #[test]
    fn a_missing_record_is_empty_and_an_unreadable_one_is_not() {
        let p = at("busy");
        assert!(read_strict(&p).unwrap().is_empty());
        // フォルダーは「在るのに読めない」の代わり
        assert!(read_strict(p.parent().unwrap()).is_err());
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }
}
