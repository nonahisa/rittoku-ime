//! `setsuna-tsf-check <core file name> [--test]`: the registered shim
//! activated in this process, as an app would have it, with that core (in
//! the shim's directory) in place of the one core.txt names. Exit code 0
//! when the text service came up (the core loaded, its on / off keys
//! preserved, its mode on the taskbar), 1 when not, with what the shim and
//! the core logged. install.ps1 runs it before core.txt names a new core,
//! so that a core that does not come up never reaches the apps that are
//! running. `--test`: the shim registered as "Setsuna (shim test)".
//!
//! APPDATA and LOCALAPPDATA point at a directory of its own, removed after:
//! no config.toml (no engine is started, no history written), and the logs
//! land there.
//!
//! rittoku：いまの Windows（26300.10253 で見た）は、前に出ていない窓のスレッドでは、選ばれた入力方式の DLL を読み込まない。
//! 前から動いている本体でもここで落ち、入れ替えの守りが新しい本体を全部止めていた。読み込まれなかったときだけ、シムを直に起こして確かめる
//! （`direct`）。`--shim <道>`：登録の代わりに、そのシムを直に起こす（試し用。登録に触れない）
//! 管理者の権限で動くとき（インストーラーから）は、本体は記録（tsf.log）を書かない（diagnostics.rs の log_path）。記録の行を求めずに、
//! 断られ方だけで見る（0.11.1 はここを見落とし、良い本体も落とした）。`--as-elevated`：試し用。ふつうの権限で、その見方をする

#[cfg(windows)]
fn main() {
    std::process::exit(run::main())
}

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
mod run {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use setsuna_tsf_reg::{TextService, IME, LANGID_JAPANESE, SHIM_TEST};
    use windows::core::*;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Com::*;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Registry::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::Win32::UI::Input::KeyboardAndMouse::HKL;
    use windows::Win32::UI::TextServices::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    pub fn main() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let test = args.iter().any(|a| a == "--test");
        // rittoku: 試し用。登録されたシムの代わりに、渡された道のシムを直に起こす
        let given = args.iter().position(|a| a == "--shim").and_then(|i| args.get(i + 1)).map(PathBuf::from);
        let names: Vec<&String> = args
            .iter()
            .enumerate()
            .filter(|&(i, a)| !a.starts_with("--") && (i == 0 || args[i - 1] != "--shim"))
            .map(|(_, a)| a)
            .collect();
        let [name] = names[..] else {
            eprintln!("usage: setsuna-tsf-check <core file name> [--test]");
            return 2;
        };
        let service = if test { &SHIM_TEST } else { &IME };
        let elevated = is_elevated() || args.iter().any(|a| a == "--as-elevated");
        let Some(shim) = given.clone().or_else(|| registered(service)) else {
            println!("failed: no shim is registered for {}", service.name);
            return 1;
        };
        let Some(core) = shim.parent().map(|d| d.join(name)) else {
            return 1;
        };
        if !core.is_file() {
            println!("failed: {} not found", core.display());
            return 1;
        }

        // The work directory (the core's config, logs and learning, kept from
        // the user's) beside the shim, where only administrators write: an
        // install runs this elevated, and in the user's %TEMP% another
        // process of the user could have put a junction where it goes. One a
        // check before left (it crashed) goes after a while.
        let Some(dir) = shim.parent() else {
            return 1;
        };
        remove_old_work(dir);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let work = dir.join(format!("check-{}-{stamp}", std::process::id()));
        if std::fs::create_dir(&work).is_err() {
            println!("failed: no work directory {}", work.display());
            return 1;
        }
        let appdata = work.join("appdata");
        let _ = std::fs::create_dir_all(&appdata);
        let _ = std::fs::create_dir_all(work.join("localappdata"));
        // rittoku: 設定が無いと installed.toml の道で本物のエンジンが起き、消した一時の置き場を向いたまま残る。空の道を書いて起こさない
        let _ = std::fs::create_dir_all(appdata.join("rittoku-ime"));
        let _ = std::fs::write(
            appdata.join("rittoku-ime").join("config.toml"),
            "[engine]\nmodel_manifest = ''\nengine_exe = ''\n",
        );
        std::env::set_var("APPDATA", &appdata);
        std::env::set_var("LOCALAPPDATA", work.join("localappdata"));
        std::env::set_var("SETSUNA_SHIM_CORE", name);

        let came_up = unsafe { activate(service, &shim, &core, given.is_some(), &appdata, elevated) };
        let code = match &came_up {
            Ok(()) => {
                println!("ok: {} came up through {}", core.display(), shim.display());
                0
            }
            Err(e) => {
                println!("failed: {} did not come up: {e}", core.display());
                // rittoku: 記録の置き場は Rittoku IME の名前（rittoku-ime）。元の名前の置き場も見る
                for log in ["rittoku-ime/shim.log", "rittoku-ime/tsf.log", "setsuna-ime/shim.log", "setsuna-ime/tsf.log"] {
                    let Ok(text) = std::fs::read_to_string(appdata.join(log)) else {
                        continue;
                    };
                    println!("---- {log}");
                    let lines: Vec<&str> = text.lines().collect();
                    for line in &lines[lines.len().saturating_sub(40)..] {
                        println!("{line}");
                    }
                }
                1
            }
        };
        let _ = std::fs::remove_dir_all(&work);
        code
    }

    /// Whether `name` is a work directory's as `main` names them:
    /// `check-<pid>-<nanos>`, nothing else a directory may be called.
    fn is_work_name(name: &str) -> bool {
        name.strip_prefix("check-")
            .and_then(|rest| rest.split_once('-'))
            .is_some_and(|(pid, stamp)| {
                [pid, stamp]
                    .iter()
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            })
    }

    /// The work directories of checks before (`check-<pid>-<nanos>` in the
    /// shim's directory) an hour old: what a check that crashed left.
    fn remove_old_work(dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let old = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok());
            if is_work_name(&entry.file_name().to_string_lossy())
                && entry.file_type().is_ok_and(|t| t.is_dir())
                && old.is_some_and(|age| age > std::time::Duration::from_secs(3600))
            {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }

    /// The DLL registered as `service`'s server: the machine's registration
    /// (HKEY_CLASSES_ROOT puts the user's own HKCU classes over it).
    fn registered(service: &TextService) -> Option<PathBuf> {
        let key = HSTRING::from(format!(
            "SOFTWARE\\Classes\\CLSID\\{{{:?}}}\\InProcServer32",
            service.clsid
        ));
        let mut buf = [0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                &key,
                PCWSTR::null(),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr() as *mut _),
                Some(&mut len),
            )
            .ok()
            .ok()?;
        }
        let chars = (len as usize / 2).saturating_sub(1);
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..chars])))
    }

    /// A thread manager of this process with a window and a document of its
    /// own (TSF deactivates text services when a thread's last window
    /// goes), `service`'s profile activated on it for this process, and
    /// what came up looked at.
    unsafe fn activate(
        service: &TextService,
        shim: &Path,
        core: &Path,
        only_direct: bool,
        appdata: &Path,
        elevated: bool,
    ) -> std::result::Result<(), String> {
        let err = |what: &str, e: Error| format!("{what}: {}", e.message());
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| err("CoInitializeEx", e))?;
        let tm: ITfThreadMgr = CoCreateInstance(&CLSID_TF_ThreadMgr, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| err("thread manager", e))?;
        let tid = tm.Activate().map_err(|e| err("thread manager", e))?;
        let doc = tm.CreateDocumentMgr().map_err(|e| err("document", e))?;
        let mut context = None;
        let mut ec = 0;
        doc.CreateContext(tid, 0, None, &mut context, &mut ec)
            .map_err(|e| err("context", e))?;
        if let Some(context) = &context {
            doc.Push(context).map_err(|e| err("context", e))?;
        }
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("setsuna-tsf-check"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            100,
            100,
            None,
            None,
            None,
            None,
        )
        .map_err(|e| err("window", e))?;
        // no document was associated before: null, which windows-rs reads
        // as an error
        let _ = tm.AssociateFocus(window, &doc);
        tm.SetFocus(&doc).map_err(|e| err("focus", e))?;
        if only_direct {
            return direct(&tm, service, shim, core, appdata, elevated);
        }

        let profiles: ITfInputProcessorProfileMgr =
            CoCreateInstance(&CLSID_TF_InputProcessorProfiles, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| err("profiles", e))?;
        profiles
            .ActivateProfile(
                TF_PROFILETYPE_INPUTPROCESSOR,
                LANGID_JAPANESE,
                &service.clsid,
                &service.profile,
                HKL::default(),
                TF_IPPMF_FORPROCESS | TF_IPPMF_DONTCARECURRENTINPUTLANGUAGE,
            )
            .map_err(|e| err("ActivateProfile", e))?;
        pump(Duration::from_millis(1500));

        let loaded = |p: &Path| GetModuleHandleW(&HSTRING::from(p.as_os_str())).is_ok();
        // rittoku: 混んだ PC では、Windows の読み込みが 1.5 秒より後になることがある。待たずに直に起こすと、あとから来た Windows の分と
        // 二重になって断られる（EVENT_E_ALL_SUBSCRIBERS_FAILED）。読み込みを見たら、起き終わるまで少し待つ
        let end = Instant::now() + Duration::from_millis(2500);
        while !loaded(shim) && Instant::now() < end {
            pump(Duration::from_millis(100));
            if loaded(shim) {
                pump(Duration::from_millis(1000));
            }
        }
        // rittoku: Windows がこのスレッドで入力方式の DLL を読み込まなかった。本体の良し悪しではないので、直に起こして確かめる
        if !loaded(shim) {
            println!("TSF did not load the text service here; activating the shim directly");
            return direct(&tm, service, shim, core, appdata, elevated);
        }
        let mut missing = Vec::new();
        if !loaded(shim) {
            missing.push("the shim not loaded");
        }
        if !loaded(core) {
            missing.push("the core not loaded");
        }
        let km: Option<ITfKeystrokeMgr> = tm.cast().ok();
        let on_key = TF_PRESERVEDKEY {
            uVKey: 0x16, // VK_IME_ON
            uModifiers: 0,
        };
        let preserved = km
            .and_then(|km| km.GetPreservedKey(context.as_ref(), &on_key).ok())
            .is_some_and(|g| g != GUID::zeroed());
        if !preserved {
            missing.push("no on key preserved");
        }
        if !mode_item(&tm) {
            missing.push("no mode on the taskbar");
        }

        let _ = tm.Deactivate();
        pump(Duration::from_millis(100));
        let _ = DestroyWindow(window);
        if missing.is_empty() {
            Ok(())
        } else {
            Err(missing.join(", "))
        }
    }

    /// rittoku: シムを直に起こし、本体が読み込まれて、キーの受け口の登録まで進むかを見る。前に出ていないスレッドでは、Windows が
    /// その登録（AdviseKeyEventSink）を E_INVALIDARG で断るので、そこで断られたのは「起きた」と見る。それより手前で止まった本体
    /// （入口が無い・読み込めない・途中で落ちる）は落とす。どこまで進んだかは、登録のすぐ前に本体が書く記録の行で見る
    /// （管理者の権限では記録が無いので、断られ方だけで見る）。
    unsafe fn direct(
        tm: &ITfThreadMgr,
        service: &TextService,
        shim: &Path,
        core: &Path,
        appdata: &Path,
        elevated: bool,
    ) -> std::result::Result<(), String> {
        let err = |what: &str, e: Error| format!("{what}: {}", e.message());
        let id = tm
            .cast::<ITfClientId>()
            .and_then(|c| c.GetClientId(&service.clsid))
            .map_err(|e| err("client id", e))?;
        let lib = LoadLibraryW(&HSTRING::from(shim.as_os_str())).map_err(|e| err("shim", e))?;
        let entry = GetProcAddress(lib, s!("DllGetClassObject"))
            .ok_or_else(|| "the shim has no DllGetClassObject".to_string())?;
        type GetClass = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut core::ffi::c_void) -> HRESULT;
        let entry: GetClass = std::mem::transmute(entry);
        let mut raw = std::ptr::null_mut();
        entry(&service.clsid, &IClassFactory::IID, &mut raw)
            .ok()
            .map_err(|e| err("class factory", e))?;
        let factory = IClassFactory::from_raw(raw);
        let tip: ITfTextInputProcessor = factory.CreateInstance(None).map_err(|e| err("shim object", e))?;
        let came = tip.Activate(tm, id);
        pump(Duration::from_millis(300));
        let loaded = GetModuleHandleW(&HSTRING::from(core.as_os_str())).is_ok();
        let _ = tip.Deactivate();
        let _ = tm.Deactivate();
        pump(Duration::from_millis(100));
        let log = std::fs::read_to_string(appdata.join("rittoku-ime").join("tsf.log")).unwrap_or_default();
        let log = if elevated { None } else { Some(log.as_str()) };
        verdict(loaded, log, came.as_ref().err().map(|e| e.code()))
    }

    /// rittoku: このプロセスが管理者の権限で動いているか。分からなければ管理者でないと見る（記録の行も求める、厳しいほう）
    fn is_elevated() -> bool {
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let got = GetTokenInformation(
                token,
                TokenElevation,
                Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            );
            let _ = CloseHandle(token);
            got.is_ok() && elevation.TokenIsElevated != 0
        }
    }

    /// rittoku: `direct` の判定。`log`：本体の記録（`None`：管理者の権限で動いていて、本体が記録を書かない）。
    /// `refused`：Activate が返した誤り（無ければ全部進んだ）。本体が E_INVALIDARG を返すのは、スレッドマネージャーを渡さなかったとき
    /// （ここではいつも渡す）と、キーの受け口の登録を断られたときだけなので、記録が無くてもそこまで進んだと分かる。
    /// 途中で落ちた本体は E_FAIL、入口の無い本体は E_NOINTERFACE、中身が名前と違う本体は E_FAIL になる
    fn verdict(loaded: bool, log: Option<&str>, refused: Option<HRESULT>) -> std::result::Result<(), String> {
        if !loaded {
            return Err(match refused {
                Some(code) => format!("the core not loaded ({})", code.message()),
                None => "the core not loaded".to_string(),
            });
        }
        // 本体（text_input_processor.rs の apply_config）が、キーの受け口の登録のすぐ前に書く行
        if log.is_some_and(|log| !log.contains("rewriter on=")) {
            return Err("the core stopped before its key sink".to_string());
        }
        match refused {
            None => Ok(()),
            Some(code) if code == windows::Win32::Foundation::E_INVALIDARG => Ok(()),
            Some(code) => Err(format!("activation failed: {}", code.message())),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::verdict;
        use windows::core::HRESULT;
        use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};

        #[test]
        fn only_a_core_that_reached_its_key_sink_comes_up() {
            let far = "ActivateEx tid=6\nrewriter on=false\n";
            let far = Some(far);
            assert!(verdict(true, far, None).is_ok());
            assert!(verdict(true, far, Some(E_INVALIDARG)).is_ok(), "前に出ていない窓で断られただけ");
            assert!(verdict(true, Some("ActivateEx tid=6\n"), Some(E_INVALIDARG)).is_err(), "手前で止まった");
            assert!(verdict(true, Some(""), None).is_err(), "記録が無い");
            assert!(verdict(true, far, Some(E_FAIL)).is_err(), "ほかの誤り");
            assert!(verdict(false, far, Some(HRESULT(0x80004002u32 as i32))).is_err(), "入口が無い");
        }

        /// インストーラーから（管理者の権限で）動くと、本体は記録を書かない。22:45 の 0.11.1 の入れ直しは、ここで良い本体を落とした
        #[test]
        fn an_elevated_check_has_no_log_to_ask_for() {
            assert!(verdict(true, None, Some(E_INVALIDARG)).is_ok(), "0.11.1 の入れ直しの形");
            assert!(verdict(true, None, None).is_ok());
            assert!(verdict(true, None, Some(E_FAIL)).is_err(), "途中で落ちた");
            assert!(verdict(false, None, Some(HRESULT(0x80004002u32 as i32))).is_err(), "入口が無い");
            assert!(verdict(false, None, Some(E_INVALIDARG)).is_err(), "本体が読み込まれていない");
        }
    }

    /// Whether the IME's mode item is on the thread's taskbar items (the
    /// core adds it under the IME's CLSID, under the shim of either).
    unsafe fn mode_item(tm: &ITfThreadMgr) -> bool {
        let Ok(items) = tm.cast::<ITfLangBarItemMgr>().and_then(|m| m.EnumItems()) else {
            return false;
        };
        loop {
            let mut item = [None];
            let mut n = 0;
            if items.Next(&mut item, &mut n).is_err() || n == 0 {
                return false;
            }
            let mut info = TF_LANGBARITEMINFO::default();
            if let Some(i) = &item[0] {
                if i.GetInfo(&mut info).is_ok() && info.clsidService == IME.clsid {
                    return true;
                }
            }
        }
    }

    fn pump(for_: Duration) {
        let end = Instant::now() + for_;
        unsafe {
            let mut msg = MSG::default();
            while Instant::now() < end {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}
