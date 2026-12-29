//! Windows の手当て。
//!
//! - Store 版のアプリ（`C:\Program Files\WindowsApps\…` の Claude アプリなど）の中で殻が核を起こすと、その核はアプリの仕組みの中で動き、
//!   `%LOCALAPPDATA%` の下が見えなかった（os error 3）。モデルを持つ親だけは、その仕組みの外で起こしたい。
//!   `PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY` に `PROCESS_CREATION_DESKTOP_APP_BREAKAWAY_ENABLE_PROCESS_TREE` を付けて起こした子は、
//!   その子が起こす孫を仕組みの外で起こす（Microsoft の UpdateProcThreadAttribute の説明）。そこで、中継は「起こし役」（同じ exe に `--launch-outside`）を
//!   この指定で起こし、起こし役がふつうに親を起こしてすぐ終わる。効くかは、親が書く「起きた場所」の知らせで見る
//! - 隠れて起きた親を、Windows が省電力の扱い（EcoQoS）にして遅い E コアで回さないよう、親は起きたときに断る（ノートPCの打鍵が 39ms だった）

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER};
use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetCurrentProcess, InitializeProcThreadAttributeList, ProcessPowerThrottling,
    SetProcessInformation, UpdateProcThreadAttribute, CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, DETACHED_PROCESS,
    EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE, PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY, STARTUPINFOEXW,
};

const BREAKAWAY_ENABLE_PROCESS_TREE: u32 = 1;

/// 固まった親を止める（中継の番 relay::Watchdog から。親は同じ利用者のもの）
pub fn kill(pid: u32) -> bool {
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h.is_null() {
            return false;
        }
        let ok = TerminateProcess(h, 1) != 0;
        CloseHandle(h);
        ok
    }
}

/// このプロセスが Store 版のアプリの仕組み（パッケージ）の中で動いているか
pub fn in_package() -> bool {
    let mut len = 0u32;
    let r = unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) };
    r == ERROR_INSUFFICIENT_BUFFER
}

/// 省電力の扱い（EcoQoS）にしないよう Windows に伝える。戻りは伝わったか
pub fn no_eco_qos() -> bool {
    let st = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: 0,
    };
    unsafe {
        SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            &st as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        ) != 0
    }
}

fn quote(s: &OsStr) -> Vec<u16> {
    let w: Vec<u16> = s.encode_wide().collect();
    if !w.is_empty() && !w.iter().any(|&c| c == b' ' as u16 || c == b'\t' as u16 || c == b'"' as u16) {
        return w;
    }
    // CommandLineToArgvW の決まり：" の前の \ は2倍にし、" は \" にする
    let mut out = vec![b'"' as u16];
    let mut bs = 0usize;
    for c in w {
        if c == b'\\' as u16 {
            bs += 1;
            continue;
        }
        if c == b'"' as u16 {
            out.extend(std::iter::repeat_n(b'\\' as u16, bs * 2 + 1));
        } else {
            out.extend(std::iter::repeat_n(b'\\' as u16, bs));
        }
        bs = 0;
        out.push(c);
    }
    out.extend(std::iter::repeat_n(b'\\' as u16, bs * 2));
    out.push(b'"' as u16);
    out
}

/// 子を、その子の子がパッケージの外で起きる指定で起こす（隠れて・切り離して）。戻りは pid
pub fn spawn_breakaway(exe: &Path, args: &[&OsStr], cwd: Option<&Path>) -> io::Result<u32> {
    breakaway(exe, args, cwd, 0).map(|(pid, _)| pid)
}
/// spawn_breakaway のあと、起こし役が終わるまで待つ（起こし役は孫を起こしてすぐ終わる）。戻りは終わりの値。`ms` のあいだに終わらなければ None
pub fn spawn_breakaway_wait(exe: &Path, args: &[&OsStr], cwd: Option<&Path>, ms: u32) -> io::Result<Option<u32>> {
    breakaway(exe, args, cwd, ms).map(|(_, code)| code)
}
fn breakaway(exe: &Path, args: &[&OsStr], cwd: Option<&Path>, wait_ms: u32) -> io::Result<(u32, Option<u32>)> {
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
    let mut line = quote(exe.as_os_str());
    for a in args {
        line.push(b' ' as u16);
        line.extend(quote(a));
    }
    line.push(0);
    let exe_w: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let cwd_w: Option<Vec<u16>> = cwd.map(|d| d.as_os_str().encode_wide().chain(Some(0)).collect());
    unsafe {
        let mut size = 0usize;
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
        let mut buf = vec![0u8; size];
        let list = buf.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if InitializeProcThreadAttributeList(list, 1, 0, &mut size) == 0 {
            return Err(io::Error::last_os_error());
        }
        let policy: u32 = BREAKAWAY_ENABLE_PROCESS_TREE;
        if UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY as usize,
            &policy as *const u32 as *const core::ffi::c_void,
            std::mem::size_of::<u32>(),
            std::ptr::null_mut(),
            std::ptr::null(),
        ) == 0
        {
            let e = io::Error::last_os_error();
            DeleteProcThreadAttributeList(list);
            return Err(e);
        }
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si.lpAttributeList = list;
        let run = |flags: u32| -> io::Result<(u32, Option<u32>)> {
            let mut l = line.clone();
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                exe_w.as_ptr(),
                l.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                flags | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT | DETACHED_PROCESS | CREATE_NO_WINDOW,
                std::ptr::null(),
                cwd_w.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
                &si.StartupInfo,
                &mut pi,
            );
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut code = 0u32;
            let ended = wait_ms > 0 && WaitForSingleObject(pi.hProcess, wait_ms) == 0 && GetExitCodeProcess(pi.hProcess, &mut code) != 0;
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            Ok((pi.dwProcessId, ended.then_some(code)))
        };
        let r = run(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| run(0));
        DeleteProcThreadAttributeList(list);
        r
    }
}

/// 親のモデルが作業メモリから追い出されにくくする（親の作業メモリが 29MB まで減り、打鍵が 39ms から 66ms に遅くなった）。
/// メモリの優先度をふつうにし、作業メモリの下限の目安（固くない。足りなくなれば Windows は下回らせる）を `min_mb` にする。戻りは（優先度, 下限）が伝わったか
pub fn keep_memory(min_mb: usize) -> (bool, bool) {
    use windows_sys::Win32::System::Memory::SetProcessWorkingSetSizeEx;
    use windows_sys::Win32::System::Threading::{ProcessMemoryPriority, MEMORY_PRIORITY_INFORMATION, MEMORY_PRIORITY_NORMAL};
    let mp = MEMORY_PRIORITY_INFORMATION { MemoryPriority: MEMORY_PRIORITY_NORMAL };
    unsafe {
        let a = SetProcessInformation(
            GetCurrentProcess(),
            ProcessMemoryPriority,
            &mp as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        ) != 0;
        let b = SetProcessWorkingSetSizeEx(GetCurrentProcess(), min_mb << 20, (min_mb << 20) * 3, 0) != 0;
        (a, b)
    }
}

/// プログラムを、隠したコンソールを持たせて起こす（PowerShell は、コンソールの無い DETACHED_PROCESS では動かずに終わることがある）。
/// 本物の IME で打つ試しの台本を、Store 版のアプリの外で動かすため（`run-outside`）。戻りは pid
pub fn spawn_hidden(exe: &Path, args: &[&OsStr]) -> io::Result<u32> {
    use windows_sys::Win32::System::Threading::STARTUPINFOW;
    let mut line = quote(exe.as_os_str());
    for a in args {
        line.push(b' ' as u16);
        line.extend(quote(a));
    }
    line.push(0);
    let exe_w: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let run = |flags: u32| -> io::Result<u32> {
            let mut l = line.clone();
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(exe_w.as_ptr(), l.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, flags | CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW, std::ptr::null(), std::ptr::null(), &si, &mut pi);
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            Ok(pi.dwProcessId)
        };
        run(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| run(0))
    }
}
