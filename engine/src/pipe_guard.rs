//! エンジンのパイプの受け口を、元の setsuna-ime の `setsuna_pipe::server`（MIT）に倣って手元で包み直したもの（
//! いまは確定の知らせだけを止める）。
//!
//! 元の受け口は、頼みの行だけをサービスに渡し、どの客から来たかを渡さない。元のパイプは AppContainer と低い整合性の客もつなげる
//! （Store 版のアプリ・スタートメニューの検索の中の IME がエンジンに届くため）。そのため、サンドボックスの中のアプリが、
//! 偽の確定の知らせ（`notice`）を送り、それが連携アプリ（統合小説執筆環境）へ渡りえた。
//!
//! ここでは、つないできた客ごとに、その客のプロセスが AppContainer か・整合性が中より低いかを1度だけ見て、そうなら（または見られなければ）
//! その客の確定の知らせを、サービスへ渡さずに `{"id":N,"ok":true}` で答える（フロントエンドは知らせの答えを待たないので、ふるまいは替わらない）。
//! 候補の頼みは今までどおり渡す。パイプの守り（SDDL・遠くの客を断る・一度につなげる数・1行の長さ）、ready の行、打たない間の扱い、
//! 客がいなくなったら終わる所は、元と同じにした。
//!
//! 元のファイルには手を入れない（構造の整理の方針）。元の版を上げたときは、元の server.rs・win.rs の Pipe と見比べる。

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::{json, Value};
use setsuna_pipe::server::{Service, ServeOptions, MAX_CLIENTS, MAX_LINE};

/// 客が確定の知らせを送ってよいか。AppContainer でなく、整合性が中（SECURITY_MANDATORY_MEDIUM_RID）以上のときだけ
pub fn may_send_notices(app_container: bool, integrity_rid: u32) -> bool {
    !app_container && integrity_rid >= 0x2000
}

/// 頼みの行を、サービスへ渡す前に見る。止める行なら、その答えを返す（知らせの答えの形は `compat::Engine::notice` と同じ）
pub fn gate(line: &str, trusted: bool) -> Option<String> {
    if trusted {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    if v.get("notice").is_some_and(|n| !n.is_null()) {
        let id = v.get("id").and_then(Value::as_u64).unwrap_or(0);
        return Some(json!({"id": id, "ok": true}).to_string());
    }
    None
}

static LOG: OnceLock<(&'static str, Option<Mutex<std::fs::File>>)> = OnceLock::new();
const LOG_LIMIT: u64 = 4 << 20;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 受け口の記録（元の `say` と同じ形の行）
pub fn say(message: impl std::fmt::Display) {
    let (label, file) = match LOG.get() {
        Some((label, file)) => (*label, file.as_ref()),
        None => ("serve", None),
    };
    let line = format!("{label} pid={}: {message}", std::process::id());
    match file {
        Some(file) => {
            let _ = lock(file).write_all(format!("{line}\n").as_bytes());
        }
        None => eprintln!("{line}"),
    }
}

fn open_log(path: &Path) -> Option<std::fs::File> {
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        let _ = std::fs::rename(path, &old);
    }
    std::fs::OpenOptions::new().create(true).append(true).open(path).ok()
}

// 安全の直し（元の 3a15da4）：このサーバーの pid の証しの印。
// 相手のプロセスを見られない客（AppContainer の中の IME）は、印が指すサーバーとだけ話す
static PROOF: OnceLock<PathBuf> = OnceLock::new();

fn drop_proof() {
    if let Some(path) = PROOF.get() {
        setsuna_pipe::win::remove_proof(path);
    }
}

struct Job {
    line: String,
    reply: mpsc::Sender<String>,
}

struct Clients {
    connected: usize,
    since: Instant,
}

/// 元の `setsuna_pipe::server::serve` と同じ働き。違うのは、客ごとに確定の知らせを送ってよいかを見て、よくない客の知らせを止める所だけ
pub fn serve<S: Service + 'static>(opts: ServeOptions, load: impl FnOnce() -> Result<(S, String)> + Send + 'static) -> Result<()> {
    let mut instance = match win::GuardedPipe::create(&opts.pipe_name, true, &opts.user_sid) {
        Ok(p) => p,
        Err(e) if setsuna_pipe::win::is_taken(&e) => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("create {}", opts.pipe_name)),
    };
    let log = opts.log.as_deref().and_then(open_log);
    let _ = LOG.set((opts.label, log.map(Mutex::new)));
    match setsuna_pipe::win::write_proof(&opts.pipe_name, &opts.user_sid) {
        Ok(path) => {
            let _ = PROOF.set(path);
        }
        Err(e) => say(format!("no proof of this server for AppContainers: {e}")),
    }
    let clients = Arc::new(Mutex::new(Clients { connected: 0, since: Instant::now() }));
    let (jobs, queue) = mpsc::channel::<Job>();
    let (up, ready) = mpsc::channel::<Result<String>>();
    {
        let clients = clients.clone();
        let (idle_after, exit_after) = (opts.idle_after, opts.exit_after);
        thread::Builder::new().name("rittoku-serve-worker".into()).spawn(move || {
            // 元の 0.3.1 と同じ：働き手が落ちたらサーバーごと終わる（働き手なしで残ると、どの客の頼みにも答えず、客も新しいサーバーを起こさない）
            struct ExitOnPanic;
            impl Drop for ExitOnPanic {
                fn drop(&mut self) {
                    if thread::panicking() {
                        say("the worker panicked, exiting");
                        drop_proof();
                        std::process::exit(1);
                    }
                }
            }
            let _exit = ExitOnPanic;
            match load() {
                Ok((service, line)) => {
                    let _ = up.send(Ok(line));
                    work(service, &queue, &clients, idle_after, exit_after);
                }
                Err(e) => {
                    let _ = up.send(Err(e));
                }
            }
        })?;
    }
    let ready: Arc<str> = match ready.recv().context("the worker thread died") {
        Ok(Ok(line)) => line.into(),
        Ok(Err(e)) | Err(e) => {
            say(format!("{e:#}"));
            drop_proof();
            return Err(e);
        }
    };
    say(format!("{} up: {ready}", opts.pipe_name));
    let user: Arc<str> = opts.user_sid.as_str().into();
    loop {
        let accepted = instance.accept();
        // 元の 0.3.1 と同じ：受けた口を渡す前に、次の客の口を作る（口が1つも無い間に名前を取られないように）
        let next = loop {
            match win::GuardedPipe::create(&opts.pipe_name, false, &opts.user_sid) {
                Ok(p) => break p,
                Err(e) => {
                    say(format!("create an instance: {e}"));
                    thread::sleep(Duration::from_secs(1));
                }
            }
        };
        let this = std::mem::replace(&mut instance, next);
        match accepted {
            Ok(()) if lock(&clients).connected >= MAX_CLIENTS => {
                say(format!("{MAX_CLIENTS} clients connected, one let go"));
                drop(this);
            }
            Ok(()) => {
                lock(&clients).connected += 1;
                let (clients, jobs, ready, user) = (clients.clone(), jobs.clone(), ready.clone(), user.clone());
                let left = clients.clone();
                let spawned = thread::Builder::new().name("rittoku-serve-client".into()).spawn(move || {
                    // 客を1度だけ見る。見られなければ、知らせは止める側に倒す（候補の頼みは渡す）
                    let (trusted, why) = match this.client_trust() {
                        Ok((ac, rid)) => (may_send_notices(ac, rid), if ac { "AppContainer".to_string() } else { format!("整合性 {rid:#x}") }),
                        Err(e) => (false, format!("客を見られない：{e}")),
                    };
                    if let Err(e) = serve_client(&this, &ready, &user, &jobs, trusted, &why) {
                        say(format!("client: {e}"));
                    }
                    drop(this);
                    let mut c = lock(&clients);
                    c.connected -= 1;
                    c.since = Instant::now();
                });
                // 元の 0.3.1 と同じ：客のスレッドが作れないときは、その客を離してサーバーは続ける
                if let Err(e) = spawned {
                    say(format!("a client's thread: {e}"));
                    let mut c = lock(&left);
                    c.connected -= 1;
                    c.since = Instant::now();
                }
            }
            Err(e) => say(format!("accept: {e}")),
        }
    }
}

/// 元の 0.3.1 と同じく、客の最初の頼みには、客がサーバーと同じ利用者のときだけ答える（パイプはこの機械の AppContainer 全部を入れる）
fn serve_client(pipe: &win::GuardedPipe, ready: &str, user: &str, jobs: &mpsc::Sender<Job>, trusted: bool, why: &str) -> io::Result<()> {
    let mut out = pipe;
    out.write_all(format!("{ready}\n").as_bytes())?;
    let mut reader = BufReader::new(pipe);
    let mut line = String::new();
    let mut stopped = 0usize;
    let mut checked = false;
    loop {
        line.clear();
        if (&mut reader).take(MAX_LINE as u64 + 1).read_line(&mut line)? == 0 {
            if stopped > 0 {
                // 中身は書かない（数だけ）
                say(format!("サンドボックスの客（{why}）の確定の知らせを {stopped} 件止めた"));
            }
            return Ok(());
        }
        if line.len() > MAX_LINE {
            return Err(io::Error::other(format!("a request line over {MAX_LINE} bytes")));
        }
        if line.trim().is_empty() {
            continue;
        }
        // 読めたので、書いた客が誰かを見る（元の 0.3.1 と同じ）
        if !checked {
            let client = pipe.client_user_sid()?;
            if client != user {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("a client of another user ({client})")));
            }
            checked = true;
        }
        let mut text = match gate(line.trim(), trusted) {
            Some(answer) => {
                stopped += 1;
                answer
            }
            None => {
                let (reply, response) = mpsc::channel();
                let gone = || io::Error::other("the worker thread died");
                jobs.send(Job { line: line.trim().to_string(), reply }).map_err(|_| gone())?;
                response.recv().map_err(|_| gone())?
            }
        };
        text.push('\n');
        out.write_all(text.as_bytes())?;
    }
}

fn work<S: Service>(mut service: S, queue: &mpsc::Receiver<Job>, clients: &Mutex<Clients>, idle_after: Duration, exit_after: Duration) {
    let tick = idle_after.min(exit_after).div_f32(2.0).clamp(Duration::from_millis(50), Duration::from_secs(1));
    let mut last_request = Instant::now();
    loop {
        match queue.recv_timeout(tick) {
            Ok(job) => {
                let _ = job.reply.send(service.handle(&job.line));
                last_request = Instant::now();
                continue;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if last_request.elapsed() >= idle_after {
            if let Some(message) = service.idle() {
                say(message);
            }
        }
        let c = lock(clients);
        if c.connected == 0 && c.since.elapsed() >= exit_after {
            say(format!("no client for {exit_after:?}, exiting"));
            drop_proof();
            std::process::exit(0);
        }
    }
}

/// パイプの受け口の実体（元の `setsuna_pipe::win::Pipe` の create・accept・読み書きと同じ。客のプロセスを見る口を足した）
mod win {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows_sys::Win32::Security::{
        GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TokenIsAppContainer, PSECURITY_DESCRIPTOR,
        SECURITY_ATTRIBUTES, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    };
    use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
        PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};

    // 元の win.rs と同じ値
    const BUFFER: u32 = 64 * 1024;
    const CLIENT_RIGHTS: u32 = 0x0012_018B;
    const SERVER_RIGHTS: u32 = 0x0012_019F;

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub struct GuardedPipe(HANDLE);
    unsafe impl Send for GuardedPipe {}
    unsafe impl Sync for GuardedPipe {}

    impl GuardedPipe {
        /// 元の `Pipe::create` と同じ守り：この利用者が持ち主・SYSTEM と AppContainer はつなぐだけ・低い整合性も入れる・遠くの客は断る
        pub fn create(name: &str, first: bool, user_sid: &str) -> io::Result<Self> {
            let sddl = format!(
                "O:{user_sid}D:P(A;;0x20000;;;OW)(A;;{SERVER_RIGHTS:#x};;;{user_sid})\
                 (A;;{CLIENT_RIGHTS:#x};;;SY)(A;;{CLIENT_RIGHTS:#x};;;AC)S:(ML;;NW;;;LW)"
            );
            unsafe {
                let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
                if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(&sddl).as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
                let mut open_mode = PIPE_ACCESS_DUPLEX;
                if first {
                    open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
                }
                let handle = CreateNamedPipeW(
                    wide(name).as_ptr(),
                    open_mode,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    PIPE_UNLIMITED_INSTANCES,
                    BUFFER,
                    BUFFER,
                    0,
                    &sa,
                );
                let err = io::Error::last_os_error();
                LocalFree(sd);
                if handle == INVALID_HANDLE_VALUE {
                    return Err(err);
                }
                Ok(Self(handle))
            }
        }

        pub fn accept(&self) -> io::Result<()> {
            unsafe {
                if ConnectNamedPipe(self.0, std::ptr::null_mut()) != 0 {
                    return Ok(());
                }
            }
            let err = io::Error::last_os_error();
            match err.raw_os_error() {
                Some(e) if e == ERROR_PIPE_CONNECTED as i32 || e == ERROR_NO_DATA as i32 => Ok(()),
                _ => Err(err),
            }
        }

        /// 書いてきた客の利用者（`S-1-5-21-…`。元の 0.3.1 の `Pipe::client_user_sid` と同じ。読んだあとでないと使えない）
        pub fn client_user_sid(&self) -> io::Result<String> {
            use windows_sys::Win32::Foundation::LocalFree;
            use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
            use windows_sys::Win32::Security::{RevertToSelf, TokenUser, TOKEN_USER};
            use windows_sys::Win32::System::Pipes::ImpersonateNamedPipeClient;
            use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};
            unsafe {
                if ImpersonateNamedPipeClient(self.0) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let mut token: HANDLE = std::ptr::null_mut();
                let opened = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token);
                let err = io::Error::last_os_error();
                // 何かほかのことをする前に、このスレッドをサーバーに戻す（戻せなければ続けない）
                if RevertToSelf() == 0 {
                    std::process::abort();
                }
                if opened == 0 {
                    return Err(err);
                }
                let mut len = 0u32;
                GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut len);
                let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
                let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), len, &mut len);
                let err = io::Error::last_os_error();
                CloseHandle(token);
                if ok == 0 {
                    return Err(err);
                }
                let sid = (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid;
                let mut text = std::ptr::null_mut();
                if ConvertSidToStringSidW(sid, &mut text) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let n = (0..).take_while(|&i| *text.add(i) != 0).count();
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
                LocalFree(text.cast());
                Ok(s)
            }
        }

        /// つないできた客のプロセスの (AppContainer か, 整合性の RID)
        pub fn client_trust(&self) -> io::Result<(bool, u32)> {
            let mut pid = 0u32;
            if unsafe { GetNamedPipeClientProcessId(self.0, &mut pid) } == 0 {
                return Err(io::Error::last_os_error());
            }
            process_trust(pid)
        }
    }

    /// プロセスの (AppContainer か, 整合性の RID)
    pub fn process_trust(pid: u32) -> io::Result<(bool, u32)> {
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut token: HANDLE = std::ptr::null_mut();
            let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
            CloseHandle(process);
            if opened == 0 {
                return Err(io::Error::last_os_error());
            }
            let result = (|| {
                let mut ac = 0u32;
                let mut len = 0u32;
                if GetTokenInformation(token, TokenIsAppContainer, (&mut ac as *mut u32).cast(), 4, &mut len) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let mut buf = vec![0u8; 256];
                if GetTokenInformation(token, TokenIntegrityLevel, buf.as_mut_ptr().cast(), buf.len() as u32, &mut len) == 0 {
                    return Err(io::Error::last_os_error());
                }
                let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
                let sid = label.Label.Sid;
                let count = *GetSidSubAuthorityCount(sid);
                if count == 0 {
                    return Err(io::Error::other("integrity SID without sub-authority"));
                }
                let rid = *GetSidSubAuthority(sid, (count - 1) as u32);
                Ok((ac != 0, rid))
            })();
            CloseHandle(token);
            result
        }
    }

    impl Drop for GuardedPipe {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    impl io::Read for &GuardedPipe {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut n = 0u32;
            let len = buf.len().min(u32::MAX as usize) as u32;
            if unsafe { ReadFile(self.0, buf.as_mut_ptr(), len, &mut n, std::ptr::null_mut()) } != 0 {
                return Ok(n as usize);
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) {
                return Ok(0);
            }
            Err(err)
        }
    }

    impl io::Write for &GuardedPipe {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut n = 0u32;
            let len = buf.len().min(u32::MAX as usize) as u32;
            if unsafe { WriteFile(self.0, buf.as_ptr(), len, &mut n, std::ptr::null_mut()) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(n as usize)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AppContainer か、中より低い整合性の客は知らせを送れない。中・高・システムは送れる
    #[test]
    fn who_may_send_notices() {
        assert!(may_send_notices(false, 0x2000));
        assert!(may_send_notices(false, 0x3000));
        assert!(may_send_notices(false, 0x4000));
        assert!(!may_send_notices(false, 0x1000), "低い整合性");
        assert!(!may_send_notices(false, 0x0000), "信頼されない整合性");
        assert!(!may_send_notices(true, 0x2000), "AppContainer");
    }

    /// よくない客の知らせだけを止め、同じ形（id と ok）で答える。候補の頼み・ほかの行・よい客の知らせは渡す
    #[test]
    fn only_untrusted_notices_are_stopped() {
        let notice = r#"{"id":7,"notice":{"commit":{"text":"傘","reading":"かさ","app":"x.exe"}}}"#;
        assert_eq!(gate(notice, false).as_deref(), Some(r#"{"id":7,"ok":true}"#));
        assert_eq!(gate(notice, true), None);
        assert_eq!(gate(r#"{"id":8,"reading":"かさ","context":""}"#, false), None);
        assert_eq!(gate(r#"{"id":9,"reading":"かさ","notice":null}"#, false), None);
        assert_eq!(gate("not json", false), None);
    }

    /// このプロセス（試しを流す、中の整合性の利用者のプロセス）は知らせを送れる客と見られる
    #[test]
    fn this_process_is_a_trusted_client() {
        let (ac, rid) = win::process_trust(std::process::id()).unwrap();
        assert!(!ac);
        assert!(may_send_notices(ac, rid), "rid={rid:#x}");
    }

    /// 包み直した受け口が、元の客（setsuna_pipe::win::Pipe::open）とつながり、ready の行・答え・知らせを元と同じに返す
    #[test]
    fn the_guarded_server_talks_like_the_original() {
        struct Echo;
        impl Service for Echo {
            fn handle(&mut self, line: &str) -> String {
                format!("echo {line}")
            }
        }
        // 受け口は証しの印を %USERPROFILE%\AppData\Local\setsuna-ime\pipe に書く。本物の置き場に触れないよう、
        // USERPROFILE を一時のフォルダーへ向けて流したときだけ動く（しくじりの守り）
        let dir = setsuna_pipe::win::pipe_dir().expect("USERPROFILE が無い");
        assert!(
            dir.starts_with(std::env::temp_dir()),
            "USERPROFILE を一時のフォルダーへ向けて流す（いまの印の置き場：{}）",
            dir.display()
        );
        let name = format!(r"\\.\pipe\rittoku-guard-test-{}", std::process::id());
        let user = setsuna_pipe::win::user_sid().unwrap();
        let opts = ServeOptions {
            pipe_name: name.clone(),
            user_sid: user,
            idle_after: Duration::from_secs(60),
            exit_after: Duration::from_secs(600),
            log: None,
            label: "rittoku guard test",
        };
        thread::spawn(move || serve(opts, || Ok((Echo, r#"{"ready":true}"#.to_string()))));
        let pipe = (0..100)
            .find_map(|_| setsuna_pipe::win::Pipe::open(&name).ok().or_else(|| {
                thread::sleep(Duration::from_millis(20));
                None
            }))
            .expect("つながらない");
        let mut r = BufReader::new(&pipe);
        let mut l = String::new();
        r.read_line(&mut l).unwrap();
        assert_eq!(l.trim(), r#"{"ready":true}"#);
        // 安全の直し（元の 3a15da4）：受け口は、AppContainer の客のために、この名前の証しの印（このプロセスの pid）を置く
        assert_eq!(setsuna_pipe::win::proof_pid(&name), Some(std::process::id()));
        let mut w = &pipe;
        w.write_all(b"{\"id\":1,\"notice\":{\"commit\":{\"text\":\"a\"}}}\n").unwrap();
        l.clear();
        r.read_line(&mut l).unwrap();
        // このプロセスは送ってよい客なので、知らせもサービスへ渡る
        assert!(l.starts_with("echo "), "{l}");
    }
}
