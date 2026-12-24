//! 저장 공간 분석: 파일이 시스템·프로그램의 것인지 내 파일인지 가리고, 지워도 되는지 살펴볼 파일을 고른다.
//! 가리기 어려우면 '내 파일'이 아니라 지우면 안 되는 쪽으로 본다.
use crate::{dups, usage};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Zone {
    #[default]
    Mine,
    /// 운영체제
    System,
    /// 절전·가상 메모리 파일
    Memory,
    /// 설치한 프로그램
    Program,
    /// 프로그램이 두는 설정·기록
    App,
    /// 프로그램 개발 폴더의 부품
    Dev,
    /// Windows 를 올린 뒤 남은 이전 Windows
    Older,
    Bin,
}
pub const ZONES: usize = 8;

/// 삭제를 권하는 까닭
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    Temp,
    Partial,
    Installer,
    OldDown,
    OldBig,
}
pub const WHYS: [Why; 5] = [Why::Temp, Why::Partial, Why::Installer, Why::OldDown, Why::OldBig];

const DAY: i64 = 24 * 3600;
const MB: u64 = 1 << 20;

/// 드라이브(맨 위 폴더) 아래의 이름들. 모두 소문자
fn parts(p: &Path) -> Vec<String> {
    // 리눅스에서 화면을 시험할 때 이 폴더를 드라이브로 본다
    #[cfg(debug_assertions)]
    if let Some(d) = std::env::var_os("NDIR_SYSROOT") {
        if let Ok(p) = p.strip_prefix(d) {
            return names(p);
        }
    }
    names(p)
}
fn names(p: &Path) -> Vec<String> {
    p.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(n) => Some(n.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect()
}
fn is(v: &[String], i: usize, any: &[&str]) -> bool {
    v.get(i).is_some_and(|s| any.contains(&s.as_str()))
}

/// 자리만 보고 가린다
fn by_place(v: &[String]) -> Zone {
    let Some(top) = v.first() else { return Zone::Mine };
    match top.as_str() {
        "$recycle.bin" | "recycler" => return Zone::Bin,
        "windows.old" => return Zone::Older,
        "windows"
        | "system volume information"
        | "recovery"
        | "perflogs"
        | "boot"
        | "efi"
        | "msocache"
        | "config.msi"
        | "documents and settings" => return Zone::System,
        "program files"
        | "program files (x86)"
        | "programdata"
        | "windowsapps"
        | "xboxgames"
        | "intel"
        | "amd"
        | "nvidia"
        | "drivers" => return Zone::Program,
        s if s.starts_with('$') => return Zone::System,
        _ => {}
    }
    if top == "users" && v.len() > 1 {
        if is(v, 1, &["default", "default user", "all users"]) {
            return Zone::System;
        }
        if is(v, 2, &["appdata"]) {
            return Zone::App;
        }
    }
    if v.iter().any(|s| s == "steamapps") {
        return Zone::Program;
    }
    if v.iter().any(|s| {
        [
            "node_modules",
            "bower_components",
            "site-packages",
            "__pycache__",
            "venv",
            ".git",
        ]
        .contains(&s.as_str())
    }) {
        return Zone::Dev;
    }
    if v.iter().any(|s| s.starts_with('.')) {
        return Zone::App;
    }
    Zone::Mine
}
#[cfg(target_os = "macos")]
fn mac_place(p: &Path) -> Option<Zone> {
    if p.components()
        .any(|c| c.as_os_str() == ".Trash" || c.as_os_str() == ".Trashes")
    {
        return Some(Zone::Bin);
    }
    let hit = p.ancestors().find(|a| match (a.parent(), a.file_name()) {
        (Some(d), Some(n)) => dups::system_dir(d, &n.to_string_lossy()),
        _ => false,
    })?;
    // 외장 디스크는 /Volumes 아래에 있지만 시스템이 아니다
    let hit = if hit == Path::new("/Volumes") {
        p.ancestors().find(|a| {
            a.parent()
                .is_some_and(|d| d != Path::new("/") && a.file_name().is_some_and(|n| dups::system_dir(d, &n.to_string_lossy())))
        })?
    } else {
        hit
    };
    let v = names(hit);
    Some(match v[0].as_str() {
        "applications" => Zone::Program,
        "users" if is(&v, 2, &["library"]) => Zone::App,
        "users" | "volumes" => Zone::Program,
        _ => Zone::System,
    })
}

/// 폴더를 훑는 동안 쓰는 판단. 안에 든 것을 보고 안 폴더(개발 폴더, 프로그램 폴더)는 적어 두고 그 아래에도 적용한다
#[derive(Default)]
pub struct Sorter {
    marks: RwLock<HashMap<PathBuf, Zone>>,
}
impl Sorter {
    pub fn new(root: &Path) -> Self {
        let s = Sorter::default();
        if let Some(d) = dups::in_dev(root) {
            s.marks.write().unwrap().insert(d, Zone::Dev);
        }
        s
    }
    /// 폴더가 어디에 드는가. files·subs 는 그 안에 든 이름
    pub fn dir(&self, p: &Path, files: &[&str], subs: &[&str]) -> Zone {
        #[cfg(target_os = "macos")]
        if let Some(z) = mac_place(p) {
            return z;
        }
        let v = parts(p);
        let z = by_place(&v);
        if z != Zone::Mine {
            return z;
        }
        {
            let m = self.marks.read().unwrap();
            if !m.is_empty() {
                if let Some(z) = p.ancestors().find_map(|a| m.get(a)) {
                    return *z;
                }
            }
        }
        let ext = |e: &str| {
            files
                .iter()
                .any(|f| Path::new(f).extension().is_some_and(|x| x.eq_ignore_ascii_case(e)))
        };
        // 실행 파일과 그 부품(dll)이 함께 있으면 프로그램이 든 폴더. 받은 파일이 모이는 폴더는 뺀다
        let loose = v.is_empty() || is(&v, 0, &["users"]) && v.len() <= 2 || v.last().is_some_and(|n| gather(n));
        let z = if dups::dev_dir(p, files, subs) {
            Zone::Dev
        } else if !loose && ext("exe") && ext("dll") {
            Zone::Program
        } else {
            return Zone::Mine;
        };
        self.marks.write().unwrap().insert(p.to_path_buf(), z);
        z
    }
}
fn gather(name: &str) -> bool {
    dups::home_sub(name) || ["다운로드", "문서", "바탕 화면"].contains(&name)
}

/// 파일이 어디에 드는가. dir = 그 파일이 있는 폴더, system = 시스템 속성이 붙어 있음
pub fn file(dir: Zone, at: &Path, name: &str, system: bool) -> Zone {
    let low = name.to_lowercase();
    let ext = low.rsplit_once('.').map_or("", |x| x.1);
    match dir {
        Zone::Mine => {
            let top = parts(at).is_empty();
            if top && ["pagefile.sys", "swapfile.sys", "hiberfil.sys"].contains(&low.as_str()) {
                Zone::Memory
            } else if system
                || low.starts_with("ntuser.")
                || ext == "sys"
                || low == "desktop.ini"
                || low == "thumbs.db"
                || top && (low.starts_with("dumpstack.log") || low == "bootmgr" || low == "bootnxt")
            {
                Zone::System
            } else {
                Zone::Mine
            }
        }
        // 개발 폴더에 둔 문서·사진·영상은 내 파일이다. ts 는 영상이 아니라 코드로 본다
        Zone::Dev if !by_place(&parts(at)).eq(&Zone::Dev) && !system && ext != "ts" => match usage::kind_of(ext) {
            "문서" | "사진·그림" | "동영상" | "음악·녹음" | "압축 파일" => Zone::Mine,
            _ => Zone::Dev,
        },
        z => z,
    }
}

pub struct Look<'a> {
    /// 그 파일이 있는 폴더와 그 폴더가 드는 곳
    pub at: &'a [String],
    pub dir: Zone,
    pub zone: Zone,
    pub name: &'a str,
    pub size: u64,
    /// 고치거나 이 PC에 생긴 뒤로 지난 시간(초). 어느 하나라도 모르면 None
    pub idle: Option<i64>,
}
pub fn place_names(dir: &Path) -> Vec<String> {
    parts(dir)
}
/// 지워도 되는지 살펴볼 만한 파일이면 그 까닭
pub fn advise(f: &Look) -> Option<Why> {
    let idle = f.idle?;
    if f.size == 0 {
        return None;
    }
    let v = f.at;
    if f.zone == Zone::App {
        let temp = is(v, 0, &["users"]) && is(v, 2, &["appdata"]) && is(v, 3, &["local"]) && is(v, 4, &["temp", "crashdumps"]);
        return (temp && idle > 7 * DAY).then_some(Why::Temp);
    }
    if f.zone != Zone::Mine || f.dir != Zone::Mine {
        return None;
    }
    let low = f.name.to_lowercase();
    let ext = low.rsplit_once('.').map_or("", |x| x.1);
    let down = v.iter().any(|s| s == "downloads" || s == "다운로드");
    if ["crdownload", "part", "partial", "opdownload"].contains(&ext) && down {
        return (idle > 7 * DAY).then_some(Why::Partial);
    }
    if down && ["exe", "msi", "msix", "appx", "iso", "dmg", "pkg"].contains(&ext) && idle > 30 * DAY {
        return Some(Why::Installer);
    }
    if down && idle > 180 * DAY && f.size >= 10 * MB {
        return Some(Why::OldDown);
    }
    (idle > 730 * DAY && f.size >= 100 * MB).then_some(Why::OldBig)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(s: &str) -> Vec<String> {
        s.split('/').filter(|x| !x.is_empty()).map(str::to_lowercase).collect()
    }
    #[test]
    fn places() {
        for (p, z) in [
            ("Windows/System32", Zone::System),
            ("Program Files/Hnc", Zone::Program),
            ("ProgramData", Zone::Program),
            ("$Recycle.Bin/S-1-5", Zone::Bin),
            ("$WinREAgent", Zone::System),
            ("Windows.old/Users/kim/Documents", Zone::Older),
            ("Users/kim/AppData/Local", Zone::App),
            ("Users/kim/.vscode/extensions", Zone::App),
            ("Users/kim/Documents", Zone::Mine),
            ("Users/kim/Documents/Windows", Zone::Mine),
            ("Games/steamapps/common", Zone::Program),
            ("일/앱/node_modules/x", Zone::Dev),
            ("", Zone::Mine),
        ] {
            assert_eq!(by_place(&v(p)), z, "{p}");
        }
    }
    #[test]
    fn files() {
        let root = Path::new("/");
        assert_eq!(file(Zone::Mine, root, "hiberfil.sys", true), Zone::Memory);
        assert_eq!(file(Zone::Mine, root, "보고서.hwp", false), Zone::Mine);
        assert_eq!(file(Zone::Mine, root, "NTUSER.DAT", false), Zone::System);
        assert_eq!(file(Zone::Mine, root, "비밀.bin", true), Zone::System);
        assert_eq!(file(Zone::Dev, Path::new("/일/앱"), "발표.mp4", false), Zone::Mine);
        assert_eq!(file(Zone::Dev, Path::new("/일/앱"), "main.ts", false), Zone::Dev);
        assert_eq!(file(Zone::Dev, Path::new("/일/앱/node_modules/a"), "a.zip", false), Zone::Dev);
        assert_eq!(file(Zone::Program, root, "설명.pdf", false), Zone::Program);
    }
    #[test]
    fn program_folder_and_downloads() {
        let s = Sorter::default();
        assert_eq!(
            s.dir(Path::new("/없는곳/도구"), &["a.exe", "b.DLL"], &["data"]),
            Zone::Program
        );
        assert_eq!(s.dir(Path::new("/없는곳/도구/data"), &["큰것.dat"], &[]), Zone::Program);
        assert_eq!(s.dir(Path::new("/없는곳/Downloads"), &["a.exe", "b.dll"], &[]), Zone::Mine);
        assert_eq!(s.dir(Path::new("/없는곳/자료"), &["a.exe"], &[]), Zone::Mine);
    }
    #[test]
    fn advice() {
        let go = |at: &str, zone, name, size, days: i64| {
            advise(&Look {
                at: &v(at),
                dir: zone,
                zone,
                name,
                size,
                idle: Some(days * DAY),
            })
        };
        let down = "Users/kim/Downloads";
        assert_eq!(go(down, Zone::Mine, "설치.EXE", MB, 40), Some(Why::Installer));
        assert_eq!(go(down, Zone::Mine, "설치.exe", MB, 3), None);
        assert_eq!(go(down, Zone::Mine, "a.crdownload", MB, 10), Some(Why::Partial));
        assert_eq!(go(down, Zone::Mine, "자료.zip", 20 * MB, 200), Some(Why::OldDown));
        assert_eq!(
            go("Users/kim/Documents", Zone::Mine, "옛영상.mp4", 200 * MB, 800),
            Some(Why::OldBig)
        );
        assert_eq!(go("Users/kim/Documents", Zone::Mine, "설치.exe", MB, 400), None);
        assert_eq!(
            go("Users/kim/AppData/Local/Temp/x", Zone::App, "a.tmp", 5, 10),
            Some(Why::Temp)
        );
        assert_eq!(go("Users/kim/AppData/Local/Temp/x", Zone::App, "a.tmp", 5, 1), None);
        assert_eq!(go("Users/kim/AppData/Local/Google", Zone::App, "db", 900 * MB, 900), None);
        assert_eq!(
            go("Windows", Zone::System, "옛것.iso", 900 * MB, 900),
            None,
            "시스템 파일은 권하지 않는다"
        );
    }
}
