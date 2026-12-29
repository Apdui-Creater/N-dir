//! 설치. 파일 이름에 "Setup" 이 들어간 채로 실행되면 자신을 설치 폴더에 넣고(install),
//! `--setup` 으로 실행되면 바로가기를 어디에 만들지 고르는 마무리 창을 띄운다(finish). 2.5 설치 흐름과 같다.
use eframe::egui;
#[cfg(windows)]
use std::path::{Path, PathBuf};

pub fn is_installer() -> bool {
    cfg!(windows)
        && std::env::current_exe()
            .ok()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
            .map_or(false, |s| s.contains("setup"))
}

#[cfg(windows)]
fn msg(text: &str, flags: u32) -> i32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW;
    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (t, c) = (w(text), w(&format!("N-dir {} 설치", crate::VERSION)));
    unsafe { MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), flags | 0x10000 | 0x40000) } // 맨 앞에, 항상 위에
}
#[cfg(windows)]
fn running() -> bool {
    crate::sys::tool("tasklist.exe")
        .args(["/fi", "imagename eq N-dir.exe", "/fo", "csv", "/nh"])
        .output()
        .map_or(false, |o| {
            String::from_utf8_lossy(&o.stdout).to_lowercase().contains("n-dir.exe")
        })
}
#[cfg(windows)]
pub fn dest_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("Programs")
        .join("N-dir")
}

/// 설치 폴더 안의 실행 파일만 새것으로 바꾼다. 폴더를 통째로 바꿔치기하지 않는 이유: N-dir 에서 연 프로그램이
/// 설치 폴더를 작업 폴더로 붙잡고 있으면 폴더 이름을 바꿀 수 없어 설치가 실패한다(os error 32).
/// 새 파일을 옆에 다 써 놓고 한 번에 바꾸므로 중간에 실패해도 기존 실행 파일은 남는다. 예전 판(파이썬판)이 남긴 다른 파일은 지울 수 있는 만큼 지운다.
#[cfg(windows)]
pub fn place(me: &Path, dest: &Path) -> std::io::Result<()> {
    // 안전장치: 설치 위치가 온전한 경로가 아니면(환경 변수가 비어 있는 등) 멈춤 — 아래에서 그 폴더 안의 다른 파일을 지우기 때문
    if !dest.is_absolute() || dest.file_name().map_or(true, |n| n != "N-dir") {
        return Err(std::io::Error::other(format!(
            "설치 위치를 알 수 없습니다: {}",
            dest.display()
        )));
    }
    std::fs::create_dir_all(dest)?;
    let (exe, new) = (dest.join("N-dir.exe"), dest.join("N-dir.exe.new"));
    let _ = std::fs::remove_file(&new);
    // 읽어서 새로 씀: 그냥 복사하면 '인터넷에서 받은 파일' 표시까지 따라가 실행할 때마다 경고가 뜰 수 있음
    std::fs::write(&new, std::fs::read(me)?)?;
    // 백신이 방금 닫힌 실행 파일을 잠깐 붙잡고 검사하는 일이 있어, 잠시 간격을 두고 몇 번 다시 시도
    let mut last = None;
    for n in 0..12 {
        match std::fs::rename(&new, &exe) {
            Ok(()) => {
                last = None;
                break;
            }
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(250 + 100 * n));
            }
        }
    }
    if let Some(e) = last {
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
    // 예전 파이썬판(2.x)이 남긴 것만 정리: 그 판의 표식인 _internal 폴더가 있을 때에 한해, 그 판이 깔았던 것들만 지운다.
    // 설치 폴더에 사용자가 따로 넣어 둔 파일이 있더라도 건드리지 않는다. 못 지우는 것은 그대로 둠(설치 자체는 끝난 상태)
    if dest.join("_internal").is_dir() {
        let _ = std::fs::remove_dir_all(dest.join("_internal"));
        let _ = std::fs::remove_dir_all(dest.join("licenses"));
        for f in ["읽어보기.txt", "README.txt", "설치.bat"] {
            let _ = std::fs::remove_file(dest.join(f));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub fn install() {
    let dest = dest_dir();
    let old = dest.join("N-dir.exe").exists();
    let mut text = format!("설치할 버전: N-dir {}\n", crate::VERSION);
    if old {
        let now = installed_version().unwrap_or_else(|| "알 수 없음 (이전 버전)".into());
        text += &format!("지금 설치된 버전: {now}\n");
    }
    text += &format!("\n설치 위치: {}\n관리자 권한 없이 내 계정에만 설치됩니다.\n", dest.display());
    if old {
        text += "\n지금 설치된 N-dir 를 위의 버전으로 바꿉니다.\n즐겨찾기·확장자 색상 등 내 설정은 그대로 유지됩니다.\n";
    }
    if msg(&(text + "\n계속할까요?"), 0x24) != 6 {
        return;
    } // 예/아니요
    while running() {
        if msg("N-dir 가 실행 중입니다.\nN-dir 를 닫은 뒤 [확인] 을 눌러 주세요.", 0x31) != 1 {
            return;
        }
    }
    let Ok(me) = std::env::current_exe() else {
        msg("설치 파일의 위치를 알 수 없어 설치하지 못했습니다.", 0x10);
        return;
    };
    if let Err(e) = place(&me, &dest) {
        msg(
            &format!(
                "설치하지 못했습니다.\n\n{e}\n\nN-dir 가 켜져 있으면 닫고 다시 실행해 주세요.\n닫았는데도 이 창이 뜨면 백신이 파일을 검사하는 중일 수 있으니 잠시 뒤 다시 실행해 주세요."
            ),
            0x10,
        );
        return;
    }
    // Windows 는 아이콘을 기억해 두고 쓴다. 바로가기에 예전 아이콘이 남지 않게 다시 읽으라고 알린다
    unsafe {
        use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
    }
    if let Err(e) = std::process::Command::new(dest.join("N-dir.exe")).arg("--setup").spawn() {
        msg(
            &format!(
                "설치는 됐지만 마무리 창을 열지 못했습니다.\n{}\n\n{e}",
                dest.join("N-dir.exe").display()
            ),
            0x30,
        );
    }
}
#[cfg(not(windows))]
pub fn install() {}

#[cfg(windows)]
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\N-dir";
/// Windows 의 "설치된 앱" 목록에 올림 → 거기서 [제거] 를 누르면 `N-dir.exe --uninstall` 이 실행된다. 설치 폴더에 있을 때만.
#[cfg(windows)]
fn register_uninstall() {
    let Ok(exe) = std::env::current_exe() else { return };
    if exe.parent() != Some(dest_dir().as_path()) {
        return;
    }
    let (exe_s, dir_s) = (exe.to_string_lossy().into_owned(), dest_dir().to_string_lossy().into_owned());
    let kb = std::fs::metadata(&exe).map_or(0, |m| m.len() / 1024).to_string();
    let add = |name: &str, kind: &str, val: &str| {
        let _ = crate::sys::tool("reg.exe")
            .args(["add", UNINSTALL_KEY, "/v", name, "/t", kind, "/d", val, "/f"])
            .output();
    };
    add("DisplayName", "REG_SZ", "N-dir");
    add("DisplayVersion", "REG_SZ", crate::VERSION);
    add("Publisher", "REG_SZ", "N-dir");
    add("DisplayIcon", "REG_SZ", &exe_s);
    add("InstallLocation", "REG_SZ", &dir_s);
    add("UninstallString", "REG_SZ", &format!("\"{exe_s}\" --uninstall"));
    add("EstimatedSize", "REG_DWORD", &kb);
    add("NoModify", "REG_DWORD", "1");
    add("NoRepair", "REG_DWORD", "1");
}
/// 지금 설치되어 있는 버전 (설치할 때 "설치된 앱" 목록에 적어 둔 값). 적힌 것이 없으면 None
#[cfg(windows)]
fn installed_version() -> Option<String> {
    let o = crate::sys::tool("reg.exe").args(["query", UNINSTALL_KEY, "/v", "DisplayVersion"]).output().ok()?;
    reg_value(&String::from_utf8_lossy(&o.stdout))
}
/// `reg query` 가 찍은 글에서 값만 뽑는다: "    DisplayVersion    REG_SZ    3.0.8" → "3.0.8"
#[cfg(any(windows, test))]
fn reg_value(out: &str) -> Option<String> {
    let v = out.lines().find_map(|l| l.split_once("REG_SZ"))?.1.trim();
    (!v.is_empty()).then(|| v.to_string())
}
/// 제거: 바로가기·자동 실행 등록·"설치된 앱" 등록을 지우고, 프로그램 폴더는 이 프로그램이 끝난 뒤 지워지게 한다.
/// 내 설정(즐겨찾기·창 배치)은 물어보고, 원할 때만 지운다.
#[cfg(windows)]
pub fn uninstall() {
    let dest = dest_dir();
    if msg(
        &format!(
            "N-dir {} 을(를) 이 컴퓨터에서 제거할까요?\n\n제거 대상: {}\n바탕화면·시작 메뉴 바로가기, 자동 실행 등록",
            crate::VERSION,
            dest.display()
        ),
        0x24 | 0x100,
    ) != 6
    {
        return;
    }
    let others = || {
        crate::sys::tool("tasklist.exe")
            .args(["/fi", "imagename eq N-dir.exe", "/fo", "csv", "/nh"])
            .output()
            .map_or(0, |o| {
                String::from_utf8_lossy(&o.stdout).to_lowercase().matches("n-dir.exe").count()
            })
    };
    while others() > 1 {
        if msg(
            "N-dir 가 실행 중입니다.\nN-dir 창을 모두 닫은 뒤 [확인] 을 눌러 주세요.",
            0x31,
        ) != 1
        {
            return;
        }
    }
    let wipe = msg(
        "내 설정(즐겨찾기·창 배치·저장한 배치)도 함께 지울까요?\n\n[아니요] 를 누르면 설정은 남겨 두어, 다시 설치했을 때 그대로 쓸 수 있습니다.",
        0x24 | 0x100,
    ) == 6;
    let _ = crate::sys::tool("powershell.exe").args(["-NoProfile", "-Command", "foreach ($k in 'Desktop','Programs') { Remove-Item -LiteralPath (Join-Path ([Environment]::GetFolderPath($k)) 'N-dir.lnk') -ErrorAction SilentlyContinue }"]).output();
    let _ = crate::sys::tool("reg.exe")
        .args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "N-dir",
            "/f",
        ])
        .output();
    let _ = crate::sys::tool("reg.exe").args(["delete", UNINSTALL_KEY, "/f"]).output();
    if wipe {
        if let Some(d) = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("N-dir")) {
            let _ = std::fs::remove_dir_all(d);
        }
    }
    msg(
        if wipe {
            "N-dir 를 제거했습니다. 내 설정도 지웠습니다."
        } else {
            "N-dir 를 제거했습니다. 내 설정은 남겨 두었습니다."
        },
        0x40,
    );
    // 실행 중인 자기 자신은 지울 수 없으므로, 이 프로그램이 끝나고 2초쯤 뒤에 폴더를 지우도록 맡겨 둠. 설치 폴더에서 실행된 경우에만
    if std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) == Some(dest.clone())
        && dest.ends_with("Programs\\N-dir")
    {
        remove_later(&dest);
    }
}
#[cfg(not(windows))]
pub fn uninstall() {}
/// 2초쯤 뒤에 폴더를 지우도록 맡긴다
#[cfg(windows)]
fn remove_later(dir: &Path) {
    use std::os::windows::process::CommandExt;
    let _ = crate::sys::tool("cmd.exe")
        .raw_arg(format!(
            "/d /s /c \"\"{}\" -n 3 127.0.0.1 >nul & rmdir /s /q \"{}\"\"",
            crate::sys::path("ping.exe").display(),
            dir.display()
        ))
        .current_dir(std::env::temp_dir())
        .spawn();
}

/// 바탕화면('Desktop')·시작 메뉴('Programs')에 바로가기를 만든다 → 오류 문구('' 이면 성공)
#[cfg(windows)]
fn make_shortcuts(places: &[&str]) -> String {
    let Ok(exe) = std::env::current_exe() else {
        return "실행 파일 위치를 알 수 없음".into();
    };
    let q = crate::sys::quote;
    let (exe_s, dir_s) = (
        exe.to_string_lossy().into_owned(),
        exe.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
    );
    let cmd = format!(
        "foreach ($k in {}) {{ $d = [Environment]::GetFolderPath($k); $s = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $d 'N-dir.lnk')); $s.TargetPath = {}; $s.Arguments = ''; $s.WorkingDirectory = {}; $s.IconLocation = {}; $s.Description = 'N-dir 파일 탐색기'; $s.Save() }}",
        places.iter().map(|p| q(p)).collect::<Vec<_>>().join(","),
        q(&exe_s),
        q(&dir_s),
        q(&format!("{exe_s},0"))
    );
    match crate::sys::tool("powershell.exe").args(["-NoProfile", "-Command", &cmd]).output() {
        Ok(o) if o.status.success() => String::new(),
        Ok(o) => {
            let t = String::from_utf8_lossy(&o.stderr).trim().to_string();
            if t.is_empty() {
                "바로가기 만들기 실패".into()
            } else {
                t
            }
        }
        Err(e) => e.to_string(),
    }
}

/// 바탕 화면에 "N-dir - 이름" 바로가기를 만든다. 이 바로가기는 상태 파일을 넘겨 N-dir 를 열어 그 배치로 시작하게 한다. 돌려주는 값: 빈 글자 = 성공
#[cfg(windows)]
pub fn state_shortcut(name: &str, file: &std::path::Path) -> String {
    let Ok(exe) = std::env::current_exe() else {
        return "실행 파일 위치를 알 수 없음".into();
    };
    let q = crate::sys::quote;
    let (exe_s, dir_s) = (
        exe.to_string_lossy().into_owned(),
        exe.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
    );
    // 바탕 화면 위치는 Windows 에 물어봄 (OneDrive 로 옮겨진 경우 포함)
    let cmd = format!(
        "$d = [Environment]::GetFolderPath('Desktop'); $s = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $d {})); $s.TargetPath = {}; $s.Arguments = {}; $s.WorkingDirectory = {}; $s.IconLocation = {}; $s.Description = 'N-dir 파일 탐색기 (저장한 상태로 열기)'; $s.Save()",
        q(&format!("N-dir - {name}.lnk")),
        q(&exe_s),
        q(&format!("\"{}\"", file.to_string_lossy())),
        q(&dir_s),
        q(&format!("{exe_s},0"))
    );
    match crate::sys::tool("powershell.exe").args(["-NoProfile", "-Command", &cmd]).output() {
        Ok(o) if o.status.success() => String::new(),
        Ok(o) => {
            let t = String::from_utf8_lossy(&o.stderr).trim().to_string();
            if t.is_empty() {
                "바로가기 만들기 실패".into()
            } else {
                t
            }
        }
        Err(e) => e.to_string(),
    }
}

struct Finish {
    pick: std::sync::Arc<std::sync::Mutex<(bool, bool, bool)>>,
}
impl eframe::App for Finish {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let mut p = self.pick.lock().unwrap();
        ui.painter()
            .rect_filled(ui.max_rect(), 0.0, egui::Color32::from_rgb(246, 247, 248));
        egui::Frame::new()
            .inner_margin(egui::Margin::symmetric(22, 18))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 9.0;
                ui.label(
                    egui::RichText::new(format!("N-dir {} 설치가 거의 끝났습니다.", crate::VERSION))
                        .strong()
                        .size(15.0),
                );
                ui.label(
                    egui::RichText::new(format!("설치된 버전: {}", crate::VERSION))
                        .color(egui::Color32::from_rgb(14, 122, 100)),
                );
                ui.label("바로가기를 어디에 만들지 골라 주세요.");
                ui.checkbox(&mut p.0, "바탕화면에 바로가기 만들기");
                ui.checkbox(&mut p.1, "시작 메뉴에 등록 (윈도우 검색에서 \"N-dir\" 로 찾을 수 있게 됨)");
                ui.checkbox(&mut p.2, "설치를 마치면 N-dir 바로 실행");
                ui.label(
                    egui::RichText::new("이전 버전을 쓰던 경우 즐겨찾기·확장자 색상은 그대로 이어받습니다.")
                        .color(egui::Color32::from_rgb(110, 110, 110)),
                );
                ui.label(
                    egui::RichText::new(
                        "설치를 마친 뒤 PC 를 한 번 다시 시작하시길 권합니다.\n다시 시작하기 전에는 백신이 만들어 둔 숨은 폴더가 목록 맨 위에 보일 수 있습니다.",
                    )
                    .color(egui::Color32::from_rgb(110, 110, 110)),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if ui.add(egui::Button::new("   완료   ")).clicked() {
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
    }
}

/// 설치 마무리 창. 창을 그냥 닫아도 고른 대로 진행한다.
pub fn finish() -> eframe::Result {
    let pick = std::sync::Arc::new(std::sync::Mutex::new((true, true, true)));
    let p2 = pick.clone();
    let opt = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([520.0, 326.0])
            .with_resizable(false)
            .with_title(format!("N-dir {} 설치", crate::VERSION))
            .with_icon(crate::app_icon()),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "N-dir 설치",
        opt,
        Box::new(move |cc| {
            crate::fonts(&cc.egui_ctx);
            Ok(Box::new(Finish { pick: p2 }))
        }),
    )?;
    let (_desk, _menu, run) = *pick.lock().unwrap();
    #[cfg(windows)]
    register_uninstall();
    #[cfg(windows)]
    {
        let places: Vec<&str> = [("Desktop", _desk), ("Programs", _menu)]
            .iter()
            .filter(|x| x.1)
            .map(|x| x.0)
            .collect();
        if !places.is_empty() {
            let err = make_shortcuts(&places);
            if !err.is_empty() {
                msg(&format!("바로가기를 만들지 못했습니다.\n{err}"), 0x30);
            }
        }
    }
    if run {
        if let Ok(me) = std::env::current_exe() {
            let _ = std::process::Command::new(me).spawn();
        }
    }
    Ok(())
}

#[cfg(test)]
mod text_tests {
    #[test]
    fn reads_installed_version() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\N-dir\r\n    DisplayVersion    REG_SZ    3.0.9-beta.6\r\n\r\n";
        assert_eq!(super::reg_value(out).as_deref(), Some("3.0.9-beta.6"));
        assert_eq!(super::reg_value(""), None);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn removes_folder_later() {
        let d = crate::walk::temp("지울 폴더");
        std::fs::write(d.join("a.txt"), "1").unwrap();
        remove_later(&d);
        assert!(d.exists());
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if !d.exists() {
                return;
            }
        }
        panic!("15초가 지나도 남아 있음");
    }
    #[test]
    fn place_replaces_old_folder() {
        let d = std::env::temp_dir().join(format!("ndir_setup_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let dest = d.join("N-dir");
        std::fs::create_dir_all(dest.join("_internal")).unwrap();
        std::fs::write(dest.join("N-dir.exe"), "old python build").unwrap();
        std::fs::write(dest.join("_internal/x.dll"), "x").unwrap();
        std::fs::write(dest.join("읽어보기.txt"), "2.x").unwrap();
        std::fs::write(dest.join("내가 넣은 파일.txt"), "사용자 것").unwrap();
        let me = d.join("N-dir_Setup.exe");
        std::fs::write(&me, "new").unwrap();
        place(&me, &dest).unwrap();
        assert_eq!(std::fs::read_to_string(dest.join("N-dir.exe")).unwrap(), "new");
        assert!(!dest.join("_internal").exists() && !dest.join("N-dir.exe.new").exists());
        assert!(!dest.join("읽어보기.txt").exists(), "2.x 가 깔았던 파일은 정리");
        assert!(
            dest.join("내가 넣은 파일.txt").exists(),
            "사용자가 넣어 둔 파일은 건드리지 않음"
        );
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 2);
        // 바꾸지 못했을 때(받는 자리가 폴더라 이름을 바꿀 수 없는 경우로 흉내) 기존 것이 그대로 남고 .new 도 남지 않음
        let broken = d.join("막힌곳").join("N-dir");
        std::fs::create_dir_all(broken.join("N-dir.exe")).unwrap();
        assert!(place(&me, &broken).is_err());
        assert!(broken.join("N-dir.exe").is_dir() && !broken.join("N-dir.exe.new").exists());
        let fresh = d.join("없던곳").join("N-dir");
        place(&me, &fresh).unwrap();
        assert!(fresh.join("N-dir.exe").exists());
    }
}
