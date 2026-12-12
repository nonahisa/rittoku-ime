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
    /// 消した確定の知らせ（`retract`）も欲しいと言った客か
    retract: bool,
    tx: mpsc::SyncSender<String>,
}

/// フロントエンドの知らせ（`{"commit":{…}}` か `{"retract":{…}}`）を、客へ送る形にした物
#[derive(Debug, PartialEq)]
pub struct Outgoing {
    /// 打ったときの前面のアプリ（送る口を選ぶのに使い、客へは渡さない）
    pub app: String,
    pub retract: bool,
    pub body: Value,
}

/// 知らせから、客へ渡してよい欄だけを取り出す（案 5.3）。private・字の無い確定・形の違う物は None
pub fn outgoing(n: &Value, at: &str) -> Option<Outgoing> {
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let open = |v: &Value| !v.get("private").and_then(Value::as_bool).unwrap_or(false);
    if let Some(c) = n.get("commit").filter(|c| open(c)) {
        let text = s(c, "text").filter(|t| !t.is_empty())?;
        let mut o = serde_json::json!({"text": text, "reading": c.get("reading").cloned().unwrap_or(Value::Null), "at": at});
        for k in ["id", "follows"] {
            if let Some(x) = c.get(k).and_then(Value::as_u64) {
                o[k] = x.into();
            }
        }
        // 1つでも形の違う組があれば、全部付けない
        let segs = c.get("segments").and_then(Value::as_array).and_then(|a| {
            a.iter()
                .map(|g| Some(serde_json::json!({"surface": s(g, "surface")?, "reading": s(g, "reading")?, "picked": s(g, "picked")?})))
                .collect::<Option<Vec<Value>>>()
        });
        if let Some(segs) = segs.filter(|a| !a.is_empty()) {
            o["segments"] = segs.into();
        }
        return Some(Outgoing { app: s(c, "app").unwrap_or_default(), retract: false, body: serde_json::json!({ "commit": o }) });
    }
    let r = n.get("retract").filter(|r| open(r))?;
    let body = serde_json::json!({"retract": {"id": r.get("id").and_then(Value::as_u64)?, "left": s(r, "left")?, "at": at}});
    Some(Outgoing { app: s(r, "app").unwrap_or_default(), retract: true, body })
}

/// 客の欲しいもの（`wants`）を、渡す・断るに分ける。`retract` は「確定した字を送る」（`commit`）の許しにまとめる
/// （前に送った確定のうち、どこまで残ったかだけなので）。`commit` と一緒に頼まれたときだけ
fn split_wants(wants: Vec<String>, commit_ok: bool) -> (Vec<String>, Vec<String>) {
    let commit = commit_ok && wants.iter().any(|k| k == "commit");
    wants.into_iter().partition(|k| commit && (k == "commit" || k == "retract"))
}

/// つながっている客（親の中で1つ）
#[derive(Clone, Default)]
pub struct Links {
    clients: Arc<Mutex<Vec<Client>>>,
}

impl Links {
    /// `app_id` の客の全部へ1行を渡す（待たない）。渡せた客の数。`retract` は、それを頼んだ客にだけ
    pub fn send(&self, app_id: &str, line: &str, retract: bool) -> usize {
        let mut cs = self.clients.lock().unwrap_or_else(|e| e.into_inner());
        let mut n = 0;
        cs.retain(|c| {
            if c.app_id != app_id || (retract && !c.retract) {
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
    let (grants, denied) = split_wants(wants, ok && picker.granted(&id, "commit"));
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
    links.clients.lock().unwrap_or_else(|e| e.into_inner()).push(Client { app_id: id, retract: grants.iter().any(|k| k == "retract"), tx });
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
    use serde_json::json;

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

    #[test]
    fn only_the_agreed_fields_go_out() {
        let seg = json!([{"surface": "傘", "reading": "かさ", "picked": "candidate", "x": 1}, {"surface": "の", "reading": "の", "picked": "first"}]);
        let n = json!({"commit": {"text": "傘の", "reading": "かさの", "app": "C:/x/Editor.exe", "private": false, "id": 12, "follows": 11, "segments": seg, "extra": "渡さない"}});
        let o = outgoing(&n, "T").unwrap();
        assert_eq!((o.app.as_str(), o.retract), ("C:/x/Editor.exe", false));
        assert_eq!(
            o.body,
            json!({"commit": {"text": "傘の", "reading": "かさの", "at": "T", "id": 12, "follows": 11,
                "segments": [{"surface": "傘", "reading": "かさ", "picked": "candidate"}, {"surface": "の", "reading": "の", "picked": "first"}]}})
        );
        // 前の形の知らせ（古いフロントエンド）は、前の形のまま
        let old = outgoing(&json!({"commit": {"text": "傘", "reading": "かさ", "app": "a.exe", "private": false}}), "T").unwrap();
        assert_eq!(old.body, json!({"commit": {"text": "傘", "reading": "かさ", "at": "T"}}));
        let bad = outgoing(&json!({"commit": {"text": "傘", "reading": "かさ", "segments": [{"surface": "傘"}]}}), "T").unwrap();
        assert!(bad.body["commit"].get("segments").is_none(), "形の違う組は付けない");
        let r = outgoing(&json!({"retract": {"id": 12, "left": "", "app": "a.exe", "private": false}}), "T").unwrap();
        assert!(r.retract);
        assert_eq!(r.body, json!({"retract": {"id": 12, "left": "", "at": "T"}}));
        for none in [json!({"commit": {"text": "", "reading": ""}}), json!({"commit": {"text": "秘密", "private": true}}), json!({"retract": {"id": 1, "left": "秘", "private": true}}), json!({"retract": {"left": ""}}), json!({})] {
            assert_eq!(outgoing(&none, "T"), None, "{none}");
        }
    }

    #[test]
    fn retract_goes_with_the_commit_grant_to_those_who_asked() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(split_wants(v(&["commit", "retract", "reconvert"]), true), (v(&["commit", "retract"]), v(&["reconvert"])));
        assert_eq!(split_wants(v(&["commit", "retract"]), false), (v(&[]), v(&["commit", "retract"])));
        assert_eq!(split_wants(v(&["retract"]), true), (v(&[]), v(&["retract"])), "確定を受けない口には送らない");
        let l = Links::default();
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        let (tx2, rx2) = mpsc::sync_channel(QUEUE);
        l.clients.lock().unwrap().push(Client { app_id: "a.b.c".into(), retract: true, tx });
        l.clients.lock().unwrap().push(Client { app_id: "a.b.c".into(), retract: false, tx: tx2 });
        assert_eq!((l.send("a.b.c", "確定", false), l.send("a.b.c", "消した", true)), (2, 1));
        assert_eq!((rx.try_iter().count(), rx2.try_iter().count()), (2, 1));
    }

    /// 読まない客の列がいっぱいになっても、send は待たずに捨てる。いなくなった客は外す
    #[test]
    fn a_full_or_gone_client_never_blocks_the_sender() {
        let l = Links::default();
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        l.clients.lock().unwrap().push(Client { app_id: "a.b.c".into(), retract: false, tx });
        let t = std::time::Instant::now();
        let sent: usize = (0..QUEUE * 3).map(|i| l.send("a.b.c", &i.to_string(), false)).sum();
        assert_eq!(sent, QUEUE);
        assert!(t.elapsed() < std::time::Duration::from_millis(50));
        assert_eq!(l.send("x.y.z", "ほかの口", false), 0);
        drop(rx);
        assert_eq!(l.send("a.b.c", "いない", false), 0);
        assert!(l.clients.lock().unwrap().is_empty());
    }
}
