//! 중복 파일 찾기: 크기가 같은 파일끼리만 내용을 비교한다(해시). 지우기 직전에는 남길 파일과 한 바이트씩 다시 비교한다.
use crate::walk;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

pub struct Item {
    pub path: PathBuf,
    pub mtime: i64,
    pub pick: bool,
}
pub struct Group {
    pub size: u64,
    pub items: Vec<Item>,
    /// 내용까지 같은 것을 확인함. 거짓이면 크기만 같고 내용은 확인하지 못한 묶음(온라인 전용 파일) → 고를 수 없음
    pub sure: bool,
}
impl Group {
    /// 하나만 남겼을 때 되찾는 크기
    pub fn waste(&self) -> u64 {
        if self.sure {
            self.size * (self.items.len() as u64 - 1)
        } else {
            0
        }
    }
    /// 고르거나 고르지 않게 한다. 묶음 전체를 고르게 되면 바꾸지 않고 false
    pub fn set(&mut self, i: usize, on: bool) -> bool {
        if !self.sure || (on && !self.items.iter().enumerate().any(|(k, x)| k != i && !x.pick)) {
            return false;
        }
        self.items[i].pick = on;
        true
    }
    /// 하나만 남기고 고름. newest 면 가장 최근 것을, 아니면 가장 오래된 것을 남긴다 (같으면 경로가 짧은 것)
    pub fn keep_one(&mut self, newest: bool) {
        if !self.sure {
            return;
        }
        let best = (0..self.items.len()).min_by_key(|&i| {
            let x = &self.items[i];
            (
                if newest { -x.mtime } else { x.mtime },
                x.path.as_os_str().len(),
                x.path.clone(),
            )
        });
        for (i, x) in self.items.iter_mut().enumerate() {
            x.pick = Some(i) != best;
        }
    }
}
#[derive(Default)]
pub struct Found {
    pub groups: Vec<Group>,
    pub files: usize,
    /// 읽지 못한 폴더와 내용을 읽지 못한 파일
    pub unread: Vec<PathBuf>,
    pub missed: usize,
    /// 온라인 전용이라 내용을 비교하지 않은 파일의 수
    pub cloud: usize,
    pub stopped: bool,
}
#[derive(Clone, Default)]
pub struct Opt {
    pub min: u64,
    pub same_name: bool,
    /// Google Drive 처럼 파일이 PC에 있는지 알 수 없는 드라이브: 내용을 읽지 않는다
    pub all_cloud: bool,
}
#[derive(Default)]
pub struct Prog {
    pub files: AtomicUsize,
    /// 내용을 읽는 단계인가
    pub reading: AtomicBool,
    pub done: AtomicU64,
    pub total: AtomicU64,
}

const HEAD: usize = 16 * 1024;

/// 시스템·프로그램 폴더. 여기 있는 같은 파일은 지우면 프로그램이 망가지므로 찾지 않는다
pub fn system_dir(dir: &Path, name: &str) -> bool {
    #[cfg(target_os = "macos")]
    if mac_system_dir(dir, name) {
        return true;
    }
    dir.parent().is_none()
        && (name.starts_with('$')
            || [
                "windows",
                "program files",
                "program files (x86)",
                "programdata",
                "system volume information",
                "recovery",
                "perflogs",
            ]
            .iter()
            .any(|s| name.eq_ignore_ascii_case(s)))
}

/// Mac: 맨 위의 시스템 폴더, 사용자마다의 Library, 그리고 겉으로는 파일 하나로 보이는 묶음 폴더(앱, 사진 보관함 등)
#[cfg(any(target_os = "macos", test))]
fn mac_system_dir(dir: &Path, name: &str) -> bool {
    let any = |v: &[&str], s: &str| v.iter().any(|x| s.eq_ignore_ascii_case(x));
    let top = [
        "Applications",
        "Library",
        "System",
        "Network",
        "Volumes",
        "private",
        "usr",
        "bin",
        "sbin",
        "opt",
        "etc",
        "var",
        "tmp",
        "dev",
        "cores",
    ];
    let bundle = [
        "app",
        "appex",
        "framework",
        "bundle",
        "plugin",
        "kext",
        "xpc",
        "pkg",
        "photoslibrary",
        "photolibrary",
        "aplibrary",
        "musiclibrary",
        "tvlibrary",
        "imovielibrary",
        "theater",
        "fcpbundle",
        "logicx",
        "band",
        "pages",
        "numbers",
        "key",
        "rtfd",
        "xcodeproj",
        "xcworkspace",
        "xcarchive",
        "sparsebundle",
        "backupbundle",
    ];
    (dir.parent().is_none() && any(&top, name))
        || (dir.parent() == Some(Path::new("/Users")) && any(&["Library", "Applications"], name))
        || Path::new(name)
            .extension()
            .is_some_and(|e| any(&bundle, &e.to_string_lossy()))
}

/// 고른 폴더 자신이 시스템·프로그램 폴더이거나 그 안에 있는가
pub fn in_system(p: &Path) -> bool {
    p.ancestors().any(|a| match (a.parent(), a.file_name()) {
        (Some(d), Some(n)) => system_dir(d, &n.to_string_lossy()),
        _ => false,
    })
}

/// 같은 파일을 가리키는 이름(하드 링크)을 알아보기 위한 번호. 알 수 없으면 None
#[cfg(unix)]
pub fn file_id(p: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino()))
}
#[cfg(windows)]
pub fn file_id(p: &Path) -> Option<(u64, u64)> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES, GetFileInformationByHandle,
    };
    // 폴더도 열 수 있게 하고, 내용은 읽지 않는다
    let f = std::fs::OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(p)
        .ok()?;
    unsafe {
        let mut i: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        (GetFileInformationByHandle(f.as_raw_handle() as _, &mut i) != 0).then(|| {
            (
                i.dwVolumeSerialNumber as u64,
                ((i.nFileIndexHigh as u64) << 32) | i.nFileIndexLow as u64,
            )
        })
    }
}

/// 버퍼가 차거나 파일이 끝날 때까지 읽음
fn fill(f: &mut std::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}
fn stopped() -> std::io::Error {
    std::io::Error::other("중지함")
}
/// 앞부분(head) 또는 전체의 해시
fn hash(p: &Path, size: u64, head: bool, cancel: &AtomicBool, prog: &Prog) -> std::io::Result<[u8; 32]> {
    use sha2::Digest;
    let mut f = std::fs::File::open(p)?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; if head { HEAD } else { 1024 * 1024 }];
    let mut all = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let n = fill(&mut f, &mut buf)?;
        h.update(&buf[..n]);
        all += n as u64;
        if !head {
            prog.done.fetch_add(n as u64, Ordering::Relaxed);
        }
        if n < buf.len() || head {
            break;
        }
    }
    if !head && all != size {
        return Err(std::io::Error::other("읽는 동안 파일이 바뀜"));
    }
    Ok(h.finalize().into())
}
/// 두 파일의 내용이 한 바이트도 다르지 않은가
pub fn same_bytes(a: &Path, b: &Path, cancel: &AtomicBool, prog: &Prog) -> std::io::Result<bool> {
    let (mut fa, mut fb) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut ba, mut bb) = (vec![0u8; 1024 * 1024], vec![0u8; 1024 * 1024]);
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let (n, m) = (fill(&mut fa, &mut ba)?, fill(&mut fb, &mut bb)?);
        if n != m || ba[..n] != bb[..m] {
            return Ok(false);
        }
        prog.done.fetch_add(n as u64, Ordering::Relaxed);
        if n < ba.len() {
            return Ok(true);
        }
    }
}

/// 여러 파일의 해시를 몇 스레드로 나눠 구함
fn hash_all(
    v: &[(PathBuf, u64)],
    head: bool,
    cancel: &AtomicBool,
    prog: &Prog,
    bad: &Mutex<Vec<PathBuf>>,
) -> Vec<Option<[u8; 32]>> {
    let out = Mutex::new(vec![None; v.len()]);
    let next = AtomicUsize::new(0);
    let n = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= v.len() || cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    match hash(&v[i].0, v[i].1, head, cancel, prog) {
                        Ok(h) => out.lock().unwrap()[i] = Some(h),
                        Err(_) if cancel.load(Ordering::Relaxed) => return,
                        Err(_) => bad.lock().unwrap().push(v[i].0.clone()),
                    }
                }
            });
        }
    });
    out.into_inner().unwrap()
}

type Key = (u64, String);
struct Cand {
    path: PathBuf,
    mtime: i64,
    cloud: bool,
}

pub fn find(root: &Path, opt: &Opt, cancel: &AtomicBool, prog: &Prog) -> Found {
    struct Acc {
        by: HashMap<Key, Vec<Cand>>,
        unread: Vec<PathBuf>,
        missed: usize,
    }
    let acc = Mutex::new(Acc {
        by: HashMap::new(),
        unread: vec![],
        missed: 0,
    });
    walk::walk(
        root,
        cancel,
        |dir, name, hidden| hidden || system_dir(dir, name),
        |f| {
            let mut a = acc.lock().unwrap();
            a.missed += f.missed;
            if f.unread {
                a.unread.push(f.dir.to_path_buf());
            }
            prog.files.fetch_add(f.files.len(), Ordering::Relaxed);
            for x in f.files {
                let name = x.name.to_string_lossy();
                if x.hidden || x.size == 0 || x.size < opt.min || crate::fsx::is_temp(&name) {
                    continue;
                }
                let key = (x.size, if opt.same_name { name.to_lowercase() } else { String::new() });
                a.by.entry(key).or_default().push(Cand {
                    path: f.dir.join(&x.name),
                    mtime: x.mtime,
                    cloud: x.cloud || opt.all_cloud,
                });
            }
        },
    );
    let a = acc.into_inner().unwrap();
    let mut out = Found {
        files: prog.files.load(Ordering::Relaxed),
        unread: a.unread,
        missed: a.missed,
        ..Default::default()
    };
    // 크기(와 이름)가 같은 것이 둘 이상인 것만 남긴다
    let mut same: Vec<(Key, Vec<Cand>)> = a.by.into_iter().filter(|x| x.1.len() > 1).collect();
    same.sort_by(|a, b| a.0.cmp(&b.0));
    let to_item = |c: &Cand| Item {
        path: c.path.clone(),
        mtime: c.mtime,
        pick: false,
    };
    let mut todo: Vec<(usize, i64)> = vec![]; // (묶음, 수정 시각)
    let mut paths: Vec<(PathBuf, u64)> = vec![];
    for (gi, (key, v)) in same.iter().enumerate() {
        // 온라인 전용 파일이 섞인 묶음: 크기만 같다고 따로 보여 준다
        let n = v.iter().filter(|c| c.cloud).count();
        if n > 0 {
            out.cloud += n;
            out.groups.push(Group {
                size: key.0,
                items: v.iter().map(to_item).collect(),
                sure: false,
            });
        }
        if v.len() - n > 1 {
            for c in v.iter().filter(|c| !c.cloud) {
                todo.push((gi, c.mtime));
                paths.push((c.path.clone(), key.0));
            }
        }
    }
    let bad = Mutex::new(vec![]);
    // 앞부분이 다르면 내용도 다르다 → 전체를 읽지 않아도 된다
    prog.reading.store(true, Ordering::Relaxed);
    let heads = hash_all(&paths, true, cancel, prog, &bad);
    let mut by: HashMap<(usize, [u8; 32]), Vec<usize>> = HashMap::new();
    for (i, h) in heads.iter().enumerate() {
        if let Some(h) = h {
            by.entry((todo[i].0, *h)).or_default().push(i);
        }
    }
    let mut sure: Vec<Vec<usize>> = vec![];
    let mut full: Vec<usize> = vec![];
    for v in by.into_values().filter(|v| v.len() > 1) {
        if paths[v[0]].1 <= HEAD as u64 {
            sure.push(v); // 앞부분이 곧 전체
        } else {
            full.extend(v);
        }
    }
    full.sort();
    let list: Vec<(PathBuf, u64)> = full.iter().map(|&i| paths[i].clone()).collect();
    prog.total.store(list.iter().map(|x| x.1).sum(), Ordering::Relaxed);
    let hs = hash_all(&list, false, cancel, prog, &bad);
    let mut by: HashMap<(usize, [u8; 32]), Vec<usize>> = HashMap::new();
    for (k, h) in hs.iter().enumerate() {
        if let Some(h) = h {
            by.entry((todo[full[k]].0, *h)).or_default().push(full[k]);
        }
    }
    sure.extend(by.into_values().filter(|v| v.len() > 1));
    for mut v in sure {
        // 하드 링크(이름만 다른 같은 파일)는 하나로 친다: 지워도 자리가 생기지 않는다
        let mut seen = HashSet::new();
        v.sort_by(|a, b| paths[*a].0.cmp(&paths[*b].0));
        v.retain(|&i| file_id(&paths[i].0).is_none_or(|id| seen.insert(id)));
        if v.len() > 1 {
            out.groups.push(Group {
                size: paths[v[0]].1,
                items: v
                    .iter()
                    .map(|&i| Item {
                        path: paths[i].0.clone(),
                        mtime: todo[i].1,
                        pick: false,
                    })
                    .collect(),
                sure: true,
            });
        }
    }
    out.groups.sort_by(|a, b| {
        (b.sure, b.waste(), b.size)
            .cmp(&(a.sure, a.waste(), a.size))
            .then_with(|| a.items[0].path.cmp(&b.items[0].path))
    });
    out.unread.extend(bad.into_inner().unwrap());
    out.unread.sort();
    out.stopped = cancel.load(Ordering::Relaxed);
    out
}

/// 지워도 되는 것과, 확인에 걸려 남겨 두는 것(이유)
#[derive(Default)]
pub struct Checked {
    pub ok: Vec<PathBuf>,
    pub no: Vec<(PathBuf, String)>,
}
/// 지우기 직전 확인. jobs = 묶음마다 (남길 파일들, 지울 파일들).
/// 남길 파일이 지금도 있고, 지울 파일과 내용이 한 바이트도 다르지 않을 때만 지우게 한다
pub fn verify(jobs: &[(Vec<PathBuf>, Vec<PathBuf>)], cancel: &AtomicBool, prog: &Prog) -> Checked {
    let mut c = Checked::default();
    let plain = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && !walk::is_cloud(&m));
    for (keep, del) in jobs {
        let left = keep.iter().find(|p| plain(p) && !del.contains(p));
        for d in del {
            let why = match left {
                _ if cancel.load(Ordering::Relaxed) => Some("중지함".to_string()),
                None => Some("남길 파일이 지금은 없음".to_string()),
                Some(_) if !plain(d) => Some("지금은 없거나 읽을 수 없음".to_string()),
                // 번호를 모르면 같은 파일인지 알 수 없으므로 지우지 않는다
                Some(k) => match (file_id(k), file_id(d)) {
                    (Some(a), Some(b)) if a != b => match same_bytes(k, d, cancel, prog) {
                        Ok(true) => None,
                        Ok(false) => Some("찾은 뒤에 내용이 바뀜".to_string()),
                        Err(e) => Some(e.to_string()),
                    },
                    (Some(_), Some(_)) => Some("남길 파일과 같은 파일".to_string()),
                    _ => Some("파일을 확인할 수 없음".to_string()),
                },
            };
            match why {
                None => c.ok.push(d.clone()),
                Some(w) => c.no.push((d.clone(), w)),
            }
        }
    }
    // 도중에 멈췄으면 이미 확인한 것도 지우지 않는다
    if cancel.load(Ordering::Relaxed) {
        c.no.extend(c.ok.drain(..).map(|p| (p, "중지함".to_string())));
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(d: &Path, opt: &Opt) -> Found {
        find(d, opt, &AtomicBool::new(false), &Prog::default())
    }
    #[test]
    fn finds_same_content_only() {
        let d = walk::temp("dups");
        std::fs::create_dir_all(d.join("x")).unwrap();
        let big = vec![7u8; 3 * 1024 * 1024 + 5];
        let mut tail = big.clone();
        *tail.last_mut().unwrap() = 8; // 크기와 앞부분은 같고 끝만 다름
        std::fs::write(d.join("1.bin"), &big).unwrap();
        std::fs::write(d.join("x/2.bin"), &big).unwrap();
        std::fs::write(d.join("x/3.bin"), &tail).unwrap();
        for (n, t) in [
            ("a.txt", "hello"),
            ("x/a.txt", "hello"),
            ("b.txt", "hello"),
            ("c.txt", "world"),
        ] {
            std::fs::write(d.join(n), t).unwrap();
        }
        std::fs::write(d.join("e1"), "").unwrap();
        std::fs::write(d.join("e2"), "").unwrap();
        #[cfg(unix)]
        std::fs::hard_link(d.join("c.txt"), d.join("c2.txt")).unwrap();
        let f = run(&d, &Opt::default());
        assert_eq!(f.groups.len(), 2, "빈 파일과 하드 링크는 중복이 아니다");
        assert_eq!(f.groups[0].items.len(), 2);
        assert_eq!(f.groups[0].waste(), big.len() as u64);
        assert_eq!(f.groups[1].items.len(), 3);
        let same = Opt {
            same_name: true,
            ..Default::default()
        };
        let g = run(&d, &same);
        assert_eq!((g.groups.len(), g.groups[0].items.len()), (1, 2));
        let min = Opt {
            min: 1024,
            ..Default::default()
        };
        assert_eq!(run(&d, &min).groups.len(), 1);
        let cloud = Opt {
            all_cloud: true,
            ..Default::default()
        };
        assert!(run(&d, &cloud).groups.iter().all(|g| !g.sure && g.waste() == 0));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn never_picks_a_whole_group() {
        let it = |n: &str, t| Item {
            path: n.into(),
            mtime: t,
            pick: false,
        };
        let mut g = Group {
            size: 1,
            items: vec![it("a", 1), it("b", 3), it("c", 2)],
            sure: true,
        };
        assert!(g.set(0, true) && g.set(1, true));
        assert!(!g.set(2, true) && !g.items[2].pick);
        g.keep_one(true);
        assert_eq!(g.items.iter().map(|x| x.pick).collect::<Vec<_>>(), [true, false, true]);
        g.keep_one(false);
        assert_eq!(g.items.iter().map(|x| x.pick).collect::<Vec<_>>(), [false, true, true]);
        g.sure = false;
        assert!(!g.set(0, true));
    }
    #[test]
    fn verify_before_delete() {
        let d = walk::temp("verify");
        for (n, t) in [("k", "same"), ("same", "same"), ("changed", "diff"), ("k2", "same")] {
            std::fs::write(d.join(n), t).unwrap();
        }
        let p = |n: &str| d.join(n);
        let v = |k: Vec<PathBuf>, x: Vec<PathBuf>| verify(&[(k, x)], &AtomicBool::new(false), &Prog::default());
        let c = v(vec![p("k")], vec![p("same"), p("changed"), p("gone")]);
        assert_eq!(c.ok, [p("same")]);
        assert_eq!(c.no.len(), 2);
        assert!(
            v(vec![p("없음")], vec![p("same")]).ok.is_empty(),
            "남길 파일이 없으면 지우지 않는다"
        );
        assert_eq!(
            v(vec![p("없음"), p("k2")], vec![p("same")]).ok.len(),
            1,
            "남은 다른 파일로 확인"
        );
        assert!(v(vec![], vec![p("same")]).ok.is_empty());
        let jobs = [(vec![p("k")], vec![p("same")])];
        let c = verify(&jobs, &AtomicBool::new(true), &Prog::default());
        assert!(c.ok.is_empty() && c.no.len() == 1, "중지하면 하나도 지우지 않는다");
        let top = Path::new(if cfg!(windows) { "C:\\" } else { "/" });
        assert!(in_system(&top.join("Program Files/App")) && in_system(&top.join("WINDOWS")));
        assert!(!in_system(&top.join("Users/Windows")) && !in_system(top));
        let mac = |p: &str| mac_system_dir(Path::new(p).parent().unwrap(), p.rsplit('/').next().unwrap());
        for p in [
            "/Applications",
            "/library",
            "/System",
            "/Volumes",
            "/Users/a/Library",
            "/Users/a/문서/A.app",
            "/Users/a/Pictures/사진 보관함.photoslibrary",
        ] {
            assert!(mac(p), "{p}");
        }
        for p in [
            "/Users",
            "/Users/a",
            "/Users/a/Documents",
            "/Users/a/Documents/Library",
            "/Users/a/v1.2",
        ] {
            assert!(!mac(p), "{p}");
        }
        #[cfg(target_os = "macos")]
        assert!(in_system(Path::new("/Applications/A.app/Contents")) && in_system(Path::new("/Users/a/Library/Mail")));
        #[cfg(unix)]
        {
            std::fs::hard_link(p("k"), p("hard")).unwrap();
            assert!(v(vec![p("k")], vec![p("hard")]).ok.is_empty());
        }
        let _ = std::fs::remove_dir_all(&d);
    }
    /// 온라인 전용 파일은 내용을 읽지 않고(내려받지 않고) 따로 보여 준다
    #[cfg(windows)]
    #[test]
    fn cloud_files_are_not_read() {
        use std::os::windows::ffi::OsStrExt;
        let d = walk::temp("cloud");
        for n in ["a", "b", "c"] {
            std::fs::write(d.join(n), "same").unwrap();
        }
        let w: Vec<u16> = d.join("c").as_os_str().encode_wide().chain(Some(0)).collect();
        assert!(unsafe { windows_sys::Win32::Storage::FileSystem::SetFileAttributesW(w.as_ptr(), 0x1000) } != 0);
        let f = run(&d, &Opt::default());
        assert_eq!(f.cloud, 1);
        let sure: Vec<_> = f.groups.iter().filter(|g| g.sure).collect();
        assert_eq!((sure.len(), sure[0].items.len()), (1, 2));
        let c = verify(
            &[(vec![d.join("a")], vec![d.join("c")])],
            &AtomicBool::new(false),
            &Prog::default(),
        );
        assert!(c.ok.is_empty());
        std::fs::hard_link(d.join("a"), d.join("h")).unwrap();
        assert_eq!(file_id(&d.join("a")), file_id(&d.join("h")));
        assert_ne!(file_id(&d.join("a")), file_id(&d.join("b")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
