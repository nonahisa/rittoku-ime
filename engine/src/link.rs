//! アプリ連動の口の段2：確定の知らせのパイプ。
//!
//! エンジンの親が `\\.\pipe\rittoku-ime-link-<ユーザーの SID の短い印>` を開き、口のアプリは客になる。開けるのは自分のユーザーと SYSTEM だけ
//! （エンジンのパイプと違い、AppContainer〔Store 版のアプリ〕と低い整合性のプロセスには開かせない。hello の appId は客が名乗るだけなので、
//! 確定した字を渡す相手を狭くする。`LinkPipe`）。
//! 客は `{"hello":{"appId":"…","wants":["commit"]}}` を送り、親は `{"welcome":{"grants":[…],"denied":[…]}}` を返す。
//! 名乗り（`連携\<アプリID>\app.json`）が無い・作者が `連携\許す.json` で許していない客は、grants が空の welcome のあと切る。
//! 許された客には、確定のたびに `{"commit":{"text","reading","at"}}` を1行ずつ送る。
//!
//! 溜めない（IME-I-06）：つながっている客が無ければ捨てる。客が読まずに詰まっても、打つ側は待たない
//! （客ごとの書き手のスレッドへ、決まった数までの列で渡し、いっぱいなら捨てる）。知らせの中身はどこにも書かない。

use serde_json::Value;
use std::sync::{mpsc, Arc, Mutex};

/// 客ごとに溜めてよい知らせの数（読まない客の分は、これを超えたら捨てる）
const QUEUE: usize = 64;

struct Client {
    app_id: String,
    tx: mpsc::SyncSender<String>,
}

/// つながっている客（親の中で1つ）
#[derive(Clone, Default)]
pub struct Links {
    clients: Arc<Mutex<Vec<Client>>>,
}

impl Links {
    /// `app_id` の客の全部へ1行を渡す（待たない）。渡せた客の数
    pub fn send(&self, app_id: &str, line: &str) -> usize {
        let mut cs = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        let mut n = 0;
        cs.retain(|c| {
            if c.app_id != app_id {
                return true;
            }
            match c.tx.try_send(line.to_string()) {
                Ok(()) => {
                    n += 1;
                    true
                }
                // 詰まった客の分は捨てる。客がいなくなっていたら外す
                Err(mpsc::TrySendError::Full(_)) => true,
                Err(mpsc::TrySendError::Disconnected(_)) => false,
            }
        });
        n
    }
}

/// hello の行から（アプリID, 欲しいもの）。形が違えば None
pub fn parse_hello(line: &str) -> Option<(String, Vec<String>)> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let h = v.get("hello")?;
    let id = h.get("appId")?.as_str()?.to_string();
    let wants = h.get("wants").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    Some((id, wants))
}

/// パイプの名前（試しは `RITTOKU_LINK_PIPE` で替える）
#[cfg(windows)]
pub fn pipe_name() -> Option<String> {
    if let Ok(n) = crate::paths::var("RITTOKU_LINK_PIPE") {
        return Some(n);
    }
    use sha2::{Digest, Sha256};
    let sid = setsuna_pipe::win::user_sid().ok()?;
    let h = Sha256::digest(sid.as_bytes());
    let short: String = h.iter().take(6).map(|b| format!("{b:02x}")).collect();
    Some(format!(r"\\.\pipe\rittoku-ime-link-{short}"))
}

/// 親で待ち受けを始める。名前がもう取られていれば（ほかの親がいる）何もしない口を返す
#[cfg(windows)]
pub fn start() -> Links {
    let links = Links::default();
    let Some(name) = pipe_name() else { return links };
    let Ok(sid) = setsuna_pipe::win::user_sid() else { return links };
    let first = match LinkPipe::create(&name, true, &sid) {
        Ok(p) => p,
        Err(e) => {
            crate::compat::note(&format!("アプリ連動の口のパイプを開けない（{e}）。確定の知らせは送らない"));
            return links;
        }
    };
    let l = links.clone();
    let _ = std::thread::Builder::new().name("rittoku-link".into()).spawn(move || {
        let mut instance = first;
        loop {
            if instance.accept().is_ok() {
                let l = l.clone();
                let _ = std::thread::Builder::new().name("rittoku-link-client".into()).spawn(move || serve_client(instance, &l));
            }
            instance = loop {
                match LinkPipe::create(&name, false, &sid) {
                    Ok(p) => break p,
                    Err(_) => std::thread::sleep(std::time::Duration::from_secs(1)),
                }
            };
        }
    });
    links
}

#[cfg(not(windows))]
pub fn start() -> Links {
    Links::default()
}

#[cfg(windows)]
fn serve_client(pipe: LinkPipe, links: &Links) {
    use std::io::{BufRead, BufReader, Write};
    let mut line = String::new();
    if BufReader::new(&pipe).read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }
    let (id, wants) = parse_hello(&line).unwrap_or_default();
    let mut picker = crate::pick::Picker::default();
    let ok = crate::pick::valid_app_id(&id);
    let (grants, denied): (Vec<String>, Vec<String>) = wants.into_iter().partition(|k| ok && k == "commit" && picker.granted(&id, k));
    let welcome = serde_json::json!({"welcome": {"grants": grants, "denied": denied}}).to_string() + "\n";
    if (&pipe).write_all(welcome.as_bytes()).is_err() {
        return;
    }
    if grants.is_empty() {
        // 客が welcome を読む間をおいてから切る（すぐ閉じると、読まれる前の字が捨てられる）
        std::thread::sleep(std::time::Duration::from_millis(200));
        return;
    }
    let (tx, rx) = mpsc::sync_channel::<String>(QUEUE);
    links.clients.lock().unwrap_or_else(|e| e.into_inner()).push(Client { app_id: id, tx });
    for msg in rx {
        if (&pipe).write_all((msg + "\n").as_bytes()).is_err() {
            break;
        }
    }
    // rx を落とすと、次の send で客が外れる
}

/// パイプの守り：持ち主とこのユーザーと SYSTEM だけ（AppContainer の AC と、低い整合性の書き込みを許す印は付けない）
pub fn sddl(user_sid: &str) -> String {
    format!("O:{user_sid}D:P(A;;GA;;;{user_sid})(A;;GA;;;SY)")
}

/// 口のパイプの、親の側の1つ（setsuna の Pipe と同じ働きで、守りだけが狭い）
#[cfg(windows)]
pub struct LinkPipe(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
unsafe impl Send for LinkPipe {}

#[cfg(windows)]
impl LinkPipe {
    pub fn create(name: &str, first: bool, user_sid: &str) -> std::io::Result<Self> {
        use windows_sys::Win32::Foundation::{LocalFree, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
        use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
        use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX};
        use windows_sys::Win32::System::Pipes::{CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT};
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        unsafe {
            let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(&sddl(user_sid)).as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
            let mode = PIPE_ACCESS_DUPLEX | if first { FILE_FLAG_FIRST_PIPE_INSTANCE } else { 0 };
            let h = CreateNamedPipeW(wide(name).as_ptr(), mode, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES, 64 * 1024, 64 * 1024, 0, &sa);
            let err = std::io::Error::last_os_error();
            LocalFree(sd as _);
            if h == INVALID_HANDLE_VALUE {
                return Err(err);
            }
            Ok(Self(h))
        }
    }

    pub fn accept(&self) -> std::io::Result<()> {
        use windows_sys::Win32::Foundation::{ERROR_NO_DATA, ERROR_PIPE_CONNECTED};
        if unsafe { windows_sys::Win32::System::Pipes::ConnectNamedPipe(self.0, std::ptr::null_mut()) } != 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        match e.raw_os_error() {
            Some(c) if c == ERROR_PIPE_CONNECTED as i32 || c == ERROR_NO_DATA as i32 => Ok(()),
            _ => Err(e),
        }
    }
}

#[cfg(windows)]
impl std::io::Read for &LinkPipe {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        let len = buf.len().min(u32::MAX as usize) as u32;
        if unsafe { windows_sys::Win32::Storage::FileSystem::ReadFile(self.0, buf.as_mut_ptr(), len, &mut n, std::ptr::null_mut()) } != 0 {
            return Ok(n as usize);
        }
        let e = std::io::Error::last_os_error();
        // 客が閉じた
        if e.raw_os_error() == Some(windows_sys::Win32::Foundation::ERROR_BROKEN_PIPE as i32) {
            return Ok(0);
        }
        Err(e)
    }
}

#[cfg(windows)]
impl std::io::Write for &LinkPipe {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut n = 0u32;
        let len = buf.len().min(u32::MAX as usize) as u32;
        if unsafe { windows_sys::Win32::Storage::FileSystem::WriteFile(self.0, buf.as_ptr(), len, &mut n, std::ptr::null_mut()) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(n as usize)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for LinkPipe {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 口のパイプは、このユーザーと SYSTEM だけ（AppContainer と低い整合性のプロセスは開けない）
    #[test]
    fn the_link_pipe_is_for_this_user_only() {
        let s = sddl("S-1-5-21-1-2-3-1001");
        assert_eq!(s, "O:S-1-5-21-1-2-3-1001D:P(A;;GA;;;S-1-5-21-1-2-3-1001)(A;;GA;;;SY)");
        assert!(!s.contains(";AC)") && !s.contains("S:") && !s.contains(";WD)") && !s.contains(";OW)"));
    }

    #[test]
    fn hello_lines() {
        assert_eq!(parse_hello(r#"{"hello":{"appId":"com.example.editor","wants":["commit","x"]}}"#), Some(("com.example.editor".into(), vec!["commit".into(), "x".into()])));
        assert_eq!(parse_hello(r#"{"hello":{"appId":"a.b.c"}}"#), Some(("a.b.c".into(), vec![])));
        assert_eq!(parse_hello("こんにちは"), None);
        assert_eq!(parse_hello(r#"{"hello":{}}"#), None);
    }

    /// 読まない客の列がいっぱいになっても、send は待たずに捨てる。いなくなった客は外す
    #[test]
    fn a_full_or_gone_client_never_blocks_the_sender() {
        let l = Links::default();
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        l.clients.lock().unwrap().push(Client { app_id: "a.b.c".into(), tx });
        let t = std::time::Instant::now();
        let sent: usize = (0..QUEUE * 3).map(|i| l.send("a.b.c", &i.to_string())).sum();
        assert_eq!(sent, QUEUE);
        assert!(t.elapsed() < std::time::Duration::from_millis(50));
        assert_eq!(l.send("x.y.z", "ほかの口"), 0);
        drop(rx);
        assert_eq!(l.send("a.b.c", "いない"), 0);
        assert!(l.clients.lock().unwrap().is_empty());
    }
}
