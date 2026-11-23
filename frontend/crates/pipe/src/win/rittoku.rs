// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// Rittoku IME：この プロセスが Store 版（MSIX）のアプリの中か（Claude のデスクトップアプリなど）。
/// その中で起こした子は、%LOCALAPPDATA%・%APPDATA% への書き込みがアプリの写しへ入る
pub fn in_package() -> bool {
    use windows_sys::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
    use windows_sys::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
    let mut len = 0u32;
    unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) == ERROR_INSUFFICIENT_BUFFER }
}

/// Rittoku IME：`exe --launch-program-outside exe args` を、その子がパッケージの外で起きる指定
/// （PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY の BREAKAWAY_ENABLE_PROCESS_TREE）で起こす。起こし役（`exe` 自身。
/// Rittoku IME のエンジンが持つ口）がすぐに本当のサーバーを起こして終わる。戻りは起こし役の pid
pub fn spawn_detached_outside_package(
    exe: &Path,
    args: &[&OsStr],
    cwd: Option<&Path>,
    env: Option<&[(OsString, OsString)]>,
) -> io::Result<u32> {
    use windows_sys::Win32::System::Threading::{
        DeleteProcThreadAttributeList, InitializeProcThreadAttributeList, UpdateProcThreadAttribute,
        EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_DESKTOP_APP_POLICY,
        STARTUPINFOEXW,
    };
    const BREAKAWAY_ENABLE_PROCESS_TREE: u32 = 1;
    let wide_z = |s: &OsStr| -> Vec<u16> { s.encode_wide().chain(Some(0)).collect() };
    let mut line = quote(exe.as_os_str());
    for a in [OsStr::new("--launch-program-outside"), exe.as_os_str()].into_iter().chain(args.iter().copied()) {
        line.push(u16::from(b' '));
        line.extend(quote(a));
    }
    line.push(0);
    let exe_w = wide_z(exe.as_os_str());
    let cwd_w = cwd.map(|d| wide_z(d.as_os_str()));
    // 0.3.0 から：管理者のプロセスには、ファイルの道を名指す環境変数を外した環境を渡す（spawn_detached と同じ）
    let env_w = env.map(env_block);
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
        let run = |flags: u32| -> io::Result<u32> {
            let mut l = line.clone();
            let mut pi = PROCESS_INFORMATION::default();
            let ok = CreateProcessW(
                exe_w.as_ptr(),
                l.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                flags | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT | DETACHED_PROCESS | CREATE_NO_WINDOW,
                env_w.as_ref().map_or(std::ptr::null(), |e| e.as_ptr() as *const core::ffi::c_void),
                cwd_w.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
                &si.StartupInfo,
                &mut pi,
            );
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            Ok(pi.dwProcessId)
        };
        let r = run(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| run(0));
        DeleteProcThreadAttributeList(list);
        r
    }
}
