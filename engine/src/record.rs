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
/// 時刻を日付に丸めた写しの頭の行。0.13.0 までのエンジンは、この写しを丸ごと断る
pub const HEAD_DAY: &str = "#novel-ime-sync 2";

/// 時刻を日付（UTC）に丸めた値。同じ日の前後だけは、日付に 1・2・… を足して残す（`mark_day`）。
/// 丸めたあとの端数は `SLOT` より小さいので、まだ丸めていない行（ミリ秒まで持つ行）と見分けられる
const DAY: u64 = 86_400_000;
const SLOT: u64 = 60_000;
/// 記録を読んだあとの、丸めた時刻の欄（メモリーの上だけ。ファイルにも写しにも、この欄は無い）
const OWN_DAY: &str = "日";
/// 同じく、`OWN_DAY` がこの機械の見立て（`RANK_NOTE`）で、書いた機械の値がまだ届いていない
const GUESS: &str = "仮";
/// 同じく、ほかの機械の行の鍵（`row_key`）
const KEY: &str = "鍵";
/// 受け取る行の上限（これより大きい値は決まりと違う行とみなす。足し算であふれさせない）：西暦2200年・約1兆
const T_MAX: u64 = 7_258_118_400_000;
const N_MAX: u64 = 1 << 40;

/// 記録とミリ秒の写しの中で、行に添える注釈。前のバージョンは `#` の行を読み飛ばす（行に欄を足すと、その行ごと捨てる）。
/// `#day <通し番号> <値>`：その番号の行の、丸めた時刻。ほかの機械の記録の中では、通し番号の代わりに `row_key`
pub const DAY_NOTE: &str = "#day ";
/// `#work <通し番号> <作品の番号>`：ほかの機械の行の、名前のままだった作品の欄の番号
const WORK_NOTE: &str = "#work ";
/// `#rank <通し番号> <値>`：ほかの機械の前のバージョンの行に、この機械が見立てた丸めた時刻（`rank_old`）。`#day` が届けばそちらを使う
const RANK_NOTE: &str = "#rank ";

fn floor_day(t: u64) -> u64 {
    t - t % DAY
}
/// 丸めた時刻の分からない行（前のバージョンの行）か
fn exact(v: &Value) -> bool {
    v[OWN_DAY].is_null()
}
/// 出来事の、丸めた時刻。この機械の行も、ほかの機械に届いた写しの行も、同じ値になる
pub fn day_of(v: &Value) -> u64 {
    v[OWN_DAY].as_u64().unwrap_or(floor_day(v["t"].as_u64().unwrap_or(0)))
}
/// 丸めた写しの `t` → 丸めた時刻（ミリ秒まで持つ、決まりと違う値は切り下げる）
fn slot_of(t: u64) -> u64 {
    if t % DAY < SLOT { t } else { floor_day(t) }
}
/// ほかの機械の出来事 `a` と `b` の時刻の前後。どちらも丸めていなければ、そのままの時刻で比べる
pub fn cmp_time(a: &Value, b: &Value) -> std::cmp::Ordering {
    if exact(a) && exact(b) {
        a["t"].as_u64().cmp(&b["t"].as_u64())
    } else {
        day_of(a).cmp(&day_of(b))
    }
}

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
    // 大文字は断る：Windows では、自分の番号の大文字が、自分の記録と同じファイルになる
    (8..=32).contains(&s.len()) && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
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
    Ok(parse(&b, p.file_stem().is_some_and(|s| s.to_string_lossy() == machine_id())))
}
/// 記録の中身 → 出来事。注釈も当てる。注釈の無い行は、前のバージョンの行。`mine`：この機械の記録か
fn parse(b: &[u8], mine: bool) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    let (mut days, mut ranks, mut works) = (std::collections::HashMap::new(), std::collections::HashMap::new(), std::collections::HashMap::new());
    // 注釈の先頭：この機械の記録では通し番号、ほかの機械の記録では `row_key`（同じ番号の別の行に当てない）
    for l in b.split(|c| *c == b'\n').map(<[u8]>::trim_ascii) {
        if l.first() != Some(&b'#') {
            out.extend(serde_json::from_slice::<Value>(l).ok().filter(valid));
            continue;
        }
        let Ok(l) = std::str::from_utf8(l) else { continue };
        for (head, map) in [(DAY_NOTE, &mut days), (RANK_NOTE, &mut ranks)] {
            if let Some((n, d)) = note(l, head).and_then(|(n, d)| Some((n, d.parse::<u64>().ok()?))) {
                map.insert(n.to_string(), d);
            }
        }
        if let Some((n, w)) = note(l, WORK_NOTE) {
            works.insert(n.to_string(), w.to_string());
        }
    }
    for v in &mut out {
        let n = if mine { v["n"].to_string() } else { row_key(v) };
        if let Some(d) = days.get(&n) {
            v[OWN_DAY] = (*d).into();
        } else if let Some(d) = ranks.get(&n).filter(|_| !mine) {
            v[OWN_DAY] = (*d).into();
            v[GUESS] = true.into();
        }
        if let Some(w) = works.get(&n).filter(|_| !mine && is_name(v["作品"].as_str().unwrap_or(""))) {
            v["作品"] = w.as_str().into();
        }
        if !mine {
            v[KEY] = n.into();
        }
    }
    out
}
/// 注釈の行 → （どの行か, 中身）
fn note<'a>(l: &'a str, head: &str) -> Option<(&'a str, &'a str)> {
    l.strip_prefix(head)?.split_once(' ')
}
/// ほかの機械の行の鍵：通し番号と中身の印。通し番号だけで指すと、作品の置き場に書ける人が同じ番号の行を置いて、ほかの作品の行の時刻を替えられる
fn row_key(v: &Value) -> String {
    if let Some(k) = v[KEY].as_str() {
        return k.to_string();
    }
    let body = json!([v["op"], v["作品"], v["読み"], v["書き方"], v["語"]]).to_string();
    format!("{}:{}", v["n"], &crate::syncdir::sha256_hex(body.as_bytes())[..16])
}
/// 作品の番号（UUID）の形か
fn is_uid(w: &str) -> bool {
    w.len() == 36 && w.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
}
/// 作品の欄が、番号に直す前の名前か（番号・共通・アプリごとでない）
fn is_name(w: &str) -> bool {
    !(w.is_empty() || w == "共通" || w.starts_with("app-") || is_uid(w))
}

fn without_own_day(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        o.shift_remove(OWN_DAY);
        o.shift_remove(GUESS);
        o.shift_remove(KEY);
    }
    v
}
/// 決まった欄だけで、要る欄がそろっているか
pub fn valid(v: &Value) -> bool {
    let Some(o) = v.as_object() else { return false };
    o.keys().all(|k| FIELDS.contains(&k.as_str()))
        && o.get("t").and_then(Value::as_u64).is_some_and(|t| t < T_MAX)
        && o.get("n").and_then(Value::as_u64).is_some_and(|n| n < N_MAX)
        && o.get("dev").and_then(Value::as_str).is_some_and(valid_dev)
        && o.get("op").and_then(Value::as_str).is_some_and(|x| OPS.contains(&x))
        && o.get("作品").and_then(Value::as_str).is_some()
        && o.get("読み").and_then(Value::as_str).is_some_and(|x| !x.is_empty())
        && o.get("書き方").and_then(Value::as_str).is_some_and(|x| !x.is_empty())
        && o.get("語").is_none_or(|w| w.as_array().is_some_and(|a| a.iter().all(|p| p.as_array().is_some_and(|q| q.len() == 2 && q.iter().all(Value::is_string)))))
}

/// 並べる順。前のバージョンの行どうしは、同じ日の中をミリ秒で並べる（新しいエンジンの行は、それを見て書いたのなら次の値を持つ）
fn key(v: &Value) -> (u64, u64, String, u64) {
    (day_of(v), if exact(v) { v["t"].as_u64().unwrap_or(0) } else { 0 }, v["dev"].as_str().unwrap_or("").to_string(), v["n"].as_u64().unwrap_or(0))
}

/// いま書く出来事の、丸めた時刻。ふつうは今日の日付。同じ語の、いま見えているほかの機械の出来事が今日の日付より前でなければ、そのすぐあと。
/// 書くときに決めて記録に残す（出すときに決めると、あとから届いた行で値が替わり、機械ごとに違う値を持つ）
fn mark_day(op: &str, work: &str, reading: &str, text: &str, now: u64) -> std::io::Result<u64> {
    let me = machine_id();
    let al = crate::data::uid_aliases();
    let word = matches!(op, "登録" | "外した");
    // 「選んだ」は「忘れた」と、「忘れた」は「選んだ」と、登録と外したは互いに比べられる
    let against = |v: &Value| match op {
        "選んだ" => v["op"] == "忘れた",
        "忘れた" => v["op"] == "選んだ",
        _ => matches!(v["op"].as_str(), Some("登録" | "外した")),
    };
    let mut day = floor_day(now);
    for p in files() {
        let mine = p.file_stem().is_some_and(|s| s.to_string_lossy() == me);
        if mine && !word {
            continue; // 自分の機械の中は通し番号で比べる
        }
        let rows = if op == "忘れた" { read_strict(&p) } else { kept_lines(&p) };
        // いま読めない記録があるときに低い値で書くと、その登録・外した・忘れたは、ずっと負けたままになる。「選んだ」は次の1回で足りるので書く
        for v in if op == "選んだ" { rows.unwrap_or_default() } else { rows? } {
            let same = against(&v) && v["書き方"] == text && (word || v["読み"] == reading) && crate::data::same_work(&v["作品"], work, &al);
            if same && day_of(&v) >= day {
                // 「忘れた」は、同じ時刻の「選んだ」にも効く。自分の行とは、同じ時刻なら通し番号で決まる
                day = if mine || op == "忘れた" { day_of(&v) } else { next_slot(day_of(&v)) };
            }
        }
    }
    Ok(day)
}
/// 前のバージョンの行に、同じ日の前後を付ける：日付に丸めると、ほかの機械の行との前後が消えるため。
/// 同じ語（登録と外した）・同じ変換（選んだと忘れた）の行を時刻の順に並べ、機械が替わるたびに1を足す。この機械の行の値は `#day`（外へも出す）、
/// ほかの機械の行の値は `#rank`（手元の見立て。片方にだけ付けると、付いていないほうが必ず負ける）。行そのものは書き換えず、付いている値は替えない。
/// この機械に値の無い行があるときだけ動く（前のバージョンへ戻して使ったあとも、その分に付く）。`more`：ほかの機械の、値の無い行が届いたとき
fn rank_old(more: bool) -> std::io::Result<()> {
    let p = own_path();
    let mine = read_strict(&p)?;
    if !more && !mine.iter().any(exact) {
        return Ok(());
    }
    // この印より大きい番号の、値の無い行は、いちど新しくしたあとに前のバージョンへ戻して書いた行
    let first_new = mine.iter().filter(|v| !exact(v)).filter_map(|v| v["n"].as_u64()).min().unwrap_or(u64::MAX);
    let al = crate::data::uid_aliases();
    let mut notes: std::collections::BTreeMap<PathBuf, String> = Default::default();
    // 同じ日・同じ語（か変換）→（行の入ったファイル, 行）
    let mut groups: std::collections::BTreeMap<(u64, bool, [String; 3]), Vec<(PathBuf, Value)>> = Default::default();
    let mut rows: Vec<(PathBuf, Value)> = mine.into_iter().map(|v| (p.clone(), v)).collect();
    for f in files().into_iter().filter(|f| *f != p) {
        rows.extend(read_strict(&f)?.into_iter().map(|v| (f.clone(), v)));
    }
    for (f, v) in rows {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let word = matches!(v["op"].as_str(), Some("登録" | "外した"));
        let work = al.get(&s("作品")).cloned().unwrap_or_else(|| s("作品"));
        let k = (floor_day(day_of(&v)), word, [work, if word { String::new() } else { s("読み") }, s("書き方")]);
        groups.entry(k).or_default().push((f, v));
    }
    for ((day, _, _), g) in groups.into_iter().filter(|(_, g)| g.iter().any(|(_, v)| exact(v))) {
        // 前後を比べる相手のある組だけを並べる。ほかは日付ちょうど
        let mixed = g.iter().any(|(_, v)| matches!(v["op"].as_str(), Some("外した" | "忘れた")));
        // 丸めた写しだけで届いた行は、1日のどこかが分からないので並びに入れない（前に置くと、それを見て外した行に、前の登録が勝ってしまう）。
        // 前のバージョンは丸めた写しを読めないので、見て書いたことがありうるのは、戻して書いた行だけ
        let (blind, mut g): (Vec<_>, Vec<_>) = g.into_iter().partition(|(f, v)| *f != p && !exact(v) && v["t"].as_u64().unwrap_or(0) % DAY < SLOT);
        let seen = blind.iter().map(|(_, v)| day_of(v) + 1).max().unwrap_or(day);
        g.sort_by_key(|(_, v)| (v["t"].as_u64().unwrap_or(0), v["dev"].as_str().unwrap_or("").to_string(), v["n"].as_u64().unwrap_or(0)));
        let (mut at, mut last) = (day, g[0].1["dev"].clone());
        for (f, v) in &g {
            if !exact(v) {
                at = at.max(day_of(v));
            } else {
                if v["dev"] != last {
                    at = (at + 1).min(day + SLOT - 1);
                }
                let own = *f == p;
                if own && v["n"].as_u64().unwrap_or(0) > first_new {
                    at = at.max(seen).min(day + SLOT - 1);
                }
                if own || mixed {
                    let v_at = if mixed { at } else { day };
                    *notes.entry(f.clone()).or_default() += &format!("{}{} {v_at}\n", if own { DAY_NOTE } else { RANK_NOTE }, if own { v["n"].to_string() } else { row_key(v) });
                }
            }
            last = v["dev"].clone();
        }
    }
    // ほかの機械の分を先に：途中で止まっても、この機械に値の無い行が残り、次にもう一度動く
    let own = notes.remove(&p);
    for (f, n) in notes {
        add_line(&f, n.trim_end())?;
    }
    own.map_or(Ok(()), |n| add_line(&p, n.trim_end()))
}
fn next_slot(d: u64) -> u64 {
    let n = d.saturating_add(1);
    if n % DAY < SLOT { n } else { floor_day(n).saturating_add(DAY) }
}
/// 全部の機械の記録のファイル
fn files() -> Vec<PathBuf> {
    fs::read_dir(dir()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl")).collect()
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
    let (mut n, mut old, mut noted) = (0, vec![], std::collections::HashSet::new());
    for l in b.split(|c| *c == b'\n') {
        if let Ok(v) = serde_json::from_slice::<Value>(l) {
            let i = v["n"].as_u64().filter(|n| *n < N_MAX).unwrap_or(0);
            n = n.max(i);
            old.extend(valid(&v).then_some(i));
        } else if let Some((i, _)) = std::str::from_utf8(l).ok().and_then(|l| note(l.trim(), DAY_NOTE)) {
            noted.extend(i.parse::<u64>());
        }
    }
    n += 1;
    if old.iter().any(|i| !noted.contains(i)) {
        let _ = rank_old(false); // できなければ、次に書くときにもう一度
    }
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let day = mark_day(op, work, reading, text, t)?;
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
            format!("{DAY_NOTE}{} {day}\n{}", n + i, Value::Object(o.clone()))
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
        Ok(Some(_)) | Err(crate::data::Unread::Broken) => Ok(Cleared { at: cleared_stamp().ok_or_else(|| anyhow::anyhow!("学習を削除した日時を読み込めません"))? / 1_000_000, n: Map::new() }),
        Err(e) => Err(anyhow::anyhow!("学習を削除した記録が{e}")),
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
        // 日付に丸めた行は、消したのと同じ日の分も数えない（消す前か後かが分からない）
        let by_t = if exact(v) || v[GUESS] == true { v["t"].as_u64().unwrap_or(0) <= self.at } else { floor_day(day_of(v)) <= floor_day(self.at) };
        !(by_n || by_t && (dev != me || old.is_none()))
    }
    /// 「選んだ」のうち、消したあとの分だけ。あとで「忘れた」ものも除く
    pub fn chosen(&self, evs: Vec<Value>) -> Vec<Value> {
        self.without(evs, own().into_iter().chain(foreign()).collect())
    }
    /// `chosen` と同じだが、いま読めない記録があれば Err（外へ出す前に使う。読めないのを無いとみなすと、忘れた分が外へ出る）
    fn chosen_strict(&self, evs: Vec<Value>) -> std::io::Result<Vec<Value>> {
        let mut all = vec![];
        for p in files() {
            all.extend(read_strict(&p)?);
        }
        Ok(self.without(evs, all))
    }
    fn without(&self, evs: Vec<Value>, all: Vec<Value>) -> Vec<Value> {
        let me = machine_id();
        let forgot: Vec<Value> = all.into_iter().filter(|v| v["op"] == "忘れた").collect();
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
                && if f["dev"] == v["dev"] { f["n"].as_u64() >= v["n"].as_u64() } else { cmp_time(f, v).is_ge() }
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

/// 「選んだ」のほかの行（登録・外した・忘れた）を、ファイルごとに覚えておく物：ファイルの道 → （大きさ, 更新の時刻, 行）
type KeptLines = std::collections::HashMap<PathBuf, (u64, std::time::SystemTime, Vec<Value>)>;
static KEPT_LINES: std::sync::Mutex<Option<KeptLines>> = std::sync::Mutex::new(None);
/// ファイルの登録・外した・忘れたの行。変換と確定のたびに呼ばれ、記録は「選んだ」で増え続けるので、ファイルが替わったときだけ読む
fn kept_lines(p: &std::path::Path) -> std::io::Result<Vec<Value>> {
    let stamp = |p: &std::path::Path| fs::metadata(p).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
    let now = stamp(p);
    let mut held = KEPT_LINES.lock().unwrap_or_else(|e| e.into_inner());
    let held = held.get_or_insert_with(Default::default);
    if let (Some((n, t)), Some(h)) = (now, held.get(p)) {
        if (h.0, h.1) == (n, t) {
            return Ok(h.2.clone());
        }
    }
    let got = read_strict(p);
    let words: Vec<Value> = got.as_deref().unwrap_or_default().iter().filter(|x| x["op"] != "選んだ").cloned().collect();
    // 読めなかったときと、読む間に替わったときは覚えない（次にもう一度読む）
    match now {
        Some((n, t)) if got.is_ok() && stamp(p) == now => drop(held.insert(p.to_path_buf(), (n, t, words.clone()))),
        _ => drop(held.remove(p)),
    }
    got.map(|_| words)
}

/// 自分とほかの機械の、ある作品の登録・外したの出来事（順に）
pub fn word_events(work: &str) -> Vec<Value> {
    let mut v: Vec<Value> = vec![];
    for p in files() {
        v.extend(kept_lines(&p).unwrap_or_default().into_iter().filter(|x| x["op"] != "忘れた"));
    }
    if v.is_empty() {
        return v;
    }
    let al = crate::data::uid_aliases();
    v.retain(|x| crate::data::same_work(&x["作品"], work, &al));
    v.sort_by_key(key);
    v
}

/// ほかの機械の記録が変わったかを見る印（ファイルの大きさと更新の時刻。時刻をそろえたときは、大きさが替わらない）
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
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len().wrapping_add(m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64)))
        .fold(0, u64::wrapping_add)
}

fn mark_path() -> PathBuf {
    dir().join("渡した.json")
}

/// ミリ秒の写し（頭の行が `HEAD`）の1行。丸めた時刻は、前に置く注釈の行で知らせる
fn plain_line(v: &Value) -> String {
    let note = v[OWN_DAY].as_u64().map(|d| format!("{DAY_NOTE}{} {d}\n", v["n"])).unwrap_or_default();
    note + &without_own_day(v).to_string()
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
        let line = plain_line(v);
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
        body.push_str(&plain_line(v));
        body.push('\n');
        sent += 1;
    }
    Ok((format!("{HEAD} dev={me} from=0 to={last} lines={sent}\n{body}#end dev={me} to={last}\n"), sent, long))
}

/// 日付に丸めた写し（`export_day`）の中身と、外した行の数
#[derive(Default, Debug)]
pub struct DayCopy {
    pub text: String,
    pub lines: usize,
    /// 読みが長い（`MAX_READING` 字より上）
    pub long: usize,
    /// 句読点・カギ・改行がある（作品の分だけを出すとき）
    pub sentence: usize,
    /// この機械で消した・忘れた「選んだ」
    pub gone: usize,
}
/// 時刻を日付に丸めた写し（頭の行は `HEAD_DAY`。。D0112〜D0115）。何度出しても、同じ行は同じ字になる。
/// この機械で消した・忘れた「選んだ」と、読みの長い行は入れない。消した印がいま読めなければ Err。
/// `work` に作品の番号（workUid）を渡すと、その作品の行だけ：共通・アプリごと・ほかの作品と、句読点・カギ・改行のある行は入れない。
/// 作品の欄が名前のままの行は番号に直す（作品の分だけのときは、直せない行は入らない）
pub fn export_day(work: Option<&str>) -> anyhow::Result<DayCopy> {
    if let Some(w) = work {
        check_work(w)?;
    }
    rank_old(false)?;
    let mut evs = read_strict(&own_path())?;
    evs.sort_by_key(|v| v["n"].as_u64().unwrap_or(0));
    let al = crate::data::uid_aliases();
    if let Some(w) = work {
        evs.retain(|v| crate::data::same_work(&v["作品"], w, &al));
    }
    let alive: std::collections::HashSet<u64> = cleared()?.chosen_strict(evs.clone())?.iter().filter_map(|v| v["n"].as_u64()).collect();
    let me = machine_id();
    let (mut out, mut body, mut last) = (DayCopy::default(), String::new(), 0);
    for v in &evs {
        let n = v["n"].as_u64().unwrap_or(0);
        if v["op"] == "選んだ" && !alive.contains(&n) {
            out.gone += 1;
        } else if clen(v["読み"].as_str().unwrap_or("")) > MAX_READING {
            out.long += 1;
        } else if work.is_some() && sentence_like(v) {
            out.sentence += 1;
        } else {
            let mut line = without_own_day(v);
            line["t"] = day_of(v).into();
            let field = v["作品"].as_str().unwrap_or("");
            // ファイルの名前の形（`safe_name`）で書かれた名前も、組で番号に直す
            let known = || al.iter().find(|(name, _)| is_name(field) && crate::data::same_work(&v["作品"], name, &al)).map(|(_, uid)| uid.as_str());
            if let Some(uid) = work.or_else(known) {
                line["作品"] = uid.into();
            }
            body.push_str(&line.to_string());
            body.push('\n');
            out.lines += 1;
            last = n;
        }
    }
    out.text = format!("{HEAD_DAY} dev={me} from=0 to={last} lines={}\n{body}#end dev={me} to={last}\n", out.lines);
    Ok(out)
}
/// 作品の番号として受けてよいか（共通・アプリごと・試しの作品・番号の分かっている名前は断る）
fn check_work(w: &str) -> anyhow::Result<()> {
    anyhow::ensure!(!w.trim().is_empty() && w != "共通" && !w.starts_with("app-") && !is_test_work(w), "作品の番号ではありません（共通・アプリごと・試用の学習は、作品として受け渡しできません）");
    anyhow::ensure!(!crate::data::uid_aliases().contains_key(w), "作品の番号ではなく、作品名が指定されています");
    Ok(())
}
/// 文の形の行か：読み・書き方・語の組のどれかに、句読点・カギ・「！」「？」「…」・改行がある（短い台詞を、作品の置き場へ載せない。D0112）。
/// 「・」「ー」と半角の「.」は、名前や語にふつうに入るので見ない
fn sentence_like(v: &Value) -> bool {
    let bad = |s: &str| s.chars().any(|c| c.is_control() || "、。，．､｡「」『』｢｣“”〝〟！？!?…‥\u{2028}\u{2029}".contains(c));
    let words = v["語"].as_array().into_iter().flatten().filter_map(Value::as_array).flatten();
    [&v["読み"], &v["書き方"]].into_iter().chain(words).filter_map(Value::as_str).any(bad)
}
/// 作品の分の写し（`export_day(Some(番号))` の字）から、その作品の番号の行だけを足す。戻り：（足した, もうあった, 自分の機械の分で飛ばした, 捨てた）。
/// 捨てるのは、欄が決まりと違う行・ほかの作品の行・頭の行の機械でない行。作品の欄は字がそのまま同じときだけ（ゆるく照らすと、置き場に書ける人が、ほかの作品の学習へ書ける）
pub fn import_work(work: &str, text: &str) -> anyhow::Result<(usize, usize, usize, usize)> {
    check_work(work)?;
    let mut ls = text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty());
    let head = ls.next().unwrap_or("");
    anyhow::ensure!(head.split(' ').take(2).eq(HEAD_DAY.split(' ')), "作品の学習のデータではありません（{HEAD_DAY} の行がありません）");
    let dev = head.split(' ').find_map(|w| w.strip_prefix("dev=")).filter(|d| valid_dev(d)).ok_or_else(|| anyhow::anyhow!("データの先頭の行に、端末の番号がありません"))?;
    anyhow::ensure!(ls.next_back().is_some_and(|l| l.starts_with(&format!("#end dev={dev} "))), "データの最後の行がありません（書き込みの途中の可能性があります）");
    let (mut keep, mut other) = (format!("{HEAD_DAY} dev={dev}\n"), 0);
    for l in ls.filter(|l| !l.starts_with('#')) {
        match serde_json::from_str::<Value>(l) {
            Ok(v) if v["作品"] != work || v["dev"] != dev => other += 1,
            _ => {
                keep.push_str(l);
                keep.push('\n');
            }
        }
    }
    let (added, already, own, bad) = import(&keep)?;
    Ok((added, already, own, bad + other))
}

/// 受け渡しの頭の行か（ミリ秒の写しも、日付に丸めた写しも読む）
pub fn is_head(l: &str) -> bool {
    l.starts_with(HEAD) || l.starts_with(HEAD_DAY)
}
/// 受け取った文字を足す。戻り：（足した, もうあった, 自分の機械の分で飛ばした, 欄が決まりと違って捨てた）
pub fn import(text: &str) -> anyhow::Result<(usize, usize, usize, usize)> {
    anyhow::ensure!(text.trim_start_matches('\u{feff}').lines().any(is_head), "学習のデータではありません（{HEAD} の行がありません）");
    let me = machine_id();
    let (mut added, mut dup, mut own, mut bad) = (0, 0, 0, 0);
    // 2つのプロセスが同時に受け取ると、同じ行が2つ入る
    let _ = fs::create_dir_all(dir());
    let lock = crate::data::lock_tries(&dir().join("受け取り.lock"), 300);
    anyhow::ensure!(!lock.busy(), "別の受け取りを処理中のため、中止しました。しばらく待ってから、もう一度お試しください");
    let al = crate::data::uid_aliases();
    let day_copy = text.trim_start_matches('\u{feff}').lines().any(|l| l.starts_with(HEAD_DAY));
    // 機械 → 通し番号 → 手元の行
    let mut have: std::collections::HashMap<String, std::collections::HashMap<u64, Vec<Value>>> = Default::default();
    let mut noted: Option<(u64, u64)> = None;
    let mut old_rows = false;
    // ずっと先の時刻の行は受けない（登録されると、外しても勝てなくなる）。時計の少し進んだ機械の分は受ける
    let latest = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) + 30 * DAY;
    for l in text.lines().map(|l| l.trim_start_matches('\u{feff}').trim()) {
        if l.starts_with(DAY_NOTE) {
            noted = note(l, DAY_NOTE).and_then(|(n, d)| Some((n.parse().ok()?, d.parse().ok()?)));
            continue;
        }
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let day = noted.take();
        let day = day.filter(|(_, d)| d % DAY < SLOT);
        let Some(mut v) = serde_json::from_str::<Value>(l).ok().filter(|v| valid(v) && v["t"].as_u64().unwrap_or(0).max(day.map_or(0, |d| d.1)) < latest) else {
            bad += 1;
            continue;
        };
        if let Some((_, d)) = day.filter(|(n, _)| v["n"] == *n) {
            v[OWN_DAY] = d.into();
        } else if day_copy {
            v[OWN_DAY] = slot_of(v["t"].as_u64().unwrap_or(0)).into();
        }
        let dev = v["dev"].as_str().unwrap_or("").to_string();
        if dev == me {
            own += 1;
            continue;
        }
        let p = dir().join(format!("{dev}.jsonl"));
        // いま読めないのを「まだ無い」とみなすと、同じ学習を2回足す
        if !have.contains_key(&dev) {
            let mut m: std::collections::HashMap<u64, Vec<Value>> = Default::default();
            for x in read_strict(&p)? {
                m.entry(x["n"].as_u64().unwrap_or(0)).or_default().push(x);
            }
            have.insert(dev.clone(), m);
        }
        let n = v["n"].as_u64().unwrap_or(0);
        let seen = have.entry(dev).or_default().entry(n).or_default();
        // 同じ行かは中身まで見る（通し番号だけで見ると、作品の置き場に書ける人が、ほかの作品の行を先回りして止められる）
        if let Some(old) = seen.iter_mut().find(|o| same_event(o, &v, &al)) {
            dup += 1;
            // 先にミリ秒の写しや、名前のままの作品で届いていた：丸めた時刻と作品の番号は、あとから来たほうにしか無いので、注釈で足す
            let mut more = vec![];
            if (exact(old) || old[GUESS] == true) && !exact(&v) {
                more.push(format!("{DAY_NOTE}{} {}", row_key(old), day_of(&v)));
                old_rows = true; // 値の届いていない、ほかの行の見立ても替わりうる
                old[OWN_DAY] = day_of(&v).into();
                old[GUESS] = false.into();
            }
            if is_name(old["作品"].as_str().unwrap_or("")) && is_uid(v["作品"].as_str().unwrap_or("")) {
                more.push(format!("{WORK_NOTE}{} {}", row_key(old), v["作品"].as_str().unwrap_or("")));
                old["作品"] = v["作品"].clone();
            }
            if !more.is_empty() {
                add_line(&p, &more.join("\n"))?;
            }
            continue;
        }
        v[KEY] = row_key(&v).into();
        let day = v[OWN_DAY].as_u64().map(|d| format!("{DAY_NOTE}{} {d}\n", row_key(&v))).unwrap_or_default();
        add_line(&p, &(day + &without_own_day(&v).to_string()))?;
        old_rows |= exact(&v);
        seen.push(v);
        added += 1;
    }
    // 行を足してから：いま届いた行も見て、前のバージョンの行の前後を決める
    rank_old(old_rows)?;
    Ok((added, dup, own, bad))
}

/// 同じ機械・同じ通し番号の2行が、同じ出来事か（時刻の細かさと、作品の欄が名前か番号かの違いは見ない）
fn same_event(a: &Value, b: &Value, al: &std::collections::HashMap<String, String>) -> bool {
    let (x, y) = (a["作品"].as_str().unwrap_or(""), b["作品"].as_str().unwrap_or(""));
    ["op", "読み", "書き方", "語"].iter().all(|k| a[*k] == b[*k]) && (is_name(x) && is_uid(y) || is_uid(x) && is_name(y) || crate::data::same_work(&a["作品"], y, al))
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
    fn kept_lines_are_read_again_only_when_the_file_changes() {
        let p = at("words");
        let word = |n: u64, op: &str| json!({"t": n, "dev": "0123456789abcdef", "n": n, "op": op, "作品": "", "読み": "かみ", "書き方": "紙"}).to_string();
        let ops = |p: &std::path::Path| kept_lines(p).unwrap().iter().map(|v| v["op"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert!(ops(&p).is_empty(), "無いファイル");
        fs::write(&p, line(1) + "\n").unwrap();
        assert!(ops(&p).is_empty(), "選んだ、は数えない");
        add_line(&p, &word(2, "登録")).unwrap();
        assert_eq!(ops(&p), ["登録"]);
        assert_eq!(ops(&p), ["登録"], "2回目は覚えた物から");
        add_line(&p, &word(3, "外した")).unwrap();
        assert_eq!(ops(&p), ["登録", "外した"]);
        // 同じ大きさのまま書き替わっても、時刻で気づく
        let b = fs::read_to_string(&p).unwrap().replace("外した", "登録あ");
        let t = fs::metadata(&p).unwrap().modified().unwrap() + std::time::Duration::from_millis(20);
        let mut f = fs::File::create(&p).unwrap();
        f.write_all(b.as_bytes()).unwrap();
        f.set_modified(t).unwrap();
        drop(f);
        assert_eq!(ops(&p), ["登録"], "書き替わったら読み直す");
        fs::remove_file(&p).unwrap();
        assert!(ops(&p).is_empty(), "消えたら空");
        let _ = fs::remove_dir_all(p.parent().unwrap());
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

    /// 同じ出来事は、丸める前の形でも丸めた形でも同じ時刻になる。どちらも丸めていないときだけ、ミリ秒まで比べる
    #[test]
    fn a_rounded_copy_and_its_source_have_the_same_time() {
        let d = 20_000 * DAY;
        let ev = |t: u64| if t % DAY < SLOT { json!({"t": t, "日": t}) } else { json!({"t": t}) };
        let marked = json!({"t": d + 50_000_000, "日": d + 2});
        assert_eq!(day_of(&ev(d + 50_000_000)), d);
        assert_eq!((slot_of(d + 2), slot_of(d + 50_000_000)), (d + 2, d));
        assert_eq!(day_of(&marked), d + 2);
        assert!(cmp_time(&ev(d + 50_000_000), &ev(d + 60_000_000)).is_lt());
        assert!(cmp_time(&ev(d + 50_000_000), &ev(d)).is_eq());
        assert!(cmp_time(&marked, &ev(d + 1)).is_gt());
        assert!(cmp_time(&marked, &ev(d + 60_000_000)).is_gt());
        assert_eq!(next_slot(d), d + 1);
        assert_eq!(next_slot(d + SLOT - 1), d + DAY);
        let _ = next_slot(u64::MAX); // あふれて落ちない
    }

    #[test]
    fn notes_beside_the_lines_give_the_day_and_the_work() {
        let (d, uid) = (20_000 * DAY, "11111111-2222-4333-8444-555555555555");
        let ev = |t: u64, n: u64, work: &str| json!({"t": t, "dev": "0123456789abcdef", "n": n, "op": "登録", "作品": work, "読み": "かみ", "書き方": "紙"}).to_string();
        let k = |n: u64, work: &str| row_key(&serde_json::from_str(&ev(0, n, work)).unwrap());
        let rows = format!("{}\n{}\n{}\n", ev(d + 5_000_000, 1, "a"), ev(d + 7, 2, "名前"), ev(d + 3, 3, "共通"));
        let b = format!("{rows}#day 1 {}\n#day x\n", d + 4);
        let f = parse(format!("{rows}#day {} {}\n#day {} {}\n#work {} {uid}\n#work {} {uid}\n", k(1, "a"), d + 4, k(2, "別の作品"), d + 9, k(2, "名前"), k(3, "共通")).as_bytes(), false);
        assert_eq!(f.iter().map(day_of).collect::<Vec<_>>(), [d + 4, d, d]);
        assert_eq!(f.iter().map(exact).collect::<Vec<_>>(), [false, true, true], "注釈の無い行は、日付が替わってすぐでも前のバージョンの行");
        assert_eq!(f.iter().map(|v| v["作品"].as_str().unwrap()).collect::<Vec<_>>(), ["a", uid, "共通"], "名前の欄だけを番号に直す");
        let m = parse(b.as_bytes(), true);
        assert_eq!(m.iter().map(|v| (day_of(v), exact(v))).collect::<Vec<_>>(), [(d + 4, false), (d, true), (d, true)], "この機械の記録は、通し番号で当てる");
        let g = parse(format!("{rows}#day {} {}\n#rank {} {}\n#rank {} {}\n", k(1, "a"), d + 4, k(1, "a"), d + 8, k(2, "名前"), d + 9).as_bytes(), false);
        assert_eq!(g.iter().map(|v| (day_of(v), v[GUESS] == true)).collect::<Vec<_>>(), [(d + 4, false), (d + 9, true), (d, false)], "届いた値が見立てより先");
        assert!(is_uid(uid) && !is_uid(&format!("{uid}\n")) && !is_uid("1-1-1-1-1111111111111111111111111111111"));
        assert!(parse(ev(u64::MAX, 1, "a").as_bytes(), false).is_empty() && parse(ev(d, u64::MAX, "a").as_bytes(), false).is_empty());
        assert!(valid_dev("0123456789abcdef") && !valid_dev("0123456789ABCDEF"));
    }

    #[test]
    fn lines_with_sentence_marks_are_told_from_names() {
        let ev = |text: &str| json!({"読み": "よみ", "書き方": text, "語": [["よみ", text]]});
        for bad in ["行くぞ！", "「はい", "待って、", "モーニング娘。", "え…", "a\nb", "えっ?"] {
            assert!(sentence_like(&ev(bad)), "{bad}");
        }
        for good in ["ジョン・スミス", "スーパー", "Ver.2", "え゙", "綺羅星堂"] {
            assert!(!sentence_like(&ev(good)), "{good}");
        }
        assert!(sentence_like(&json!({"読み": "よみ", "書き方": "良い", "語": [["よ", "良"], ["。", "い"]]})), "語の組の中も見る");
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
