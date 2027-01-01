//! 六徳 IME：先読み。手が止まったら、手元の AI に続きの文を2〜3本頼み、
//! 候補の窓の下に薄く出す。頼むのは先読みの係（`rittoku-sakiyomi.exe`）で、既定は切（係の設定で入れたときだけ）。
//!
//! ここはブリッジから見た口だけ。係とのやり取り（子のプロセス）は `SakiyomiChild`。

use std::time::Duration;

/// 係の答え：頼みの番号と、続きの文（2〜3本）
#[derive(Clone, PartialEq, Eq)]
pub struct SakiAnswer {
    pub req_id: u64,
    pub lines: Vec<String>,
}

impl std::fmt::Debug for SakiAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SakiAnswer({}, {} lines)", self.req_id, self.lines.len())
    }
}

/// 先読みの続きの文。記録（tsf.log）に字を出さないよう、Debug では本数だけを書く
#[derive(Clone, PartialEq, Eq)]
pub struct Lookahead(pub Vec<String>);

impl std::fmt::Debug for Lookahead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Lookahead({} lines)", self.0.len())
    }
}

pub trait SakiyomiClient {
    /// 手が止まってから頼むまでの間。None なら先読みは切（頼まない）
    fn wait(&self) -> Option<Duration>;
    /// 頼む（答えは待たない。`take_latest` で受ける）。`before` はアプリの前の字、`reading` はいまの読み
    fn dispatch(&self, req_id: u64, before: &str, reading: &str);
    /// 着いた答え（いちばん新しいもの1つ）
    fn take_latest(&self) -> Option<SakiAnswer>;
    /// 打ったとき（エンジンの答えのたび、先読みを入れているときだけ）に呼ぶ。係が起きていなければ起こし、モデルを温める
    /// （作者の選び B、母艦経由：係はそのアプリで初めて打ったときに起こす。起きていれば何もしない）
    fn wake(&self) {}
    /// 六徳 IME：打っている間（候補の窓が無いとき）も先読みの小窓を出すか（先読みの設定の while_typing。既定は入）
    fn while_typing(&self) -> bool {
        false
    }
}

/// 係の exe の名前（エンジンと同じフォルダーに置く）
pub const SAKIYOMI_EXE: &str = if cfg!(windows) { "rittoku-ime-sakiyomi.exe" } else { "rittoku-ime-sakiyomi" };
/// 名前を替える前の係（rittoku-ime にそろえた。移る間は前の名前も探す）
pub const SAKIYOMI_EXE_OLD: &str = if cfg!(windows) { "rittoku-sakiyomi.exe" } else { "rittoku-sakiyomi" };

/// 係の設定の置き場：`RITTOKU_SAKIYOMI_CONFIG`、試しの窓の中（RITTOKU_TRIAL=1）なら `%TEMP%\rittoku-trial\先読み.json`、
/// どちらでもなければ `%LOCALAPPDATA%\rittoku-ime\先読み.json`。試しのときに作者の設定を読まない。
/// 係にはここで決めた道を `RITTOKU_SAKIYOMI_CONFIG` で渡すので、係とフロントエンドは同じファイルを読む
pub fn settings_path() -> Option<std::path::PathBuf> {
    settings_path_from(
        std::env::var_os("RITTOKU_SAKIYOMI_CONFIG").map(Into::into),
        crate::config::trial_dir(),
        std::env::var_os("LOCALAPPDATA").map(Into::into),
    )
}

fn settings_path_from(
    explicit: Option<std::path::PathBuf>,
    trial_dir: Option<std::path::PathBuf>,
    local_app_data: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    explicit
        .or_else(|| trial_dir.map(|d| d.join("先読み.json")))
        .or_else(|| local_app_data.map(|l| l.join("rittoku-ime").join("先読み.json")))
}

/// 設定で入れてあれば、手が止まってから頼むまでの間（0.3秒より短くはしない）。無い・切・手元でない Ollama は None
pub fn read_settings(p: &std::path::Path) -> Option<Duration> {
    let s = std::fs::read_to_string(p).ok()?;
    let v: serde_json::Value = serde_json::from_str(s.trim_start_matches('\u{feff}')).ok()?;
    if v["enabled"].as_bool() != Some(true) {
        return None;
    }
    if !matches!(v["host"].as_str().unwrap_or("127.0.0.1"), "127.0.0.1" | "localhost") {
        return None;
    }
    Some(Duration::from_millis(v["wait_ms"].as_u64().unwrap_or(1200).max(300)))
}

/// 六徳 IME：先読みの設定の「打っている間も小窓を出す」（while_typing。無ければ入）
pub fn read_while_typing(p: &std::path::Path) -> bool {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(s.trim_start_matches('\u{feff}')).ok())
        .is_none_or(|v| v["while_typing"].as_bool() != Some(false))
}

/// 係の答えの1行から、続きの文のある答え
pub fn parse_answer(line: &str) -> Option<SakiAnswer> {
    let v: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    let lines: Vec<String> = v.get("lines")?.as_array()?.iter().filter_map(|l| l.as_str()).map(str::to_string).collect();
    if lines.is_empty() {
        return None;
    }
    Some(SakiAnswer { req_id: v.get("id")?.as_u64()?, lines })
}

/// 係（`rittoku-ime-sakiyomi.exe`）を子のプロセスとして起こし、1行ごとの JSON でやり取りする。
/// 起こすのは、そのアプリで初めて打ったとき（`wake`）。係は10分頼みが無ければ自分で止まり、次に打ったときに起こし直す
/// （作者の選び B、母艦経由。前は IME を読み込んだアプリごとに、打たなくても1本ずつ起きていた）
pub struct SakiyomiChild {
    exe: std::path::PathBuf,
    settings: std::path::PathBuf,
    notify: std::sync::Arc<std::sync::Mutex<crate::engine_client::Notify>>,
    running: std::sync::Mutex<Option<Running>>,
    latest: std::sync::Arc<std::sync::Mutex<Option<SakiAnswer>>>,
    /// 設定を読んだ時と、そのときの待つ間（打つたびに読まないよう、5秒ごとに読み直す）
    cached: std::sync::Mutex<Option<(std::time::Instant, Option<Duration>)>>,
    /// 起こせなかった時（打つたびに起こし直さないよう、1分あける）
    failed_at: std::sync::Mutex<Option<std::time::Instant>>,
}

/// 起きている係
struct Running {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    /// 答えを読む側が、管のとぎれ（係が止まった）を見たら false
    alive: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl SakiyomiChild {
    /// 起こせなかったあと、起こし直すまでの間
    const RETRY_AFTER: Duration = Duration::from_secs(60);

    /// 係を起こさずに用意する（起こすのは `wake` か、初めての頼み）
    pub fn new(exe: &std::path::Path, settings: std::path::PathBuf, notify: crate::engine_client::Notify) -> Self {
        Self {
            exe: exe.to_path_buf(),
            settings,
            notify: std::sync::Arc::new(std::sync::Mutex::new(notify)),
            running: std::sync::Mutex::new(None),
            latest: std::sync::Arc::new(std::sync::Mutex::new(None)),
            cached: std::sync::Mutex::new(None),
            failed_at: std::sync::Mutex::new(None),
        }
    }

    /// すぐに起こして温める
    pub fn spawn(exe: &std::path::Path, settings: std::path::PathBuf, notify: crate::engine_client::Notify) -> std::io::Result<Self> {
        let c = Self::new(exe, settings, notify);
        {
            let mut slot = c.running.lock().unwrap();
            c.start(&mut slot)?;
        }
        Ok(c)
    }

    /// いま起きているか（試しと記録のため）
    pub fn is_running(&self) -> bool {
        self.running.lock().unwrap().as_ref().is_some_and(|r| r.alive.load(std::sync::atomic::Ordering::SeqCst))
    }

    /// 係を起こし、温めを頼む（前の係が残っていれば片づけてから）
    fn start(&self, slot: &mut Option<Running>) -> std::io::Result<()> {
        use std::io::{BufRead, Write};
        use std::process::{Command, Stdio};
        *slot = None;
        let mut cmd = Command::new(&self.exe);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        // 係が別の道（作者の設定）を読まないよう、フロントエンドが決めた設定の道を渡す
        cmd.env("RITTOKU_SAKIYOMI_CONFIG", &self.settings);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn()?;
        let mut stdin = child.stdin.take().ok_or_else(|| std::io::Error::other("係の stdin が無い"))?;
        let stdout = child.stdout.take().ok_or_else(|| std::io::Error::other("係の stdout が無い"))?;
        let alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let (l, n, a) = (self.latest.clone(), self.notify.clone(), alive.clone());
        let reader = std::thread::Builder::new().name("rittoku-sakiyomi-reader".into()).spawn(move || {
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                match parse_answer(&line) {
                    Some(ans) => {
                        let id = ans.req_id;
                        crate::diagnostics::log(format!("sakiyomi answer id={id} lines={}", ans.lines.len()));
                        *l.lock().unwrap() = Some(ans);
                        (n.lock().unwrap())(id);
                    }
                    None => crate::diagnostics::log("sakiyomi no lines"),
                }
            }
            a.store(false, std::sync::atomic::Ordering::SeqCst);
            crate::diagnostics::log("sakiyomi stopped");
        });
        if let Err(e) = reader {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        crate::diagnostics::log("sakiyomi spawn");
        // 初めの1回の読み込みの遅れを、頼む前に済ませる
        if writeln!(stdin, "{}", serde_json::json!({"id": 0, "warm": true})).and_then(|_| stdin.flush()).is_err() {
            crate::diagnostics::log("sakiyomi write failed");
        }
        *slot = Some(Running { child, stdin, alive });
        Ok(())
    }

    /// 係が起きていなければ起こす。起きていれば（か起こせれば）true
    fn ensure(&self, slot: &mut Option<Running>) -> bool {
        if slot.as_ref().is_some_and(|r| r.alive.load(std::sync::atomic::Ordering::SeqCst)) {
            return true;
        }
        let mut failed = self.failed_at.lock().unwrap();
        if failed.is_some_and(|t| t.elapsed() < Self::RETRY_AFTER) {
            return false;
        }
        match self.start(slot) {
            Ok(()) => {
                *failed = None;
                true
            }
            Err(e) => {
                crate::diagnostics::log(format!("sakiyomi spawn failed: {e}"));
                *failed = Some(std::time::Instant::now());
                false
            }
        }
    }

    /// 頼みの1行を書く。係が止まっていれば起こしてから。書けなければ（止まった直後）、1回だけ起こし直して書く
    fn send(&self, line: &str) {
        use std::io::Write;
        let mut slot = self.running.lock().unwrap();
        for _ in 0..2 {
            if !self.ensure(&mut slot) {
                return;
            }
            let r = slot.as_mut().unwrap();
            if writeln!(r.stdin, "{line}").and_then(|_| r.stdin.flush()).is_ok() {
                return;
            }
            crate::diagnostics::log("sakiyomi write failed");
            r.alive.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

impl SakiyomiClient for SakiyomiChild {
    fn wait(&self) -> Option<Duration> {
        let mut c = self.cached.lock().unwrap();
        match *c {
            Some((at, w)) if at.elapsed() < Duration::from_secs(5) => w,
            _ => {
                let w = read_settings(&self.settings);
                *c = Some((std::time::Instant::now(), w));
                w
            }
        }
    }

    fn while_typing(&self) -> bool {
        // 答えを出す時だけ読む（打つたびには読まない）
        read_while_typing(&self.settings)
    }

    fn dispatch(&self, req_id: u64, before: &str, reading: &str) {
        let line = serde_json::json!({"id": req_id, "before": before, "reading": reading, "timeout_ms": 10000}).to_string();
        self.send(&line);
    }

    fn take_latest(&self) -> Option<SakiAnswer> {
        self.latest.lock().unwrap().take()
    }

    fn wake(&self) {
        let mut slot = self.running.lock().unwrap();
        self.ensure(&mut slot);
    }
}

/// 設定で先読みを入れてあり、エンジンの隣（か `module_dir`）に係の exe があれば、係の口を用意する（起こすのは打ったとき）。
/// どれか欠ければ None（先読みなし）
pub fn spawn_with_config(
    engine_exe: Option<&std::path::Path>,
    module_dir: Option<&std::path::Path>,
    notify: crate::engine_client::Notify,
) -> Option<Box<dyn SakiyomiClient>> {
    // 管理者のアプリでは先読みをしない（学習・予測・書き直しと同じ。係を管理者の権限で起こさず、打った字も渡さない）
    if crate::config::process_is_elevated() {
        return None;
    }
    let settings = settings_path()?;
    read_settings(&settings)?;
    let exe = engine_exe
        .and_then(|e| e.parent())
        .into_iter()
        .chain(module_dir)
        .flat_map(|d| [d.join(SAKIYOMI_EXE), d.join(SAKIYOMI_EXE_OLD)])
        .find(|p| p.is_file());
    let Some(exe) = exe else {
        crate::diagnostics::log(format!("sakiyomi off: {SAKIYOMI_EXE} not found"));
        return None;
    };
    crate::diagnostics::log("sakiyomi on");
    Some(Box::new(SakiyomiChild::new(&exe, settings, notify)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_never_reach_the_log() {
        let s = format!("{:?}", Lookahead(vec!["彼は扉を開けた。".into(), "雨が降った。".into()]));
        assert_eq!(s, "Lookahead(2 lines)");
    }

    /// 設定の道：渡された道が先、試しの窓の中なら仮の置き場、それ以外は作者の置き場（試しで作者の設定を読まない）
    #[test]
    fn a_trial_reads_the_settings_in_the_trial_place() {
        use std::path::PathBuf;
        let la = || Some(PathBuf::from("L"));
        let t = || Some(PathBuf::from("T"));
        assert_eq!(settings_path_from(None, None, la()), Some(PathBuf::from("L").join("rittoku-ime").join("先読み.json")));
        assert_eq!(settings_path_from(None, t(), la()), Some(PathBuf::from("T").join("先読み.json")));
        assert_eq!(settings_path_from(Some(PathBuf::from("E.json")), t(), la()), Some(PathBuf::from("E.json")));
        assert_eq!(settings_path_from(None, None, None), None);
    }

    /// 係の設定（`先読み.json`）：入れたときだけ待つ間を返す。無い・読めない・切・別の機械の Ollama は None（先読みなし）
    #[test]
    fn the_settings_turn_it_on_only_when_enabled_here() {
        let d = std::env::temp_dir().join(format!("rittoku-saki-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("先読み.json");
        assert_eq!(read_settings(&p), None, "無い");
        std::fs::write(&p, r#"{"enabled":false,"wait_ms":800}"#).unwrap();
        assert_eq!(read_settings(&p), None, "切");
        // 既定は切（D0118「非推奨機能として、デフォルトオフに」）：入れると書いてあるときだけ動く
        for old in ["{}", r#"{"model":"x","wait_ms":800}"#, r#"{"enabled":null}"#, r#"{"enabled":"true"}"#] {
            std::fs::write(&p, old).unwrap();
            assert_eq!(read_settings(&p), None, "{old}");
        }
        std::fs::write(&p, "\u{feff}{\"enabled\":true}").unwrap();
        assert_eq!(read_settings(&p), Some(Duration::from_millis(1200)), "既定の待つ間");
        std::fs::write(&p, r#"{"enabled":true,"wait_ms":50}"#).unwrap();
        assert_eq!(read_settings(&p), Some(Duration::from_millis(300)), "短すぎる間は 0.3秒に");
        std::fs::write(&p, r#"{"enabled":true,"host":"192.168.1.5"}"#).unwrap();
        assert_eq!(read_settings(&p), None, "手元でない Ollama");
        std::fs::write(&p, "壊れた").unwrap();
        assert_eq!(read_settings(&p), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 本物の係（novel-ime の rittoku-sakiyomi.exe）を、仮の Ollama・仮の札・仮の設定で起こし、頼みから答えまでを通す。
    /// 本物の Ollama・作者の設定・共通の札には触らない。
    /// `RITTOKU_SAKIYOMI_EXE=<exe> cargo test -p setsuna-core --release -- --ignored a_real_helper --nocapture`
    #[test]
    #[ignore]
    fn a_real_helper_answers_through_the_child_client() {
        use std::io::{BufRead, BufReader, Read, Write};
        let exe = std::path::PathBuf::from(std::env::var_os("RITTOKU_SAKIYOMI_EXE").unwrap_or_else(|| "rittoku-ime-sakiyomi.exe".into()));
        let d = std::env::temp_dir().join(format!("rittoku-saki-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; len];
                let _ = r.read_exact(&mut body);
                let out = serde_json::json!({"response": "傘の下で待った。\n骨が一本折れた。\n雨が強くなった。", "done": true}).to_string();
                let mut s = s;
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
            }
        });
        let settings = d.join("先読み.json");
        std::fs::write(&settings, r#"{"enabled":true,"lines":3,"wait_ms":1200}"#).unwrap();
        std::env::set_var("RITTOKU_SAKIYOMI_CONFIG", &settings);
        std::env::set_var("RITTOKU_OLLAMA_PORT", port.to_string());
        std::env::set_var("RITTOKU_OLLAMA_LOCK", d.join("lock"));
        // 頼みが無ければ係が止まるまでの間を、試しでは 1.5秒に
        std::env::set_var("RITTOKU_SAKIYOMI_IDLE_MS", "1500");
        let (tx, rx) = std::sync::mpsc::channel();
        let c = SakiyomiChild::new(&exe, settings, Box::new(move |id| { let _ = tx.send(id); }));
        assert!(!c.is_running(), "用意しただけでは起こさない");
        assert_eq!(c.wait(), Some(Duration::from_millis(1200)));
        c.wake();
        assert!(c.is_running(), "打ったときに起こす");
        c.dispatch(5, "雨の夜だった。", "かさの");
        assert_eq!(rx.recv_timeout(Duration::from_secs(15)).expect("答え"), 5);
        let a = c.take_latest().expect("続きの文");
        assert_eq!(a.lines.len(), 3, "{a:?}");
        assert!(c.take_latest().is_none(), "1回だけ");
        // 頼みが無ければ自分で止まり、次に頼んだときに起こし直す
        let t0 = std::time::Instant::now();
        while c.is_running() && t0.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(!c.is_running(), "頼みが無ければ止まる");
        c.dispatch(6, "雨の夜だった。", "かさの");
        assert!(c.is_running(), "起こし直す");
        assert_eq!(rx.recv_timeout(Duration::from_secs(15)).expect("答え"), 6);
        drop(c);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 係の答えの行：続きの文があれば (番号, 文)。飛ばした（off・busy・timeout など）・形が違うものは None
    #[test]
    fn answers_with_lines_are_kept_and_skips_are_not() {
        assert_eq!(parse_answer(r#"{"id":7,"lines":["傘の下で。","骨が折れた。"]}"#), Some(SakiAnswer { req_id: 7, lines: vec!["傘の下で。".into(), "骨が折れた。".into()] }));
        assert_eq!(parse_answer(r#"{"id":7,"skipped":"busy"}"#), None);
        assert_eq!(parse_answer(r#"{"id":7,"lines":[]}"#), None);
        assert_eq!(parse_answer(r#"{"id":8,"enabled":true,"lines":3,"wait_ms":1200}"#), None, "設定の問いの答え");
        assert_eq!(parse_answer("壊れた"), None);
    }
}
