//! 中継（Windows だけ）。IME の殻が起こす核は、モデルを読まずに、名前の決まった1つの「親」へ頼みを渡すだけにする。
//!
//! わけ：殻は、核の exe の場所・大きさ・時刻からパイプの名前を作る。その名前は、アプリの入力欄が IME を起こした最初の1回だけ決まる。
//! そのため核を入れ替えると、前から開いていたアプリは古い名前で核をもう1つ起こし、モデル（約 760MB）が2つ並ぶ（作者の機械で見た）。
//! 中継にすれば、名前がいくつあっても、モデルを持つのは親の1つだけになる。親の名前は exe によらない（利用者・モデル・変換の設定だけで決まる）。
//!
//! 親が無ければ、中継が親を起こす（同じ exe に `--hub` を付けて）。親が落ちたら、次の頼みで起こし直す。

use crate::compat::Args;
use anyhow::{bail, Context, Result};
use serde_json::json;
use setsuna_pipe::win::{self, Pipe};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// 親が起きるのを待つ長さ（モデルの読み込みは2〜3秒。殻は30秒待つ）
const HUB_WAIT: Duration = Duration::from_secs(25);

/// 親のパイプの名前：setsuna と同じ作り方で、exe の代わりに決まった字を入れる
pub fn hub_name(a: &Args) -> Result<String> {
    let user = win::user_sid().context("このプロセスのユーザー")?;
    let manifest = a.manifest.clone().context("--manifest が無い")?;
    // Store 版のアプリの中ではモデルの道が見えず canonicalize が失敗する。そのときは canonicalize と同じ形（\\?\ と \ 区切り）を字の上で作る
    let m = std::fs::canonicalize(&manifest).unwrap_or_else(|_| fake_canonical(&manifest));
    // 安全の直し（元の 3a15da4）：名前に、このログインの人（と AppContainer）だけが読める乱数を入れる。
    // 別のログインの人が先に同じ名前を取れないように。親も中継も Store 版のアプリの外で動くので、同じ置き場の鍵を読む
    let key = win::login_key(&user, true).context("このログインの鍵")?;
    // 名前を rittoku-ime にそろえる（前は novel-ime-hub）
    let n = setsuna_pipe::engine_pipe_name(&user, &key, &m, concat!("rittoku-ime-hub ", env!("CARGO_PKG_VERSION")), &a.raw_flags);
    Ok(n.replace("setsuna-engine-", "rittoku-ime-hub-"))
}

/// canonicalize が使えないときの、同じ形の道（`\\?\C:\…`。大文字小文字やリンクは直せないので、殻が渡す道がそのままの形のときだけ同じ名前になる）
pub fn fake_canonical(p: &std::path::Path) -> PathBuf {
    let abs = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let s = abs.to_string_lossy().replace('/', r"\");
    PathBuf::from(if s.starts_with(r"\\?\") { s } else { format!(r"\\?\{s}") })
}

struct Hub {
    name: String,
    user: String,
    exe: PathBuf,
    args: Vec<OsString>,
}

impl Hub {
    fn new(a: &Args) -> Result<Self> {
        let name = hub_name(a)?;
        let exe = std::env::current_exe().context("この exe の場所")?;
        let mut args: Vec<OsString> = vec!["serve".into(), "--manifest".into(), a.manifest.clone().unwrap_or_default().into()];
        args.extend(a.raw_flags.iter().map(OsString::from));
        // 名前には入れず、起こすときにだけ渡す（元の 030ad8d）
        for f in &a.resident {
            args.push("--resident".into());
            args.push(f.clone().into());
        }
        args.push("--pipe".into());
        args.push(name.clone().into());
        if let Some(l) = &a.log {
            args.push("--log".into());
            args.push(l.clone().into());
        }
        args.push(format!("--exit-after-secs={}", a.exit_after_secs).into());
        args.push("--hub".into());
        Ok(Self { name, user: win::user_sid()?, exe, args })
    }

    /// 親につなぎ、親の ready の行を受け取る。親が無ければ起こす
    fn connect(&self) -> Result<(BufReader<Pipe>, String)> {
        let deadline = Instant::now() + HUB_WAIT;
        let mut started: Option<u32> = None;
        loop {
            match Pipe::open(&self.name) {
                Ok(p) => {
                    let owner = p.owner_sid()?;
                    if owner != self.user {
                        bail!("{} は別の利用者のもの（{owner}）", self.name);
                    }
                    // 親が、この exe（中くらい以上の整合性）であることも確かめる。名前を先に取った別のプロセスへ、読みと文脈を渡さない
                    // （元の setsuna の客の trust_server と同じ）
                    win::trust_server(&p, &self.exe, &self.name).with_context(|| format!("{} の親を確かめられない", self.name))?;
                    let mut r = BufReader::new(p);
                    let mut line = String::new();
                    if r.read_line(&mut line)? > 0 {
                        return Ok((r, line.trim_end().to_string()));
                    }
                    // 親がちょうど止まるところだった：もう一度
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => match started {
                    None => {
                        let args: Vec<&std::ffi::OsStr> = self.args.iter().map(OsString::as_os_str).collect();
                        // Store 版のアプリの中にいるときは、起こし役を挟んで、親をその仕組みの外で起こす（crate::winproc）
                        if crate::winproc::in_package() {
                            let mut la: Vec<&std::ffi::OsStr> = vec![std::ffi::OsStr::new("--launch-outside")];
                            la.extend(args.iter().copied());
                            crate::winproc::spawn_breakaway(&self.exe, &la, self.exe.parent()).context("親の起こし役")?;
                            // 起こし役はすぐ終わるので、pid では待たない（パイプができるのを待つ）
                            started = Some(0);
                        } else {
                            let (pid, _) = win::spawn_detached(&self.exe, &args, self.exe.parent(), None)?;
                            started = Some(pid);
                        }
                    }
                    Some(pid) if pid != 0 && !win::is_running(pid) => {
                        // ほかの中継が同時に起こした親が先に名前を取ったときも、ここに来る。そのときは次の open でつながる
                        started = None;
                        if Instant::now() >= deadline {
                            bail!("親（pid {pid}）がパイプを作らずに止まった");
                        }
                    }
                    Some(_) => {}
                },
                Err(e) if win::is_busy(&e) => {
                    win::wait(&self.name, 250);
                }
                Err(e) => return Err(e).context("親のパイプ"),
            }
            if Instant::now() >= deadline {
                bail!("親が {HUB_WAIT:?} のうちに起きない");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

pub struct Relay {
    hub: Hub,
    conn: Option<BufReader<Pipe>>,
    watch: Watchdog,
}

impl Relay {
    fn new(hub: Hub, conn: BufReader<Pipe>) -> Self {
        let wait = answer_wait();
        let kill = Box::new(move |pid: u32| {
            crate::compat::note(&format!("親（pid {pid}）が {}秒答えないので止めた。次の頼みで起こし直す", wait.as_secs()));
            crate::winproc::kill(pid);
        });
        Self { hub, conn: Some(conn), watch: Watchdog::new(wait, kill) }
    }
}

fn error_line(line: &str, e: &anyhow::Error) -> String {
    let id = serde_json::from_str::<serde_json::Value>(line).ok().and_then(|v| v.get("id").and_then(|x| x.as_u64())).unwrap_or(0);
    json!({"id": id, "candidates": [], "candidate_scores": [], "engine_ms": 0.0, "error": format!("中継：{e:#}")}).to_string()
}

impl Relay {
    fn ask(&mut self, line: &str) -> Result<String> {
        let mut last = None;
        // 親が落ちていたら、つなぎ直して（起こし直して）もう1回
        for _ in 0..2 {
            if self.conn.is_none() {
                self.conn = Some(self.hub.connect()?.0);
            }
            let r = self.conn.as_mut().expect("上でつないだ");
            // 答えが締め切りまでに来なければ、番が親を止める（Watchdog）
            if let Ok(pid) = r.get_ref().server_pid() {
                self.watch.arm(pid);
            }
            let sent = {
                let mut w: &Pipe = r.get_ref();
                w.write_all(line.as_bytes()).and_then(|_| w.write_all(b"\n"))
            };
            let mut buf = String::new();
            let got = sent.and_then(|_| r.read_line(&mut buf));
            self.watch.disarm();
            match got {
                Ok(n) if n > 0 => return Ok(buf.trim_end().to_string()),
                Ok(_) => last = Some(anyhow::anyhow!("親が返事の前に切れた")),
                Err(e) => last = Some(e.into()),
            }
            self.conn = None;
        }
        Err(last.unwrap_or_else(|| anyhow::anyhow!("親に届かない")))
    }
}

impl setsuna_pipe::server::Service for Relay {
    fn handle(&mut self, line: &str) -> String {
        match self.ask(line) {
            Ok(s) => s,
            Err(e) => error_line(line, &e),
        }
    }
}

/// 殻が自分の子として起こしたとき（1行ごとの頼みを stdin で受ける）も、Store 版のアプリの中ではモデルを読めないので、親へ渡す
pub fn stdio(a: Args) -> Result<()> {
    let hub = Hub::new(&a)?;
    let (conn, ready) = hub.connect()?;
    let mut relay = Relay::new(hub, conn);
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "{ready}")?;
    out.flush()?;
    for line in BufReader::new(std::io::stdin().lock()).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let ans = setsuna_pipe::server::Service::handle(&mut relay, &line);
        writeln!(out, "{ans}")?;
        out.flush()?;
    }
    Ok(())
}

/// 殻の名前で待ち受け、頼みを親へ渡す
pub fn serve(a: Args) -> Result<()> {
    let pipe = a.pipe.clone().context("--pipe が無い")?;
    let user = win::user_sid().context("このプロセスのユーザー")?;
    let exit_after = Duration::from_secs(a.exit_after_secs);
    let log = a.log.clone();
    let hub = Hub::new(&a)?;
    // 元の受け口を包み直したもの（サンドボックスの客の確定の知らせを止める。セキュリティの確かめ 5）
    crate::pipe_guard::serve(
        setsuna_pipe::server::ServeOptions { pipe_name: pipe, user_sid: user, idle_after: exit_after, exit_after, log, label: "novel-ime-core 中継" },
        move || {
            let (conn, ready) = hub.connect()?;
            Ok((Relay::new(hub, conn), ready))
        },
    )
}

/// 親の答えを待つ番。頼みを渡すたびに親の pid と締め切りを置き、
/// 締め切りを過ぎても答えが来なければ、親が固まったとみなして止める。止まった親のパイプは切れるので、
/// 中継はいつもの「親が落ちた」道で起こし直す（ほかのアプリの中継も、次の頼みで新しい親へつなぎ直す）。
pub struct Watchdog {
    armed: std::sync::Arc<std::sync::Mutex<Option<(Instant, u32)>>>,
    wait: Duration,
}

impl Watchdog {
    pub fn new(wait: Duration, kill: Box<dyn Fn(u32) + Send>) -> Self {
        let armed = std::sync::Arc::new(std::sync::Mutex::new(None::<(Instant, u32)>));
        let weak = std::sync::Arc::downgrade(&armed);
        let tick = (wait / 4).clamp(Duration::from_millis(10), Duration::from_millis(250));
        std::thread::spawn(move || loop {
            std::thread::sleep(tick);
            let Some(armed) = weak.upgrade() else { return };
            let due = {
                let mut a = armed.lock().unwrap();
                match *a {
                    Some((at, pid)) if Instant::now() >= at => {
                        *a = None;
                        Some(pid)
                    }
                    _ => None,
                }
            };
            if let Some(pid) = due {
                kill(pid);
            }
        });
        Self { armed, wait }
    }

    /// 親（pid）へ頼みを渡すところ
    pub fn arm(&self, pid: u32) {
        *self.armed.lock().unwrap() = Some((Instant::now() + self.wait, pid));
    }

    /// 答えが来た（または切れた）
    pub fn disarm(&self) {
        *self.armed.lock().unwrap() = None;
    }
}

/// 親の答えを待つ長さ（既定 60秒。試しは NOVEL_IME_HUB_ANSWER_SECS で縮める）
pub fn answer_wait() -> Duration {
    let secs = crate::paths::var("NOVEL_IME_HUB_ANSWER_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(60u64);
    Duration::from_secs(secs.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn dog(ms: u64) -> (Watchdog, Arc<Mutex<Vec<u32>>>) {
        let killed = Arc::new(Mutex::new(Vec::new()));
        let k = killed.clone();
        (Watchdog::new(Duration::from_millis(ms), Box::new(move |pid| k.lock().unwrap().push(pid))), killed)
    }

    #[test]
    fn a_parent_that_does_not_answer_in_time_is_stopped() {
        let (w, killed) = dog(60);
        w.arm(4242);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(*killed.lock().unwrap(), vec![4242]);
        // 一度だけ
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(killed.lock().unwrap().len(), 1);
    }

    #[test]
    fn an_answer_in_time_stops_nothing() {
        let (w, killed) = dog(200);
        for _ in 0..5 {
            w.arm(7);
            std::thread::sleep(Duration::from_millis(40));
            w.disarm();
        }
        std::thread::sleep(Duration::from_millis(400));
        assert!(killed.lock().unwrap().is_empty());
    }

    #[test]
    fn the_wait_defaults_to_a_minute() {
        if crate::paths::var_os("NOVEL_IME_HUB_ANSWER_SECS").is_none() {
            assert_eq!(answer_wait(), Duration::from_secs(60));
        }
    }
}
