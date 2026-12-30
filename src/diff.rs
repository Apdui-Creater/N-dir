//! 폴더 비교: 두 폴더를 크기와 수정한 날짜로 견준다. 한쪽에만 있는 파일을 다른 쪽으로 복사할 수 있고, 덮어쓰거나 지우지는 않는다.
use crate::{ops, walk};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Left,
    Right,
    Differ,
    Unknown,
    Same,
}
pub const KINDS: [Kind; 5] = [Kind::Left, Kind::Right, Kind::Differ, Kind::Unknown, Kind::Same];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Info {
    pub size: u64,
    pub mtime: i64,
}
pub struct Row {
    pub kind: Kind,
    /// 비교한 폴더 아래의 경로
    pub rel: PathBuf,
    pub left: Option<Info>,
    pub right: Option<Info>,
    /// 한쪽에만 있는 빈 폴더
    pub dir: bool,
    /// 확인하지 못한 까닭
    pub why: &'static str,
    /// 복사할 것으로 골랐는가
    pub on: bool,
}
#[derive(Default)]
pub struct Diff {
    pub rows: Vec<Row>,
    /// 비교에서 뺀 임시 파일(~$…, .tmp, Thumbs.db, desktop.ini)의 수
    pub temps: usize,
    pub stopped: bool,
    pub error: Option<String>,
}

/// 양쪽에서 같은 자리의 파일을 찾을 때 쓰는 이름. fold 면 대소문자를 가리지 않는다
fn key(rel: &Path, fold: bool) -> PathBuf {
    key_as(rel, fold, cfg!(target_os = "macos"))
}
/// join: 자모가 나뉜 한글 이름을 모은 이름과 같게 본다. Mac 은 어느 꼴로 적어도 같은 파일로 연다
pub fn key_as(rel: &Path, fold: bool, join: bool) -> PathBuf {
    if join {
        let s = rel.to_string_lossy();
        let s = crate::index::nfc_hangul(&s);
        PathBuf::from(if fold { s.to_lowercase() } else { s.into_owned() })
    } else if fold {
        PathBuf::from(rel.to_string_lossy().to_lowercase())
    } else {
        rel.to_path_buf()
    }
}
/// 이 폴더가 대소문자만 다른 이름을 서로 다른 파일로 보는가. 운영체제가 아니라 폴더에 물어본다
/// (대소문자 구분 APFS, 대소문자를 구분하게 해 둔 Windows 폴더). 알 수 없으면 아니라고 본다
#[cfg(windows)]
pub fn case_sensitive(p: &Path) -> bool {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem as fs;
    let Ok(f) = std::fs::OpenOptions::new()
        .access_mode(fs::FILE_READ_ATTRIBUTES)
        .custom_flags(fs::FILE_FLAG_BACKUP_SEMANTICS)
        .open(p)
    else {
        return false;
    };
    let mut i = fs::FILE_CASE_SENSITIVE_INFO { Flags: 0 };
    let ok = unsafe {
        fs::GetFileInformationByHandleEx(
            f.as_raw_handle() as _,
            fs::FileCaseSensitiveInfo,
            &mut i as *mut _ as *mut _,
            std::mem::size_of_val(&i) as u32,
        )
    };
    ok != 0 && i.Flags & 1 != 0
}
#[cfg(target_os = "macos")]
pub fn case_sensitive(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(p.as_os_str().as_bytes())
        .is_ok_and(|c| unsafe { libc::pathconf(c.as_ptr(), libc::_PC_CASE_SENSITIVE) } == 1)
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn case_sensitive(_p: &Path) -> bool {
    true
}

#[derive(Default)]
struct Side {
    // 셋 다 key() → 원래 경로 → 정보. 대소문자만 다른 이름이 함께 있으면 한 key 에 여럿이 들어간다
    files: BTreeMap<PathBuf, BTreeMap<PathBuf, Info>>,
    /// 폴더가 비어 있는가
    dirs: BTreeMap<PathBuf, BTreeMap<PathBuf, bool>>,
    /// 읽지 못했거나 따라가지 않은 까닭. 이 아래는 무엇이 있는지 모른다
    unknown: BTreeMap<PathBuf, BTreeMap<PathBuf, &'static str>>,
    temps: usize,
}
fn read(root: &Path, deep: bool, fold: bool, cancel: &AtomicBool, count: &AtomicUsize) -> Side {
    let side = Mutex::new(Side::default());
    let key = |rel: &Path| key(rel, fold);
    walk::walk(
        root,
        cancel,
        |_, _, _| !deep,
        |f| {
            let rel = f.dir.strip_prefix(root).unwrap_or(f.dir).to_path_buf();
            count.fetch_add(f.files.len(), Ordering::Relaxed);
            let mut s = side.lock().unwrap();
            if f.unread || f.missed > 0 {
                let why = if f.unread {
                    "폴더를 읽을 수 없음"
                } else {
                    "폴더 안에 읽지 못한 항목이 있음"
                };
                s.unknown.entry(key(&rel)).or_default().insert(rel.clone(), why);
            }
            let empty = f.files.is_empty() && f.subs.is_empty() && f.links.is_empty() && !f.unread && f.missed == 0;
            s.dirs.entry(key(&rel)).or_default().insert(rel.clone(), empty);
            // 안에 들어가지 않더라도 그 이름의 폴더가 있다는 것은 적어 둔다
            for d in f.subs {
                let r = rel.join(d);
                s.dirs.entry(key(&r)).or_default().insert(r, false);
            }
            for l in f.links {
                let r = rel.join(l);
                s.unknown
                    .entry(key(&r))
                    .or_default()
                    .insert(r, "연결 폴더·연결 파일이라 안을 비교하지 않음");
            }
            for x in f.files {
                if crate::fsx::is_temp(&x.name.to_string_lossy()) {
                    s.temps += 1;
                    continue;
                }
                let r = rel.join(&x.name);
                let i = Info {
                    size: x.size,
                    mtime: x.mtime,
                };
                s.files.entry(key(&r)).or_default().insert(r, i);
            }
        },
    );
    side.into_inner().unwrap()
}

/// 두 폴더를 견줄 수 없는 까닭 (견줄 수 있으면 None)
pub fn cannot(a: &Path, b: &Path) -> Option<String> {
    for p in [a, b] {
        if !p.is_dir() {
            return Some(format!("폴더를 열 수 없습니다: {}", p.display()));
        }
    }
    let (a, b) = (
        std::fs::canonicalize(a).unwrap_or(a.to_path_buf()),
        std::fs::canonicalize(b).unwrap_or(b.to_path_buf()),
    );
    // 대소문자만 다른 경로는 정말 같은 폴더인지 폴더 번호로 가린다. 번호를 모르면 같은 것으로 본다
    let same = |a: &Path, b: &Path| {
        a == b
            || (key(a, true) == key(b, true)
                && !matches!((crate::dups::file_id(a), crate::dups::file_id(b)), (Some(x), Some(y)) if x != y))
    };
    if same(&a, &b) {
        Some("두 창이 같은 폴더입니다. 서로 다른 폴더를 골라 주세요.".into())
    } else if a.ancestors().any(|p| same(p, &b)) || b.ancestors().any(|p| same(p, &a)) {
        Some("한 폴더가 다른 폴더 안에 있어 비교할 수 없습니다.".into())
    } else {
        None
    }
}

/// 수정 시각은 2초까지 같은 것으로 본다 (USB 메모리 등은 2초 단위로만 적는다)
pub fn compare(a: &Path, b: &Path, deep: bool, cancel: &AtomicBool, count: &AtomicUsize) -> Diff {
    if let Some(e) = cannot(a, b) {
        return Diff {
            error: Some(e),
            ..Default::default()
        };
    }
    // 한쪽이라도 대소문자를 가리지 않는 곳이면 Report 와 report 를 같은 파일로 맞춰 본다
    let fold = !(case_sensitive(a) && case_sensitive(b));
    compare_with(a, b, deep, fold, cancel, count)
}
fn compare_with(a: &Path, b: &Path, deep: bool, fold: bool, cancel: &AtomicBool, count: &AtomicUsize) -> Diff {
    let (l, r) = std::thread::scope(|s| {
        let h = s.spawn(|| read(a, deep, fold, cancel, count));
        let r = read(b, deep, fold, cancel, count);
        (h.join().unwrap(), r)
    });
    let mut d = Diff {
        temps: l.temps + r.temps,
        stopped: cancel.load(Ordering::Relaxed),
        ..Default::default()
    };
    // 멈춘 비교는 한쪽만 읽은 것이 '한쪽에만 있음'으로 보이므로 결과를 내지 않는다
    if d.stopped {
        return d;
    }
    let unknown: HashSet<&PathBuf> = l.unknown.keys().chain(r.unknown.keys()).collect();
    // 자신이나 위 폴더 중에 확인하지 못한 것이 있는가
    let hazy = |k: &Path| k.ancestors().any(|p| unknown.contains(&p.to_path_buf()));
    let keys: std::collections::BTreeSet<&PathBuf> = l.files.keys().chain(r.files.keys()).collect();
    let none = BTreeMap::new();
    for k in keys {
        let (xs, ys) = (l.files.get(k).unwrap_or(&none), r.files.get(k).unwrap_or(&none));
        // 글자까지 똑같은 이름끼리 먼저 맞추고, 하나씩만 있으면 대소문자가 달라도 맞춘다.
        // 대소문자만 다른 이름이 여럿이라 짝을 못 찾은 파일은 합치거나 빠뜨리지 않고 '확인 필요'로 보여 준다
        let mut pairs: Vec<(Option<(&PathBuf, &Info)>, Option<(&PathBuf, &Info)>)> = vec![];
        if xs.len() == 1 && ys.len() == 1 {
            pairs.push((xs.iter().next(), ys.iter().next()));
        } else {
            pairs.extend(xs.iter().map(|x| (Some(x), ys.get_key_value(x.0))));
            pairs.extend(ys.iter().filter(|y| !xs.contains_key(y.0)).map(|y| (None, Some(y))));
        }
        let clash = !xs.is_empty() && !ys.is_empty();
        for (x, y) in pairs {
            let (kind, why) = match (x, y) {
                (Some((_, x)), Some((_, y))) => {
                    if x.size == y.size && x.mtime > 0 && y.mtime > 0 && (x.mtime - y.mtime).abs() <= 2 {
                        (Kind::Same, "")
                    } else {
                        (Kind::Differ, "")
                    }
                }
                _ if hazy(k) => (Kind::Unknown, "다른 쪽 폴더를 확인하지 못함"),
                _ if clash => (Kind::Unknown, "다른 쪽에 대소문자만 다른 이름이 있음"),
                // 같은 이름의 폴더가 있으면 '없음'이 아니다
                (Some(_), None) if r.dirs.contains_key(k) => (Kind::Unknown, "다른 쪽에 같은 이름의 폴더가 있음"),
                (None, Some(_)) if l.dirs.contains_key(k) => (Kind::Unknown, "다른 쪽에 같은 이름의 폴더가 있음"),
                (Some(_), None) => (Kind::Left, ""),
                _ => (Kind::Right, ""),
            };
            d.rows.push(Row {
                kind,
                rel: x.or(y).map(|v| v.0.clone()).unwrap_or_default(),
                left: x.map(|v| *v.1),
                right: y.map(|v| *v.1),
                dir: false,
                why,
                on: false,
            });
        }
    }
    // 한쪽에만 있는 빈 폴더 (파일이 든 폴더는 파일을 복사할 때 함께 생긴다)
    if deep {
        for (me, other, kind) in [(&l, &r, Kind::Left), (&r, &l, Kind::Right)] {
            for (k, v) in &me.dirs {
                if other.dirs.contains_key(k) || other.files.contains_key(k) || hazy(k) {
                    continue;
                }
                for (rel, _) in v.iter().filter(|x| *x.1) {
                    d.rows.push(Row {
                        kind,
                        rel: rel.clone(),
                        left: None,
                        right: None,
                        dir: true,
                        why: "",
                        on: false,
                    });
                }
            }
        }
    }
    let ours = l.unknown.iter();
    for (_, v) in ours.chain(r.unknown.iter().filter(|x| !l.unknown.contains_key(x.0))) {
        for (rel, why) in v {
            d.rows.push(Row {
                kind: Kind::Unknown,
                rel: rel.clone(),
                left: None,
                right: None,
                dir: true,
                why,
                on: false,
            });
        }
    }
    d.rows.sort_by(|a, b| a.rel.cmp(&b.rel));
    d
}

/// 고른 것을 to 폴더 아래 같은 자리로 복사한다. 받는 곳에 같은 이름이 있으면 덮어쓰지 않고 실패로 남긴다
pub fn copy(from: &Path, to: &Path, items: &[(PathBuf, bool)], ctl: &ops::Ctl) -> ops::Outcome {
    let mut o = ops::Outcome::default();
    ctl.total.store(items.len(), Ordering::Relaxed);
    for (i, (rel, dir)) in items.iter().enumerate() {
        let (src, dst) = (from.join(rel), to.join(rel));
        if ctl.cancel.load(Ordering::Relaxed) {
            o.cancelled = true;
            o.left = items[i..].iter().map(|x| from.join(&x.0)).collect();
            break;
        }
        ctl.done.store(i, Ordering::Relaxed);
        let r = if !to.is_dir() {
            // 받는 드라이브가 빠졌을 때 엉뚱한 자리에 폴더를 만들지 않는다
            Err(std::io::Error::other("받는 폴더가 없음"))
        } else if *dir {
            std::fs::create_dir_all(&dst)
        } else {
            dst.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|_| ops::copy_file(&src, &dst, ctl))
        };
        match r {
            Ok(_) => {
                o.done.push(src);
                o.made.push(dst);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                o.cancelled = true;
                o.left = items[i..].iter().map(|x| from.join(&x.0)).collect();
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                o.failed.push((src, "받는 곳에 같은 이름이 이미 있어 건너뜀".into()));
            }
            Err(e) => o.failed.push((src, e.to_string())),
        }
    }
    ctl.done.store(items.len() - o.left.len(), Ordering::Relaxed);
    if let Ok(mut n) = ctl.notes.lock() {
        o.notes.append(&mut n);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(a: &Path, b: &Path, deep: bool) -> Diff {
        compare(a, b, deep, &AtomicBool::new(false), &AtomicUsize::new(0))
    }
    fn kinds(d: &Diff) -> Vec<(String, Kind)> {
        d.rows
            .iter()
            .map(|r| (r.rel.to_string_lossy().replace('\\', "/"), r.kind))
            .collect()
    }
    fn put(p: &Path, text: &str, t: u64) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(t))
            .unwrap();
    }
    #[test]
    fn compare_and_copy() {
        let d = walk::temp("diff");
        let (a, b) = (d.join("A"), d.join("B"));
        put(&a.join("same.txt"), "1", 1000);
        put(&b.join("same.txt"), "1", 1002);
        put(&a.join("newer.txt"), "1", 2000);
        put(&b.join("newer.txt"), "1", 1000);
        put(&a.join("sub/only.txt"), "abc", 1000);
        put(&b.join("r.txt"), "r", 1000);
        put(&a.join("~$x.docx"), "t", 1000);
        put(&a.join("clash"), "file", 1000);
        put(&b.join("clash/in.txt"), "x", 1000);
        std::fs::create_dir_all(a.join("empty")).unwrap();
        let r = run(&a, &b, true);
        assert_eq!(r.temps, 1);
        assert_eq!(
            kinds(&r),
            [
                ("clash", Kind::Unknown),
                ("clash/in.txt", Kind::Right),
                ("empty", Kind::Left),
                ("newer.txt", Kind::Differ),
                ("r.txt", Kind::Right),
                ("same.txt", Kind::Same),
                ("sub/only.txt", Kind::Left),
            ]
            .map(|x| (x.0.to_string(), x.1))
        );
        assert_eq!(run(&a, &b, false).rows.iter().filter(|r| r.kind == Kind::Left).count(), 0);
        // 복사: 없던 것만 생기고, 그사이 생긴 같은 이름은 그대로 둔다
        put(&b.join("late.txt"), "B", 1000);
        put(&a.join("late.txt"), "A", 1000);
        let items = [
            (PathBuf::from("sub/only.txt"), false),
            (PathBuf::from("empty"), true),
            (PathBuf::from("late.txt"), false),
        ];
        let o = copy(&a, &b, &items, &ops::Ctl::default());
        assert_eq!((o.done.len(), o.failed.len()), (2, 1));
        assert_eq!(std::fs::read_to_string(b.join("late.txt")).unwrap(), "B");
        assert_eq!(std::fs::read_to_string(b.join("sub/only.txt")).unwrap(), "abc");
        assert!(
            run(&a, &b, true).rows.iter().all(|r| r.kind != Kind::Left),
            "수정한 날짜까지 같게 복사된다"
        );
        let o = copy(&a, &d.join("없음"), &items, &ops::Ctl::default());
        assert!(o.done.is_empty() && !d.join("없음").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
    /// 대소문자만 다른 두 파일이 한 폴더에 함께 있을 때. 그런 폴더를 만들 수 없는 곳에서는 건너뛴다
    #[test]
    fn case_only_names() {
        let d = walk::temp("casename");
        let (a, b, c) = (d.join("A"), d.join("B"), d.join("C"));
        std::fs::create_dir_all(&a).unwrap();
        #[cfg(windows)]
        let on = std::process::Command::new("fsutil")
            .args(["file", "setCaseSensitiveInfo"])
            .arg(&a)
            .arg("enable")
            .output()
            .is_ok_and(|o| o.status.success());
        #[cfg(not(windows))]
        let on = false;
        put(&a.join("Report.txt"), "1", 1000);
        put(&a.join("report.txt"), "22", 1000);
        let both = std::fs::read_dir(&a).unwrap().count() == 2;
        assert_eq!(both, case_sensitive(&a), "폴더에 물어본 답과 실제가 같아야 한다");
        assert!(!on || both);
        if std::env::var_os("NDIR_EXPECT_CASE_SENSITIVE").is_some() {
            assert!(both, "대소문자를 구분하는 볼륨이어야 한다");
        }
        if both {
            put(&b.join("Report.txt"), "1", 1000);
            let with = |x: &Path, y: &Path, fold: bool| {
                kinds(&compare_with(x, y, true, fold, &AtomicBool::new(false), &AtomicUsize::new(0)))
            };
            let is = |r: Kind| [("Report.txt".to_string(), Kind::Same), ("report.txt".to_string(), r)];
            // 둘 다 구분하면 서로 다른 파일, 한쪽이 구분하지 않으면 짝을 못 찾은 쪽을 따로 보여 준다
            assert_eq!(with(&a, &b, false), is(Kind::Left));
            assert_eq!(with(&a, &b, true), is(Kind::Unknown));
            assert_eq!(with(&b, &a, true), is(Kind::Unknown));
            // 다른 쪽에 아무것도 없으면 둘 다 한쪽에만 있음
            std::fs::create_dir_all(&c).unwrap();
            assert!(with(&a, &c, true).iter().all(|x| x.1 == Kind::Left) && with(&a, &c, true).len() == 2);
            // 이름이 대소문자만 다른 두 폴더는 같은 폴더가 아니다
            std::fs::create_dir_all(a.join("Docs")).unwrap();
            std::fs::create_dir_all(a.join("docs")).unwrap();
            assert!(cannot(&a.join("Docs"), &a.join("docs")).is_none());
        }
        // Mac: 자모가 나뉜 한글(ᄒ+ᅡ+ᆫ)과 모은 한글은 같은 이름
        let (nfd, nfc) = (Path::new("\u{1112}\u{1161}\u{11ab}/A.txt"), Path::new("한/A.txt"));
        assert_eq!(key_as(nfd, false, true), nfc);
        assert_eq!(key_as(nfd, true, true), Path::new("한/a.txt"));
        assert_ne!(key_as(nfd, true, false), key_as(nfc, true, false));
        // 하나씩만 있으면 대소문자가 달라도 같은 파일로 본다
        let (e, f) = (d.join("E"), d.join("F"));
        put(&e.join("Sub/One.txt"), "1", 1000);
        put(&f.join("sub/one.TXT"), "1", 1000);
        let r = compare_with(&e, &f, true, true, &AtomicBool::new(false), &AtomicUsize::new(0));
        assert_eq!(kinds(&r), [("Sub/One.txt".to_string(), Kind::Same)]);
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn refuses_same_or_nested() {
        let d = walk::temp("nest");
        std::fs::create_dir_all(d.join("in")).unwrap();
        assert!(cannot(&d, &d).is_some());
        assert!(cannot(&d, &d.join("in")).is_some());
        if !case_sensitive(&d) {
            assert!(cannot(&d.join("in"), &d.join("IN")).is_some());
        }
        assert!(run(&d.join("없음"), &d, true).error.is_some());
        let _ = std::fs::remove_dir_all(&d);
    }
    #[cfg(unix)]
    #[test]
    fn unread_is_unknown_not_missing() {
        // 관리자 권한에서는 권한 0 폴더도 읽히므로 연결 폴더로 시험한다
        let d = walk::temp("unk");
        let (a, b) = (d.join("A"), d.join("B"));
        put(&a.join("x/1.txt"), "1", 1000);
        std::fs::create_dir_all(&b).unwrap();
        std::os::unix::fs::symlink(&a, b.join("x")).unwrap();
        let r = run(&a, &b, true);
        assert!(!r.rows.is_empty() && r.rows.iter().all(|r| r.kind == Kind::Unknown));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[cfg(windows)]
    #[test]
    fn windows_names_and_denied_folder() {
        let d = walk::temp("win");
        let (a, b) = (d.join("A"), d.join("B"));
        put(&a.join("Report.TXT"), "1", 1000);
        put(&b.join("report.txt"), "1", 1000);
        put(&a.join("no/1.txt"), "1", 1000);
        put(&b.join("no/1.txt"), "1", 1000);
        put(&b.join("no/2.txt"), "1", 1000);
        let deny = |x: &[&str]| {
            assert!(
                std::process::Command::new("icacls")
                    .arg(a.join("no"))
                    .args(x)
                    .output()
                    .unwrap()
                    .status
                    .success()
            )
        };
        deny(&["/deny", "*S-1-1-0:(RD)"]);
        let r = run(&a, &b, true);
        deny(&["/remove:d", "*S-1-1-0"]);
        assert_eq!(
            r.rows.iter().filter(|r| r.kind == Kind::Same).count(),
            1,
            "대소문자만 다른 이름은 같은 파일"
        );
        assert!(
            r.rows.iter().all(|r| r.kind != Kind::Right),
            "읽지 못한 폴더를 '없음'으로 보지 않는다"
        );
        assert!(r.rows.iter().any(|r| r.kind == Kind::Unknown));
        let _ = std::fs::remove_dir_all(&d);
    }
}
