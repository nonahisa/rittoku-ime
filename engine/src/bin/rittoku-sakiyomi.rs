//! 六徳 IME の先読みの係。
//!
//! IME の横で動き、打っている所の先の文を、筋の違う2〜3本、手元の Ollama に頼んで返す。
//! 形は2つ（設定の `mode`）：`lines`（既定。続きの文を2〜3行書かせる）と `words`（予測の形。次の片の確率の上位を
//! 語の切れ目まで伸ばし、確率の順に3〜5個。似た句〔片方がもう片方を含む〕はまとめる）
//! - **既定は切**。設定 `%LOCALAPPDATA%\rittoku-ime\先読み.json`（`{"enabled":false,"model":…,"lines":2〜3,"wait_ms":1200}`）で作者が入れたときだけ頼む。
//!   設定が無い・読めないときは切。頼むたびに読み直す（設定のアプリで切ると、次の頼みから止まる）
//! - 頼む先は 127.0.0.1（か localhost）の Ollama だけ。設定に別の `host` があれば頼まない。クラウドへの道は無い
//! - Ollama は共通の札（`%TEMP%\novelai-ollama.lock`。novel-ai-assistant のスキル ai-bench「手元のAIの札」）で1つずつ使う。
//!   札は mkdir で取り、`owner.txt` を書き、1回頼み終えたら返す。ほかが持っていれば待たずに `busy`（打っている人を待たせない）。
//!   90分より古い札は放置とみなして外してよい（同じ決まり）。ほかのモデルを下ろすことはしない（測りの側の決まり）
//! - パスワード欄（`private: true`）では頼まない
//! - 打った字・答えはどこにも書かない。標準エラーには id・ms・本数・飛ばした理由だけ
//! - 遅い（`timeout_ms` を過ぎた）・つながらないときは、出さないだけで、係は止まらない
//!
//! 話し方：標準入出力で1行ごとの JSON。
//! - 頼み `{"id", "before", "reading", "n", "timeout_ms", "private"?}` → 答え `{"id", "lines": [...]}` か `{"id", "skipped": "off|busy|unreachable|timeout"}`
//! - 温める `{"id", "warm": true}` → `{"id", "warmed": true}`（IME が係を起こしたときに1回。モデルを読み込むだけ）
//! - 10分頼みが無ければ自分で止まる（作者の選び B。IME は、そのアプリで初めて打ったときに起こし、止まっていれば次に打ったときに起こし直す）
//! - 先回り：打つたびに頼み直されるので、あとから続きの頼みが来ていれば、前の頼みは伸ばす途中でやめて
//!   `{"id", "skipped": "stale"}` を返す。Ollama には `keep_alive` 30分を渡し、書いている間はモデルを下ろさせない
//! - 設定の問い `{"id", "config": true}` → `{"id", "enabled", "lines", "wait_ms", "mode"}`（予測の形では `lines` は句の数）（手が止まってから頼むまでの間は、呼ぶ側が `wait_ms` で数える）
//!
//! 試し：（仮の Ollama。番号は `RITTOKU_OLLAMA_PORT`、設定は `RITTOKU_SAKIYOMI_CONFIG`、札は `RITTOKU_OLLAMA_LOCK` で差し替える）

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, Read, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

const DEFAULT_PORT: u16 = 11434;
const STALE: Duration = Duration::from_secs(90 * 60);
/// 手元の推論エンジン Strata の口（載せている間ずっと GPU を持つので、そのあいだ Ollama のモデルは読み込めない）
const STRATA_PORT: u16 = 47831;
/// Strata へつなぐのを待つ長さ。居なければ、閉じた番号へのつなぎ直しでこの長さだけ待つので短く
const STRATA_CONNECT: Duration = Duration::from_millis(60);
/// つながったあと、答えを待つ長さ（字を作っている間は遅いことがある）
const STRATA_WAIT: Duration = Duration::from_millis(300);
/// 見た答えを使い回す長さ（打つたびに見直さない）
const STRATA_EVERY: Duration = Duration::from_secs(5);
/// Ollama にモデルを置いておかせる間（書いている間は下ろさせない）
const KEEP_ALIVE: &str = "30m";

struct Cfg {
    enabled: bool,
    model: String,
    lines: usize,
    wait_ms: u64,
    host_ok: bool,
    /// 予測の形（`"mode":"words"`）か。ほかの値・無いときは文の形
    words: bool,
    /// 予測の形で出す句の数（3〜5、既定 5）
    word_count: usize,
}

fn cfg_path() -> PathBuf {
    if let Some(p) = std::env::var_os("RITTOKU_SAKIYOMI_CONFIG") {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("rittoku-ime").join("先読み.json")
}

fn read_cfg() -> Cfg {
    let v = std::fs::read_to_string(cfg_path())
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or(json!({}));
    let host = v["host"].as_str().unwrap_or("127.0.0.1");
    Cfg {
        enabled: v["enabled"].as_bool().unwrap_or(false),
        model: v["model"].as_str().unwrap_or("gemma4:e4b").to_string(),
        lines: v["lines"].as_u64().unwrap_or(3).clamp(2, 3) as usize,
        wait_ms: v["wait_ms"].as_u64().unwrap_or(1200),
        host_ok: matches!(host, "127.0.0.1" | "localhost"),
        words: v["mode"].as_str() == Some("words"),
        word_count: v["words"].as_u64().unwrap_or(5).clamp(3, 5) as usize,
    }
}

fn port() -> u16 {
    std::env::var("RITTOKU_OLLAMA_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(DEFAULT_PORT)
}

fn lock_path() -> PathBuf {
    if let Some(p) = std::env::var_os("RITTOKU_OLLAMA_LOCK") {
        return PathBuf::from(p);
    }
    std::env::temp_dir().join("novelai-ollama.lock")
}

/// 共通の札。持っている間だけ Ollama に頼む。落とすと返す
struct Lock(PathBuf);
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn take_lock(model: &str) -> Option<Lock> {
    let p = lock_path();
    if std::fs::create_dir(&p).is_err() {
        // 90分より古い札は放置とみなして外す（ai-bench の決まり）
        let age = std::fs::metadata(&p).and_then(|m| m.modified()).ok().and_then(|t| SystemTime::now().duration_since(t).ok());
        if !age.is_some_and(|a| a > STALE) {
            return None;
        }
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir(&p).ok()?;
    }
    let _ = std::fs::write(p.join("owner.txt"), format!("六徳 IME 先読みの係 {model} {}\n", chrono::Local::now().to_rfc3339()));
    Some(Lock(p))
}

/// `/v1/models` の答えに、Strata が載せているモデルがあるか。形は `{"data":[{"owned_by":"strata","status":{"value":"loaded"}}]}`。
/// ほかのサーバーの行・状態の分からない行は数えない（統合の `core/localAiPeerLoad.ts` と同じ決まり）
fn strata_loaded(v: &Value) -> bool {
    v["data"].as_array().is_some_and(|rows| {
        rows.iter().any(|r| r["owned_by"].as_str().is_some_and(|o| o.eq_ignore_ascii_case("strata")) && r["status"]["value"].as_str() == Some("loaded"))
    })
}

/// Strata がモデルを載せているか。127.0.0.1 だけに、短く訊く。
/// つながらない・Strata でないものが答えたときは載っていないとみなす。つながったのに答えが遅い・鍵が要ると断られたときは、
/// 載っているほうに倒す（GPU を取り合うより、先読みを休む）
fn strata_busy() -> bool {
    static SEEN: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, busy)) = *seen {
        if at.elapsed() < STRATA_EVERY {
            return busy;
        }
    }
    let port = std::env::var("RITTOKU_STRATA_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(STRATA_PORT);
    let up = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), STRATA_CONNECT).is_ok();
    let busy = up
        && match request(port, "GET", "/v1/models", "", Instant::now() + STRATA_WAIT) {
            Ok(v) => strata_loaded(&v),
            Err(Fail::Timeout | Fail::Denied) => true,
            Err(_) => false,
        };
    *seen = Some((Instant::now(), busy));
    busy
}

enum Fail {
    Unreachable,
    Timeout,
    /// 鍵が要ると断られた（401・403）
    Denied,
    /// あとから続きの頼みが来た
    Stale,
}

/// 127.0.0.1 の Ollama の /api/generate へ1回だけ頼み、答えの文字を返す（文の形）
fn generate(model: &str, prompt: &str, deadline: Instant) -> Result<String, Fail> {
    // 考える片を使わせない（gemma4:e4b は考える片で num_predict を使い切り、答えが空になった）
    let body = json!({"model": model, "prompt": prompt, "stream": false, "think": false, "keep_alive": KEEP_ALIVE, "options": {"num_predict": 160, "temperature": 0.8}});
    Ok(post(&body, deadline)?["response"].as_str().unwrap_or("").to_string())
}

/// 127.0.0.1 の Ollama の /api/generate へ1回だけ頼み、答えの JSON を返す
fn post(body: &Value, deadline: Instant) -> Result<Value, Fail> {
    request(port(), "POST", "/api/generate", &body.to_string(), deadline)
}

/// 答えを、頭に書かれた長さ（Content-Length）の分まで読み終えたか。長さが書かれていなければ、閉じられるまで分からない
fn whole(buf: &[u8]) -> bool {
    let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..i]).to_ascii_lowercase();
    let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok());
    len.is_some_and(|n| buf.len() >= i + 4 + n)
}

/// 127.0.0.1 の `port` へ1回だけ頼み、答えの JSON を返す
fn request(port: u16, method: &str, path: &str, body: &str, deadline: Instant) -> Result<Value, Fail> {
    let left = |d: Instant| d.saturating_duration_since(Instant::now());
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    // 127.0.0.1 で動いていれば、つなぐのはすぐ済む。つなげずに時間が過ぎたら（Windows は閉じた番号へ2秒ほど試し直す）、動いていないとみなす
    let mut s = TcpStream::connect_timeout(&addr, left(deadline).max(Duration::from_millis(1))).map_err(|_| Fail::Unreachable)?;
    let head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.set_write_timeout(Some(left(deadline).max(Duration::from_millis(1))));
    s.write_all(head.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).map_err(|_| Fail::Unreachable)?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let rest = left(deadline);
        if rest.is_zero() {
            return Err(Fail::Timeout);
        }
        let _ = s.set_read_timeout(Some(rest));
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                // 長さの分を読み終えたら、相手が接続を閉じるのを待たない
                if whole(&buf) {
                    break;
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Err(Fail::Timeout),
            Err(_) => return Err(Fail::Unreachable),
        }
    }
    let text = String::from_utf8_lossy(&buf).to_string();
    let (headers, body) = text.split_once("\r\n\r\n").ok_or(Fail::Unreachable)?;
    let code = headers.split_whitespace().nth(1).unwrap_or_default();
    if headers.starts_with("HTTP/1.") && matches!(code, "401" | "403") {
        return Err(Fail::Denied);
    }
    if !headers.starts_with("HTTP/1.") || code != "200" {
        return Err(Fail::Unreachable);
    }
    let body = if headers.to_ascii_lowercase().contains("transfer-encoding: chunked") { unchunk(body) } else { body.to_string() };
    serde_json::from_str(&body).map_err(|_| Fail::Unreachable)
}

/// 予測の形で、句を止める字（読点・句点・改行・かぎかっこ）
const STOPS: [&str; 6] = ["、", "。", "\n", "「", "」", "！"];
/// 予測の形の1つの句の字の数の上限
const WORD_CHARS: usize = 24;
/// 予測の形で、次の片の上位をいくつ見るか
const TOPS: u64 = 12;

/// 伸ばさない片：空・字の途中（U+FFFD）・字の無い記号だけ
fn junk(t: &str) -> bool {
    let t = t.trim();
    t.is_empty() || t.contains('\u{fffd}') || !t.chars().any(char::is_alphanumeric)
}

/// 最初の頼みの答えから、次の片の上位を（片, 対数確率）で、確率の高い順に
fn tops(v: &Value) -> Vec<(String, f64)> {
    let mut out: Vec<(String, f64)> = v["logprobs"][0]["top_logprobs"]
        .as_array()
        .map(|a| a.iter().filter_map(|t| Some((t["token"].as_str()?.to_string(), t["logprob"].as_f64()?))).collect())
        .unwrap_or_default();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out
}

/// 片と伸ばした続きから句を作る（前後の空白を落とし、止める字の手前まで、WORD_CHARS 字まで）
fn phrase(token: &str, rest: &str) -> String {
    let mut s = format!("{token}{rest}");
    if let Some(i) = STOPS.iter().filter_map(|c| s.find(c)).min() {
        s.truncate(i);
    }
    s.trim().chars().take(WORD_CHARS).collect()
}

/// 似た句か：片方がもう片方を含む（「立ち上がった」と「ゆっくりと立ち上がった」）か、
/// 続いて同じ字が3字以上、短い方の半分以上ある（「立ち上がり」と「ゆっくりと立ち上がった」）
fn similar(a: &str, b: &str) -> bool {
    if a.contains(b) || b.contains(a) {
        return true;
    }
    let (x, y): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut best = 0;
    let mut prev = vec![0usize; y.len() + 1];
    for &cx in &x {
        let mut cur = vec![0usize; y.len() + 1];
        for (j, &cy) in y.iter().enumerate() {
            if cx == cy {
                cur[j + 1] = prev[j] + 1;
                best = best.max(cur[j + 1]);
            }
        }
        prev = cur;
    }
    best >= 3 && best * 2 >= x.len().min(y.len())
}

/// 予測の形：次の片の上位を取り、それぞれを語の切れ目まで伸ばして、確率の順に `n` 個（似た句はまとめ、確率の高い方を残す）。
/// 伸ばす途中で時間が尽きたら、それまでの句を返す（1つも無ければ timeout）
fn predict(model: &str, text: &str, n: usize, deadline: Instant, stale: &dyn Fn() -> bool) -> Result<Vec<String>, Fail> {
    let first = json!({"model": model, "prompt": text, "raw": true, "stream": false, "logprobs": true, "top_logprobs": TOPS,
        "keep_alive": KEEP_ALIVE, "options": {"num_predict": 1, "temperature": 0}});
    let cands = tops(&post(&first, deadline)?);
    let mut kept: Vec<String> = Vec::new();
    for (tok, _) in cands.iter().filter(|(t, _)| !junk(t)) {
        if kept.len() >= n {
            break;
        }
        // あとから続きの頼みが来ていれば、伸ばすのをやめる（先回りで頼み直されたので、この答えはもう出ない）
        if stale() {
            return Err(Fail::Stale);
        }
        let ext = json!({"model": model, "prompt": format!("{text}{tok}"), "raw": true, "stream": false,
            "keep_alive": KEEP_ALIVE, "options": {"num_predict": 6, "temperature": 0, "stop": STOPS}});
        let rest = match post(&ext, deadline) {
            Ok(v) => v["response"].as_str().unwrap_or("").to_string(),
            Err(Fail::Timeout) if !kept.is_empty() => break,
            Err(e) => return Err(e),
        };
        let p = phrase(tok, &rest);
        if !p.is_empty() && !kept.iter().any(|k| similar(k, &p)) {
            kept.push(p);
        }
    }
    Ok(kept)
}

fn unchunk(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((size, after)) = rest.split_once("\r\n") {
        let Ok(n) = usize::from_str_radix(size.trim(), 16) else { break };
        if n == 0 || after.len() < n {
            break;
        }
        out.push_str(&after[..n]);
        rest = after[n..].trim_start_matches("\r\n");
    }
    out
}

/// モデルの印（`<|channel|>` のような `<|…|>`）を落とす
fn strip_markers(s: &str) -> String {
    // 「<|channel|>final<|message|>本文」の形では、印の間の言葉（final）も落とし、最後の <|message|> の後ろだけを使う
    let s = s.rsplit_once("<|message|>").map_or(s, |(_, after)| after);
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("<|") {
        out.push_str(&rest[..i]);
        match rest[i..].find("|>") {
            Some(j) => rest = &rest[i + j + 2..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// 答えを1本ずつに分ける（モデルの印・番号・記号の頭は落とす）
fn split_lines(text: &str, n: usize) -> Vec<String> {
    strip_markers(text)
        .lines()
        .map(|l| l.trim().trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | ')' | '）' | '・' | '-' | '*' | '．' | '、')).trim())
        .filter(|l| !l.is_empty())
        .take(n)
        .map(String::from)
        .collect()
}

fn prompt(before: &str, reading: &str, n: usize) -> String {
    format!(
        "次の文章の続きを、筋の違う{n}通り考え、それぞれ1行（40字まで）で書いてください。番号・説明・かぎかっこの外の注釈は付けず、{n}行だけを返してください。\n\n文章：{before}{reading}"
    )
}

/// 続きの頼み（設定の問い・温めるではない）か
fn is_ask(req: &Value) -> bool {
    req["config"].as_bool() != Some(true) && req["warm"].as_bool() != Some(true)
}

fn answer(req: &Value, stale: &dyn Fn() -> bool) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let t0 = Instant::now();
    let cfg = read_cfg();
    if req["config"].as_bool() == Some(true) {
        let lines = if cfg.words { cfg.word_count } else { cfg.lines };
        let mode = if cfg.words { "words" } else { "lines" };
        return json!({"id": id, "enabled": cfg.enabled && cfg.host_ok, "lines": lines, "wait_ms": cfg.wait_ms, "mode": mode});
    }
    let skip = |why: &str| {
        eprintln!("{}", json!({"id": id, "ms": t0.elapsed().as_millis() as u64, "skipped": why}));
        json!({"id": id, "skipped": why})
    };
    if !cfg.enabled || !cfg.host_ok || req["private"].as_bool() == Some(true) {
        return skip("off");
    }
    if strata_busy() {
        return skip("busy");
    }
    if req["warm"].as_bool() == Some(true) {
        let Some(_lock) = take_lock(&cfg.model) else {
            return skip("busy");
        };
        // 空の頼みで、モデルを読み込ませるだけ（字は作らない）
        let body = json!({"model": cfg.model, "prompt": "", "stream": false, "keep_alive": KEEP_ALIVE});
        return match post(&body, t0 + Duration::from_secs(60)) {
            Ok(_) => {
                eprintln!("{}", json!({"id": id, "ms": t0.elapsed().as_millis() as u64, "warmed": true}));
                json!({"id": id, "warmed": true})
            }
            Err(Fail::Timeout) => skip("timeout"),
            Err(_) => skip("unreachable"),
        };
    }
    if stale() {
        return skip("stale");
    }
    let n = if cfg.words {
        req["n"].as_u64().map(|n| n as usize).unwrap_or(cfg.word_count).clamp(3, 5).min(cfg.word_count)
    } else {
        req["n"].as_u64().map(|n| n as usize).unwrap_or(cfg.lines).clamp(2, 3).min(cfg.lines.max(2))
    };
    let timeout = Duration::from_millis(req["timeout_ms"].as_u64().unwrap_or(3000).clamp(100, 30_000));
    let Some(_lock) = take_lock(&cfg.model) else {
        return skip("busy");
    };
    let (before, reading) = (req["before"].as_str().unwrap_or(""), req["reading"].as_str().unwrap_or(""));
    let got = if cfg.words {
        predict(&cfg.model, &format!("{before}{reading}"), n, t0 + timeout, stale)
    } else {
        generate(&cfg.model, &prompt(before, reading, n), t0 + timeout).map(|text| split_lines(&text, n))
    };
    match got {
        Ok(lines) => {
            eprintln!("{}", json!({"id": id, "ms": t0.elapsed().as_millis() as u64, "lines": lines.len()}));
            json!({"id": id, "lines": lines})
        }
        Err(Fail::Timeout) => skip("timeout"),
        Err(Fail::Unreachable | Fail::Denied) => skip("unreachable"),
        Err(Fail::Stale) => skip("stale"),
    }
}

/// 読んだ頼みの列（読むのは別のスレッド。頼みを処理している間も、あとから来た頼みが見える）。None は読み終わり
type Queue = Arc<(Mutex<(VecDeque<Option<Value>>, bool)>, Condvar)>;

/// 頼みが無ければ自分で止まるまでの間（作者の選び B、母艦経由：10分）。試しでは `RITTOKU_SAKIYOMI_IDLE_MS` で短くする。
/// 止まるのは頼みと頼みの間だけ（札を持ったまま止まらない）。IME の側は、次に打ったときに起こし直す
fn idle_limit() -> Duration {
    std::env::var("RITTOKU_SAKIYOMI_IDLE_MS")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_secs(10 * 60))
}

fn main() {
    let idle = idle_limit();
    let q: Queue = Arc::new((Mutex::new((VecDeque::new(), false)), Condvar::new()));
    let reader = q.clone();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let item = serde_json::from_str::<Value>(&line).ok();
            let (m, cv) = &*reader;
            m.lock().unwrap().0.push_back(item);
            cv.notify_one();
        }
        let (m, cv) = &*reader;
        m.lock().unwrap().1 = true;
        cv.notify_one();
    });
    let mut out = std::io::stdout();
    loop {
        let item = {
            let (m, cv) = &*q;
            let mut g = m.lock().unwrap();
            loop {
                if let Some(it) = g.0.pop_front() {
                    break it;
                }
                if g.1 {
                    return;
                }
                let (next, waited) = cv.wait_timeout(g, idle).unwrap();
                g = next;
                if waited.timed_out() && g.0.is_empty() {
                    eprintln!("{}", json!({"idle_exit_ms": idle.as_millis() as u64}));
                    return;
                }
            }
        };
        // あとに続きの頼みが待っていれば、この頼みは古い
        let stale = || q.0.lock().unwrap().0.iter().any(|it| it.as_ref().is_some_and(is_ask));
        let reply = match item {
            Some(req) => answer(&req, &stale),
            None => {
                eprintln!("{}", json!({"error": "頼みが JSON でない"}));
                json!({"id": null, "error": "頼みが JSON でない"})
            }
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
    fn lines_lose_their_numbers_and_stop_at_n() {
        assert_eq!(split_lines("1. 彼は扉を開けた。\n\n2) 雨が降った。\n・三本目\n四本目", 3), vec!["彼は扉を開けた。", "雨が降った。", "三本目"]);
    }

    #[test]
    fn prediction_pieces_skip_broken_and_symbol_tokens() {
        assert!(junk("") && junk(" ") && junk("\u{fffd}") && junk("、") && junk("「"));
        assert!(!junk("立ち") && !junk("その") && !junk("A"));
        let v = json!({"logprobs": [{"top_logprobs": [{"token": "b", "logprob": -2.0}, {"token": "a", "logprob": -1.0}]}]});
        assert_eq!(tops(&v), vec![("a".to_string(), -1.0), ("b".to_string(), -2.0)]);
        assert!(tops(&json!({})).is_empty());
    }

    #[test]
    fn a_phrase_stops_at_punctuation_and_similar_ones_are_merged() {
        assert_eq!(phrase("立ち", "上がった。そして"), "立ち上がった");
        assert_eq!(phrase(" その", "場を、"), "その場を");
        assert_eq!(phrase("あ", &"い".repeat(40)).chars().count(), WORD_CHARS);
        assert!(similar("立ち上がった", "ゆっくりと立ち上がった"));
        assert!(similar("ゆっくりと立ち上がった", "立ち上がった"));
        assert!(!similar("古本屋の軒下から立ち上がり", "古本屋の扉を開けた"));
        // 本物の Ollama で並んだもの：語尾だけ違う・言い足しただけの句もまとめる
        assert!(similar("ゆっくりと立ち上がった", "立ち上がり"));
        assert!(similar("店の扉を開けて中へ入った", "ゆっくりと店の扉を開けた"));
        assert!(!similar("本を抱えて店を出た", "重い足取りで店を出た"), "同じ結びでも、することが違えば残す");
        assert!(!similar("その場を離れた", "扉を開けた"));
    }

    #[test]
    fn model_markers_are_dropped_from_lines() {
        assert_eq!(split_lines("<|channel|>final<|message|> 雨が止んだ。\n店を出た。", 3), vec!["雨が止んだ。", "店を出た。"]);
        assert_eq!(split_lines("<|channel|>final<|message|>", 3), Vec::<String>::new());
    }

    #[test]
    fn only_a_model_strata_holds_makes_it_busy() {
        let rows = |r: Value| strata_loaded(&json!({"data": [r]}));
        assert!(rows(json!({"id": "q", "owned_by": "strata", "status": {"value": "loaded"}})));
        assert!(!rows(json!({"id": "q", "owned_by": "strata", "status": {"value": "unloaded"}})));
        assert!(!rows(json!({"id": "q", "owned_by": "strata"})), "状態が分からない行は数えない");
        assert!(!rows(json!({"id": "q", "owned_by": "llamacpp", "status": {"value": "loaded"}})), "ほかのサーバー");
        assert!(!strata_loaded(&json!({"error": "no"})));
    }

    #[test]
    fn an_answer_is_whole_at_its_stated_length() {
        assert!(!whole(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n"));
        assert!(!whole(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nabc"));
        assert!(whole(b"HTTP/1.1 200 OK\r\ncontent-length: 4\r\n\r\nabcd"));
        assert!(!whole(b"HTTP/1.1 200 OK\r\n\r\nabcd"), "長さが無ければ、閉じられるまで待つ");
    }

    #[test]
    fn chunked_bodies_are_joined() {
        assert_eq!(unchunk("3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n"), "abcde");
    }
}
