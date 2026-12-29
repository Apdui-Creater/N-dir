//! Windows 에 든 프로그램 실행과, 연결된 프로그램으로 열기.
//! 이름만으로 실행하면 Windows 폴더보다 N-dir 이 있는 폴더를 먼저 찾는다. 설치 파일은 다운로드 폴더에서 실행되므로,
//! 거기에 같은 이름의 나쁜 파일이 있으면 그것이 실행된다. 그래서 언제나 Windows 폴더 안의 전체 경로로 실행한다
use std::ffi::OsStr;
#[cfg(windows)]
use std::path::PathBuf;
use std::process::Command;

/// Windows 에 든 프로그램의 전체 경로
#[cfg(windows)]
pub fn path(name: &str) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::SystemInformation::{GetSystemDirectoryW, GetWindowsDirectoryW};
    let top = name == "explorer.exe"; // 탐색기만 System32 가 아니라 그 위에 있다
    let mut b = [0u16; 512];
    let n = unsafe {
        if top {
            GetWindowsDirectoryW(b.as_mut_ptr(), b.len() as u32)
        } else {
            GetSystemDirectoryW(b.as_mut_ptr(), b.len() as u32)
        }
    } as usize;
    let dir = if n > 0 && n < b.len() {
        PathBuf::from(std::ffi::OsString::from_wide(&b[..n]))
    } else {
        PathBuf::from(if top { r"C:\Windows" } else { r"C:\Windows\System32" })
    };
    match name {
        "powershell.exe" => dir.join(r"WindowsPowerShell\v1.0").join(name),
        _ => dir.join(name),
    }
}
/// Windows 에 든 프로그램을 검은 창 없이 실행할 준비
#[cfg(windows)]
pub fn tool(name: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let mut c = Command::new(path(name));
    c.creation_flags(0x0800_0000);
    c
}
#[cfg(not(windows))]
pub fn tool(name: &str) -> Command {
    Command::new(name)
}
/// 명령 프롬프트나 PowerShell 창을 그 폴더에서 연다
#[cfg(windows)]
pub fn console(name: &str, dir: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    let _ = tool("cmd.exe")
        .raw_arg(format!("/d /c start \"\" \"{}\"", path(name).display()))
        .current_dir(dir)
        .spawn();
}

/// PowerShell 의 작은따옴표 글자로. PowerShell 은 둥근 작은따옴표(‘ ’ ‚ ‛)도 따옴표로 보므로 모두 두 번 적는다
#[cfg(any(windows, test))]
pub fn quote(v: &str) -> String {
    let mut s = String::from("'");
    for c in v.chars() {
        if matches!(c, '\'' | '\u{2018}'..='\u{201B}') {
            s.push(c);
        }
        s.push(c);
    }
    s + "'"
}

/// 폴더·파일·주소를 연결된 프로그램으로 연다
#[cfg(windows)]
pub fn open(what: impl AsRef<OsStr>) {
    use std::os::windows::ffi::OsStrExt;
    let w: Vec<u16> = what.as_ref().encode_wide().chain(Some(0)).collect();
    std::thread::spawn(move || unsafe {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
        use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let mut i: SHELLEXECUTEINFOW = std::mem::zeroed();
        i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        i.fMask = SEE_MASK_NOASYNC; // 이 스레드가 곧 끝나므로 여는 일을 마칠 때까지 기다린다
        i.lpFile = w.as_ptr();
        i.nShow = 1;
        ShellExecuteExW(&mut i);
        if com.is_ok() {
            CoUninitialize();
        }
    });
}
#[cfg(not(windows))]
pub fn open(what: impl AsRef<OsStr>) {
    let _ = open::that_detached(what);
}

#[cfg(test)]
mod tests {
    #[test]
    fn quotes() {
        assert_eq!(super::quote("C:\\a b"), "'C:\\a b'");
        assert_eq!(super::quote("it's ‘딜’"), "'it''s ‘‘딜’’'");
    }
    #[cfg(windows)]
    #[test]
    fn tools_are_there() {
        for n in ["cmd.exe", "powershell.exe", "reg.exe", "tasklist.exe", "rundll32.exe", "magnify.exe", "ping.exe", "explorer.exe"] {
            let p = super::path(n);
            assert!(p.is_absolute() && p.is_file(), "{}", p.display());
        }
        // PowerShell 이 따옴표를 그대로 읽는지
        let t = "it's ‘딜’ “검토” $x";
        let o = super::tool("powershell.exe")
            .args([
                "-NoProfile",
                "-Command",
                &format!("[Console]::OutputEncoding = [Text.Encoding]::UTF8; {}", super::quote(t)),
            ])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim_start_matches('\u{feff}').trim(), t);
    }
}
