//! 저장 공간 분석: 파일이 시스템·프로그램의 것인지 내 파일인지 가리고, 지워도 되는지 살펴볼 파일을 고른다.
//! 가리기 어려우면 '내 파일'이 아니라 지우면 안 되는 쪽으로 본다.
use crate::{dups, usage};
use std::path::Path;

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
    #[cfg(test)]
    if let Some(p) = in_temp(p) {
        return names(p);
    }
    // 리눅스에서 화면을 시험할 때 이 폴더를 드라이브로 본다
    #[cfg(debug_assertions)]
    if let Some(d) = std::env::var_os("NDIR_SYSROOT") {
        if let Ok(p) = p.strip_prefix(d) {
            return names(p);
        }
    }
    names(p)
}
/// 시험용 임시 폴더는 Windows 에서는 AppData, Mac 에서는 시스템 폴더 안에 있으므로, 시험할 때는 그곳을 드라이브 맨 위로 본다
#[cfg(test)]
fn in_temp(p: &Path) -> Option<&Path> {
    p.strip_prefix(std::env::temp_dir()).ok()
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
    #[cfg(test)]
    if in_temp(p).is_some() {
        return None;
    }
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

/// 폴더 하나에서 본 것. 프로그램 폴더인지는 위아래 폴더를 함께 봐야 알 수 있어, 다 훑은 뒤 settle 이 정한다
#[derive(Clone, Copy, Default)]
pub struct Fact {
    /// 자리만 보고 가린 곳
    pub place: Zone,
    pub exe: bool,
    pub dll: bool,
    pub dev: bool,
    /// 여러 가지가 모이는 폴더(맨 위, 사용자, 다운로드 등). 실행 파일이 있어도 프로그램 폴더로 보지 않는다
    loose: bool,
    /// bin 처럼 프로그램의 일부가 들어가는 이름
    bin: bool,
}
pub fn fact<S: AsRef<str>>(p: &Path, files: &[S], subs: &[S]) -> Fact {
    let v = parts(p);
    let ext = |any: &[&str]| {
        files.iter().any(|f| {
            Path::new(f.as_ref())
                .extension()
                .is_some_and(|x| any.iter().any(|e| x.eq_ignore_ascii_case(e)))
        })
    };
    Fact {
        place: place(p, &v),
        exe: ext(&["exe"]),
        dll: ext(&["dll", "ocx", "pyd"]),
        dev: dups::dev_dir(p, files, subs),
        loose: v.is_empty()
            || is(&v, 0, &["users"]) && v.len() <= 2
            || v.last().is_some_and(|n| dups::home_sub(n))
            || subs.iter().any(|s| dups::home_sub(s.as_ref())),
        bin: v.last().is_some_and(|n| part_name(n)),
    }
}
fn place(_p: &Path, v: &[String]) -> Zone {
    #[cfg(target_os = "macos")]
    if let Some(z) = mac_place(_p) {
        return z;
    }
    by_place(v)
}
fn part_name(n: &str) -> bool {
    const NAMES: [&str; 17] = [
        "bin", "lib", "libs", "x64", "x86", "win32", "win64", "amd64", "arm64", "binaries", "dll", "dlls", "plugin", "plugins",
        "runtime", "engine", "redist",
    ];
    NAMES.contains(&n) || n.starts_with(|c: char| c.is_ascii_digit()) && n.contains('.')
}
/// 폴더를 하나 읽어 본다 (훑는 범위 밖의 위쪽 폴더용)
fn look(p: &Path) -> (Fact, Vec<String>) {
    let (mut files, mut subs): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        match e.file_type() {
            Ok(t) if t.is_dir() => subs.push(n),
            _ => files.push(n),
        }
    }
    let f: Vec<&str> = files.iter().map(String::as_str).collect();
    let s: Vec<&str> = subs.iter().map(String::as_str).collect();
    (fact(p, &f, &s), subs)
}
/// 바로 아래(실행 파일이 옆에 있을 때)나 bin 같은 이름의 폴더 안에 부품(dll)이 있는가
fn parts_below(p: &Path, f: &Fact, subs: &[String], deep: usize) -> bool {
    subs.iter().take(200).any(|s| {
        if !f.exe && !part_name(&s.to_lowercase()) {
            return false;
        }
        let q = p.join(s);
        let (g, more) = look(&q);
        g.place == Zone::Mine && !g.loose && (g.dll || deep > 0 && parts_below(&q, &g, &more, deep - 1))
    })
}
/// 고른 폴더의 위쪽을 보고 정한다 → (프로그램·개발 폴더 안이면 그 구분, 가까운 위 폴더에 실행 파일이 있으면 4에서 한 단계마다 1씩 줄인 값)
fn above(root: &Path) -> (Option<Zone>, u8) {
    let (mut zone, mut near) = (None, 0);
    for (k, p) in root.ancestors().skip(1).enumerate() {
        let (f, subs) = look(p);
        if f.place != Zone::Mine {
            zone = zone.or(Some(f.place));
        } else if f.dev {
            zone = zone.or(Some(Zone::Dev));
        } else if !f.loose && (f.dll || parts_below(p, &f, &subs, 2)) {
            zone = zone.or(Some(Zone::Program));
        }
        if f.loose || zone.is_some() {
            break;
        }
        if f.exe && near == 0 {
            near = 4u8.saturating_sub(k as u8);
        }
    }
    (zone, near)
}
/// 폴더마다 드는 곳을 정한다. 번호는 위 폴더가 언제나 더 작다.
/// → (드는 곳, 자기나 가까운 위 폴더에 실행 파일이 있는가)
pub fn settle(root: &Path, up: &[usize], f: &[Fact]) -> (Vec<Zone>, Vec<bool>) {
    let n = f.len();
    let mut prog = vec![false; n];
    for i in 0..n {
        if !f[i].dll || f[i].loose || f[i].place != Zone::Mine {
            continue;
        }
        // 부품(dll)이 든 폴더에서, 프로그램의 맨 위로 보이는 폴더까지 올라간다
        let mut k = i;
        prog[k] = true;
        while k != 0 {
            let p = up[k];
            if f[p].loose || f[p].place != Zone::Mine || !(f[p].exe || f[k].bin) {
                break;
            }
            k = p;
            prog[k] = true;
        }
    }
    let (first, by) = above(root);
    // 실행 파일이 있는 폴더에서 세 단계 아래까지를 가깝다고 본다
    let (mut z, mut near) = (vec![Zone::Mine; n], vec![0u8; n]);
    for i in 0..n {
        let top = if i == 0 { first } else { Some(z[up[i]]) };
        z[i] = match (f[i].place, top) {
            (Zone::Mine, Some(t @ (Zone::Program | Zone::Dev))) => t,
            (Zone::Mine, _) if prog[i] => Zone::Program,
            (Zone::Mine, _) if f[i].dev => Zone::Dev,
            (p, _) => p,
        };
        let from = if i == 0 { by } else { near[up[i]] };
        near[i] = match (f[i].loose, f[i].exe) {
            (true, _) => 0,
            (_, true) => 4,
            _ => from.saturating_sub(1),
        };
    }
    (z, near.into_iter().map(|x| x > 0).collect())
}

/// 사람이 만들거나 받아 두는 종류의 파일인가. ts 는 영상이 아니라 코드로 본다
fn personal(ext: &str) -> bool {
    ext != "ts" && ["문서", "사진·그림", "동영상", "음악·녹음", "압축 파일"].contains(&usage::kind_of(ext))
}
/// 파일이 어디에 드는가. dir = 그 파일이 있는 폴더, system = 시스템 속성이 붙어 있음
/// near = 가까운 위 폴더에 실행 파일이 있음
pub fn file(dir: Zone, near: bool, at: &Path, name: &str, system: bool) -> Zone {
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
            } else if near && !personal(ext) {
                Zone::Program // 실행 파일 가까이에 있는, 무엇인지 모르는 파일은 그 프로그램의 자료로 본다
            } else {
                Zone::Mine
            }
        }
        // 개발 폴더에 둔 문서·사진·영상은 내 파일이다. ts 는 영상이 아니라 코드로 본다
        Zone::Dev if !system && personal(ext) && by_place(&parts(at)) != Zone::Dev => Zone::Mine,
        z => z,
    }
}

pub struct Look<'a> {
    /// 그 파일이 있는 폴더와 그 폴더가 드는 곳
    pub at: &'a [String],
    pub dir: Zone,
    /// 가까운 위 폴더에 실행 파일이 있음
    pub near: bool,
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
    // 무엇인지 모르는 큰 파일은 프로그램의 자료나 가상 디스크·메일 보관함일 수 있어 권하지 않는다
    if !personal(ext) || f.near {
        return None;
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
        assert_eq!(file(Zone::Mine, false, root, "hiberfil.sys", true), Zone::Memory);
        assert_eq!(file(Zone::Mine, false, root, "보고서.hwp", false), Zone::Mine);
        assert_eq!(file(Zone::Mine, false, root, "NTUSER.DAT", false), Zone::System);
        assert_eq!(file(Zone::Mine, false, root, "비밀.bin", true), Zone::System);
        assert_eq!(file(Zone::Dev, false, Path::new("/일/앱"), "발표.mp4", false), Zone::Mine);
        assert_eq!(file(Zone::Dev, false, Path::new("/일/앱"), "main.ts", false), Zone::Dev);
        assert_eq!(
            file(Zone::Dev, false, Path::new("/일/앱/node_modules/a"), "a.zip", false),
            Zone::Dev
        );
        assert_eq!(file(Zone::Mine, true, root, "four.pak", false), Zone::Program);
        assert_eq!(file(Zone::Mine, true, root, "휴가.mp4", false), Zone::Mine);
        assert_eq!(file(Zone::Program, false, root, "설명.pdf", false), Zone::Program);
    }
    #[test]
    fn advice() {
        let go = |at: &str, zone, name: &str, size, days: i64| {
            advise(&Look {
                at: &v(at),
                dir: zone,
                near: name.starts_with("옆"),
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
        for n in ["one.pak", "archive.pst", "디스크.vhdx", "옆에 exe 가 있는 영상.mp4"] {
            assert_eq!(go("Users/kim/Documents", Zone::Mine, n, 900 * MB, 900), None, "{n}");
        }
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
