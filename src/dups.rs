//! 중복 파일 찾기: 크기가 같은 파일끼리만 내용을 비교한다(해시). 지우기 직전에는 남길 파일과 한 바이트씩 다시 비교한다.
use crate::walk;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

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
    /// 아직 내용을 비교하지 않은 후보. 이때도 고를 수 없음
    pub guess: bool,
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
    /// 하나만 남기고 고름. newest 면 가장 최근 것을, 아니면 가장 오래된 것을 남긴다 (같으면 다운로드·임시 폴더가 아닌 것, 그다음 경로가 짧은 것)
    pub fn keep_one(&mut self, newest: bool) {
        if !self.sure {
            return;
        }
        let best = (0..self.items.len()).min_by_key(|&i| {
            let x = &self.items[i];
            (
                if newest { -x.mtime } else { x.mtime },
                passing(&x.path),
                x.path.as_os_str().len(),
                x.path.clone(),
            )
        });
        for (i, x) in self.items.iter_mut().enumerate() {
            x.pick = Some(i) != best;
        }
    }
}
/// 잠깐 거쳐 가는 폴더(다운로드, 임시 폴더) 안의 파일인가
fn passing(p: &Path) -> bool {
    p.parent().is_some_and(|d| {
        d.components().any(|c| {
            let s = c.as_os_str().to_string_lossy().to_lowercase();
            ["downloads", "다운로드", "temp", "tmp", "임시"].contains(&s.as_str())
        })
    })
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
    /// 찾지 않고 지나친 개발 폴더
    pub dev: Vec<PathBuf>,
    /// 개발 폴더까지 찾은 결과인가
    pub with_dev: bool,
    /// 확인이 끝나기 전에 먼저 보여 주는 후보 목록
    pub guess: bool,
}
#[derive(Clone, Default)]
pub struct Opt {
    pub min: u64,
    pub same_name: bool,
    /// Google Drive 처럼 파일이 PC에 있는지 알 수 없는 드라이브: 내용을 읽지 않는다
    pub all_cloud: bool,
    /// 프로그램을 개발하는 폴더도 찾는다
    pub dev: bool,
}
#[derive(Default)]
pub struct Prog {
    pub files: AtomicUsize,
    /// 앞부분을 비교할 파일의 수와 그중 비교한 수
    pub heads: AtomicUsize,
    pub headed: AtomicUsize,
    /// 내용을 읽는 단계인가
    pub reading: AtomicBool,
    pub done: AtomicU64,
    pub total: AtomicU64,
    /// 색인에 있는 파일 수 (목록을 읽는 데 얼마나 걸릴지 어림하려고. 0 = 모름)
    pub expect: AtomicUsize,
    /// 지금 단계를 시작한 때
    since: Mutex<Option<Instant>>,
    /// 화면이 가져가 먼저 보여 줄 후보
    early: Mutex<Option<Vec<Group>>>,
}
impl Prog {
    fn begin(&self) {
        *self.since.lock().unwrap() = Some(Instant::now());
    }
    fn show(&self, mut v: Vec<Group>) {
        v.sort_by_key(|g| std::cmp::Reverse(g.size * (g.items.len() as u64 - 1)));
        // 보여 주기만 하는 것이라 큰 것부터 화면에 볼 만큼만
        let mut n = 0;
        v.retain(|g| {
            n += g.items.len();
            n <= 20_000
        });
        *self.early.lock().unwrap() = Some(v);
    }
    pub fn take_early(&self) -> Option<Vec<Group>> {
        self.early.lock().ok()?.take()
    }
    /// ", 약 20초 남음". 이 단계에서 지금까지 걸린 시간으로 어림한다. 아직 어림할 수 없으면 빈 글자
    pub fn left(&self, done: u64, all: u64) -> String {
        let since = self.since.lock().ok().and_then(|s| *s);
        left_text(since.map_or(0.0, |t| t.elapsed().as_secs_f64()), done, all)
    }
}
pub fn left_text(took: f64, done: u64, all: u64) -> String {
    if took < 1.0 || done == 0 || done >= all || done * 100 < all {
        return String::new();
    }
    let s = took * (all - done) as f64 / done as f64;
    if s < 60.0 {
        format!(", 약 {}초 남음", ((s / 5.0).ceil() * 5.0).max(5.0))
    } else if s < 3600.0 {
        format!(", 약 {}분 남음", (s / 60.0).ceil())
    } else {
        format!(", 약 {}시간 {}분 남음", (s / 3600.0).floor(), (s % 3600.0 / 60.0).floor())
    }
}

const HEAD: usize = 16 * 1024;
const BLOCK: usize = 1024 * 1024;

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

/// 개발 도구가 부품을 내려받거나 기록을 두는 폴더. 같은 파일이 수만 개씩 있는데, 자리마다 있어야 해서 지우면 프로그램이 깨진다
pub fn dev_parts(name: &str) -> bool {
    name.starts_with('.')
        || ["node_modules", "bower_components", "site-packages", "__pycache__", "venv"]
            .iter()
            .any(|s| name.eq_ignore_ascii_case(s))
}
/// 프로그램을 개발하는 폴더에 있는 파일인가
pub fn dev_file(name: &str) -> bool {
    [
        "package.json",
        "Cargo.toml",
        "go.mod",
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "pyproject.toml",
        "setup.py",
        "composer.json",
        "Gemfile",
        "pubspec.yaml",
        "CMakeLists.txt",
    ]
    .iter()
    .any(|m| name.eq_ignore_ascii_case(m))
        || Path::new(name)
            .extension()
            .is_some_and(|e| ["sln", "csproj", "vcxproj"].iter().any(|m| e.eq_ignore_ascii_case(m)))
}
/// 사용자 폴더 바로 아래에 있는 폴더인가 (문서, 바탕 화면, 다운로드)
pub fn home_sub(name: &str) -> bool {
    ["Documents", "Desktop", "Downloads", "문서", "바탕 화면", "다운로드"]
        .iter()
        .any(|s| name.eq_ignore_ascii_case(s))
}
/// 안에 든 이름을 보고 프로그램을 개발하는 폴더인지 가린다.
/// 드라이브 맨 위나 사용자 폴더, 다운로드 폴더 등에 이런 파일이 어쩌다 하나 있다고 그 아래를 모두 빼지는 않는다
pub fn dev_dir<S: AsRef<str>>(dir: &Path, files: &[S], subs: &[S]) -> bool {
    let own = dir.file_name().is_some_and(|n| home_sub(&n.to_string_lossy()));
    dir.parent().is_some()
        && !own
        && !subs.iter().any(|s| home_sub(s.as_ref()))
        && (subs.iter().any(|s| s.as_ref() == ".git") || files.iter().any(|f| dev_file(f.as_ref())))
}
/// 이 폴더가 개발 폴더이거나 그 안에 있으면 그 개발 폴더
pub fn in_dev(p: &Path) -> Option<PathBuf> {
    p.ancestors()
        .find(|a| {
            if a.file_name().is_some_and(|n| dev_parts(&n.to_string_lossy())) {
                return true;
            }
            let (mut files, mut subs): (Vec<String>, Vec<String>) = (vec![], vec![]);
            for e in std::fs::read_dir(a).into_iter().flatten().flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                match e.file_type() {
                    Ok(t) if t.is_dir() => subs.push(n),
                    _ => files.push(n),
                }
            }
            let (f, s): (Vec<&str>, Vec<&str>) = (
                files.iter().map(String::as_str).collect(),
                subs.iter().map(String::as_str).collect(),
            );
            dev_dir(a, &f, &s)
        })
        .map(Path::to_path_buf)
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
    let mut buf = vec![0u8; if head { HEAD } else { BLOCK }];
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
    // 작은 파일이 수만 개일 때 파일마다 큰 칸을 비우느라 느려지지 않게 (끝을 알아보려고 한 칸 더)
    let n = fa
        .metadata()
        .map_or(BLOCK, |m| (m.len() as usize).saturating_add(1).min(BLOCK));
    let (mut ba, mut bb) = (vec![0u8; n], vec![0u8; n]);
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
    // 앞부분은 조금씩 읽어 파일을 여는 시간이 대부분이므로 더 여럿이 나눠 한다
    let n = std::thread::available_parallelism().map_or(2, |n| n.get());
    let n = n.clamp(1, if head { 8 } else { 4 });
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= v.len() || cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    if head {
                        prog.headed.fetch_add(1, Ordering::Relaxed);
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

/// 색인에서 이름과 날짜가 같은 파일을 찾아, 지금도 있고 크기까지 같은 것을 후보로 먼저 보여 준다
fn guess(root: &Path, opt: &Opt, ix: &crate::index::Index, stop: &AtomicBool, prog: &Prog) {
    let Some((n, v)) = ix.twins(root, opt.dev, stop) else { return };
    prog.expect.store(n, Ordering::Relaxed);
    let mut out = vec![];
    for g in v {
        if stop.load(Ordering::Relaxed) {
            return; // 목록을 다 읽었으면 그것으로 보여 준다
        }
        let mut by: HashMap<u64, Vec<Item>> = HashMap::new();
        for (path, mtime) in g {
            if let Some(m) = std::fs::symlink_metadata(&path)
                .ok()
                .filter(|m| m.is_file() && m.len() >= opt.min.max(1))
            {
                by.entry(m.len()).or_default().push(Item {
                    path,
                    mtime,
                    pick: false,
                });
            }
        }
        out.extend(by.into_iter().filter(|x| x.1.len() > 1).map(|(size, items)| Group {
            size,
            items,
            sure: false,
            guess: true,
        }));
    }
    if !out.is_empty() && !stop.load(Ordering::Relaxed) {
        prog.show(out);
    }
}

/// ix = 파일 색인. 있으면 확인하는 동안 볼 후보와 걸릴 시간을 어림하는 데만 쓰고, 결과는 언제나 디스크를 읽어 낸다
pub fn find(root: &Path, opt: &Opt, ix: Option<&crate::index::Index>, cancel: &AtomicBool, prog: &Prog) -> Found {
    struct Acc {
        by: HashMap<Key, Vec<Cand>>,
        unread: Vec<PathBuf>,
        missed: usize,
        dev: Vec<PathBuf>,
    }
    let acc = Mutex::new(Acc {
        by: HashMap::new(),
        unread: vec![],
        missed: 0,
        dev: vec![],
    });
    if let Some(d) = (!opt.dev).then(|| in_dev(root)).flatten() {
        return Found {
            dev: vec![d],
            ..Default::default()
        };
    }
    prog.begin();
    let walked = AtomicBool::new(false);
    let walk = || {
        walk::walk_if(
            root,
            cancel,
            |dir, name, hidden| hidden || system_dir(dir, name) || (!opt.dev && dev_parts(name)),
            |f| {
                if !opt.dev {
                    let names: Vec<_> = f.files.iter().map(|x| x.name.to_string_lossy()).collect();
                    let subs: Vec<_> = f.subs.iter().map(|x| x.to_string_lossy()).collect();
                    let (names, subs): (Vec<&str>, Vec<&str>) = (
                        names.iter().map(|s| s.as_ref()).collect(),
                        subs.iter().map(|s| s.as_ref()).collect(),
                    );
                    if dev_dir(f.dir, &names, &subs) {
                        acc.lock().unwrap().dev.push(f.dir.to_path_buf());
                        return false;
                    }
                }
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
                true
            },
        )
    };
    std::thread::scope(|s| {
        if let Some(ix) = ix {
            s.spawn(|| guess(root, opt, ix, &walked, prog));
        }
        walk();
        walked.store(true, Ordering::Relaxed);
    });
    let a = acc.into_inner().unwrap();
    let mut out = Found {
        files: prog.files.load(Ordering::Relaxed),
        unread: a.unread,
        missed: a.missed,
        dev: a.dev,
        with_dev: opt.dev,
        ..Default::default()
    };
    out.dev.sort();
    // 크기(와 이름)가 같은 것이 둘 이상인 것만 남긴다
    let mut same: Vec<(Key, Vec<Cand>)> = a.by.into_iter().filter(|x| x.1.len() > 1).collect();
    same.sort_by(|a, b| a.0.cmp(&b.0));
    let to_item = |c: &Cand| Item {
        path: c.path.clone(),
        mtime: c.mtime,
        pick: false,
    };
    prog.show(
        same.iter()
            .map(|(k, v)| Group {
                size: k.0,
                items: v.iter().map(to_item).collect(),
                sure: false,
                guess: true,
            })
            .collect(),
    );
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
                guess: false,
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
    prog.heads.store(paths.len(), Ordering::Relaxed);
    prog.begin();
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
    prog.begin();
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
                guess: false,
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

/// 지우기로 한 파일과 그때의 크기·수정 시각
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub path: PathBuf,
    pub size: u64,
    pub mtime: i64,
}
impl Stamp {
    pub fn of(p: &Path) -> Option<Self> {
        let m = std::fs::symlink_metadata(p).ok()?;
        (m.is_file() && !walk::is_cloud(&m)).then(|| Stamp {
            path: p.to_path_buf(),
            size: m.len(),
            mtime: walk::secs(m.modified()),
        })
    }
    /// 지금도 그대로인가
    pub fn same(&self) -> bool {
        Stamp::of(&self.path).is_some_and(|s| s == *self)
    }
}
/// 지워도 되는 것과, 확인에 걸려 남겨 두는 것(이유)
#[derive(Default)]
pub struct Checked {
    pub ok: Vec<Stamp>,
    pub no: Vec<(PathBuf, String)>,
}
/// 지우기 직전 확인. jobs = 묶음마다 (남길 파일들, 지울 파일들).
/// 남길 파일이 지금도 있고, 지울 파일과 내용이 한 바이트도 다르지 않을 때만 지우게 한다
pub fn verify(jobs: &[(Vec<PathBuf>, Vec<PathBuf>)], cancel: &AtomicBool, prog: &Prog) -> Checked {
    prog.begin();
    // 묶음을 몇 스레드로 나눠 확인하고, 처음 차례대로 다시 모은다
    let out = Mutex::new(vec![]);
    let next = AtomicUsize::new(0);
    let n = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4);
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(j) = jobs.get(i) else { return };
                    let c = verify_some(std::slice::from_ref(j), cancel, prog);
                    out.lock().unwrap().push((i, c));
                }
            });
        }
    });
    let mut v = out.into_inner().unwrap();
    v.sort_by_key(|x| x.0);
    let mut c = Checked::default();
    for (_, x) in v {
        c.ok.extend(x.ok);
        c.no.extend(x.no);
    }
    // 도중에 멈췄으면 이미 확인한 것도 지우지 않는다
    if cancel.load(Ordering::Relaxed) {
        c.no.extend(c.ok.drain(..).map(|p| (p.path, "중지함".to_string())));
    }
    c
}
fn verify_some(jobs: &[(Vec<PathBuf>, Vec<PathBuf>)], cancel: &AtomicBool, prog: &Prog) -> Checked {
    let mut c = Checked::default();
    let plain = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file() && !walk::is_cloud(&m));
    for (keep, del) in jobs {
        let left = keep.iter().find(|p| plain(p) && !del.contains(p));
        for d in del {
            let stamp = Stamp::of(d); // 비교하기 전의 모습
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
            match (why, stamp) {
                (None, Some(s)) => c.ok.push(s),
                (w, _) => c.no.push((d.clone(), w.unwrap_or("파일을 확인할 수 없음".to_string()))),
            }
        }
    }
    c
}
/// 휴지통 한도를 넘기면 그 파일이나 먼저 버린 파일이 Windows 의 물음 없이 완전히 지워진다(실제로 시험함). 남은 자리에 드는 것만 남긴다.
/// limit(휴지통에 남은 자리)는 드라이브마다 한 번 묻는다 → (보낼 파일, 자리가 모자라서 뺀 수)
pub fn within(v: Vec<Stamp>, limit: impl Fn(&Path) -> u64) -> (Vec<Stamp>, usize) {
    let mut room = std::collections::HashMap::new();
    let all = v.len();
    let ok: Vec<Stamp> = v
        .into_iter()
        .filter(|s| {
            let top = match s.path.components().next() {
                Some(std::path::Component::Prefix(d)) => Some(d.as_os_str().to_owned()),
                _ => None,
            };
            let left = room.entry(top).or_insert_with(|| limit(&s.path));
            let fits = s.size <= *left;
            if fits {
                *left -= s.size;
            }
            fits
        })
        .collect();
    let over = all - ok.len();
    (ok, over)
}
/// 확인이 끝난 파일을 조금씩 나눠 휴지통으로 보낸다. 한꺼번에 넘기면 수만 개일 때 Windows 가 준비만 하다 멈춘 듯이 보인다.
/// 묶음을 보내기 직전에 그사이 바뀐 파일은 뺀다. send 는 한 묶음을 보낸다. → 실제로 없어진 파일
pub fn trash(v: &[Stamp], cancel: &AtomicBool, prog: &Prog, send: impl Fn(&[PathBuf])) -> HashSet<PathBuf> {
    prog.begin();
    let mut gone = HashSet::new();
    for all in v.chunks(100) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let part: Vec<PathBuf> = all.iter().filter(|s| s.same()).map(|s| s.path.clone()).collect();
        if !part.is_empty() {
            send(&part);
        }
        gone.extend(part.into_iter().filter(|p| std::fs::symlink_metadata(p).is_err()));
        prog.files.fetch_add(all.len(), Ordering::Relaxed);
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(d: &Path, opt: &Opt) -> Found {
        find(d, opt, None, &AtomicBool::new(false), &Prog::default())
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
    fn skips_dev_folders() {
        let d = walk::temp("dupsdev");
        let put = |p: &str| {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "same").unwrap();
        };
        for p in [
            "문서/a.txt",
            "사진/a.txt",
            "앱/src/a.txt",
            "부품/node_modules/x/LICENSE",
            "부품/node_modules/y/LICENSE",
            "저장소/a.txt",
        ] {
            put(p);
        }
        std::fs::write(d.join("앱/package.json"), "{}").unwrap();
        std::fs::create_dir_all(d.join("저장소/.git")).unwrap();
        let f = run(&d, &Opt::default());
        assert_eq!((f.groups.len(), f.groups[0].items.len()), (1, 2), "문서와 사진만");
        assert_eq!(f.dev, [d.join("앱"), d.join("저장소")]);
        let all = Opt {
            dev: true,
            ..Default::default()
        };
        assert_eq!(run(&d, &all).groups[0].items.len(), 6);
        // 개발 폴더의 안쪽을 골라도 알아본다
        let g = run(&d.join("앱/src"), &Opt::default());
        assert!(g.groups.is_empty() && g.dev == [d.join("앱")]);
        // 사용자 폴더에 package.json 이 있다고 문서까지 빼지는 않는다
        assert!(!dev_dir(&d, &["package.json"], &["Documents"]));
        assert!(dev_dir(&d, &["앱.SLN"], &[]));
        let _ = std::fs::remove_dir_all(&d);
    }
    /// 색인으로 먼저 보여 주는 후보: 고를 수 없고, 결과는 색인이 아니라 디스크에서 나온다
    #[test]
    fn index_gives_an_early_list() {
        let d = walk::temp("dupsearly");
        for p in ["a", "b", "앱/node_modules"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let put = |p: &str, s: &str| {
            std::fs::write(d.join(p), s).unwrap();
            std::fs::File::options()
                .write(true)
                .open(d.join(p))
                .unwrap()
                .set_modified(t)
                .unwrap();
        };
        for (p, s) in [
            ("a/보고서.txt", "same"),
            ("b/보고서.txt", "same"),
            ("a/다름.txt", "1234"),
            ("b/다름.txt", "5678"),
            ("앱/node_modules/보고서.txt", "same"),
            ("a/지울것.txt", "x"),
            ("b/지울것.txt", "x"),
        ] {
            put(p, s);
        }
        let no = AtomicBool::new(false);
        let ix = crate::index::Index::build(vec![d.clone()], &no, &AtomicUsize::new(0)).unwrap();
        std::fs::remove_file(d.join("b/지울것.txt")).unwrap();
        let (n, v) = ix.twins(&d, false, &no).unwrap();
        assert_eq!((n, v.len()), (6, 3), "개발 폴더는 빼고 센다");
        assert_eq!(ix.twins(&d, true, &no).unwrap().0, 7);
        assert!(ix.twins(Path::new("/없는/곳"), false, &no).is_none());
        let prog = Prog::default();
        guess(&d, &Opt::default(), &ix, &no, &prog);
        let mut e = prog.take_early().unwrap();
        assert_eq!(e.len(), 2, "지금은 없는 파일은 후보에서 뺀다");
        assert!(e.iter().all(|g| g.guess && g.waste() == 0) && !e[0].set(0, true));
        assert!(prog.take_early().is_none());
        // 확인을 마친 결과
        let f = find(&d, &Opt::default(), Some(&ix), &no, &prog);
        assert_eq!((f.groups.len(), f.groups[0].sure, f.groups[0].guess), (1, true, false));
        assert!(!f.guess);
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn time_left() {
        assert_eq!(left_text(0.5, 50, 100), "", "막 시작했으면 말하지 않는다");
        assert_eq!(left_text(10.0, 0, 100), "");
        assert_eq!(left_text(10.0, 100, 100), "");
        assert_eq!(left_text(10.0, 50, 100), ", 약 10초 남음");
        assert_eq!(left_text(10.0, 10, 100), ", 약 2분 남음");
        assert_eq!(left_text(100.0, 1, 61), ", 약 1시간 40분 남음");
    }
    #[test]
    fn stays_within_bin() {
        let f = |p: &str, size| Stamp {
            path: p.into(),
            size,
            mtime: 1,
        };
        let (ok, over) = within(vec![f("a", 20), f("b", 3), f("c", 2), f("d", 1)], |_| 5);
        let names: Vec<_> = ok.iter().map(|s| s.path.to_string_lossy()).collect();
        assert_eq!((names.join(""), over), ("bc".to_string(), 2), "{names:?}");
    }
    #[test]
    fn trash_goes_in_small_parts() {
        let d = walk::temp("dupstrash");
        let v: Vec<PathBuf> = (0..250).map(|i| d.join(i.to_string())).collect();
        let fresh = || -> Vec<Stamp> {
            v.iter().for_each(|p| std::fs::write(p, "x").unwrap());
            v.iter().map(|p| Stamp::of(p).unwrap()).collect()
        };
        let del = |v: &[PathBuf]| {
            assert!(v.len() <= 100);
            v.iter().for_each(|p| std::fs::remove_file(p).unwrap());
        };
        let (no, prog) = (AtomicBool::new(false), Prog::default());
        let all = trash(&fresh(), &no, &prog, |x| {
            del(x);
        });
        assert_eq!((all.len(), prog.files.load(Ordering::Relaxed)), (250, 250));
        let stop = trash(&fresh(), &no, &prog, |x| {
            del(x);
            no.store(true, Ordering::Relaxed);
        });
        assert_eq!(stop.len(), 100);
        no.store(false, Ordering::Relaxed);
        let old = fresh();
        std::fs::write(&v[7], "바뀜").unwrap();
        let some = trash(&old, &no, &prog, |x| {
            del(x);
        });
        assert!(some.len() == 249 && v[7].exists(), "그사이 바뀐 파일은 보내지 않는다");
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
            guess: false,
        };
        assert!(g.set(0, true) && g.set(1, true));
        assert!(!g.set(2, true) && !g.items[2].pick);
        g.keep_one(true);
        assert_eq!(g.items.iter().map(|x| x.pick).collect::<Vec<_>>(), [true, false, true]);
        g.keep_one(false);
        assert_eq!(g.items.iter().map(|x| x.pick).collect::<Vec<_>>(), [false, true, true]);
        g.items = vec![it("Downloads/사진.jpg", 5), it("일/프로젝트 A/자료/사진.jpg", 5)];
        g.keep_one(true);
        assert!(
            g.items[0].pick && !g.items[1].pick,
            "날짜가 같으면 다운로드 폴더 것을 남기지 않는다"
        );
        g.items[0].mtime = 6;
        g.keep_one(true);
        assert!(!g.items[0].pick, "날짜가 다르면 날짜대로");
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
        assert_eq!(c.ok.iter().map(|s| s.path.clone()).collect::<Vec<_>>(), [p("same")]);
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
