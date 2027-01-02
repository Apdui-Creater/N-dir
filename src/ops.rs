//! 파일 작업: 복사·이동·삭제·이름 바꾸기·새 폴더. 덮어쓰지 않는다. 항목마다 성공/실패를 따로 돌려준다.
use std::path::{Path, PathBuf};

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// 진행 상황과 취소 신호 (화면과 작업 스레드가 함께 봄)
#[derive(Default)]
pub struct Ctl {
    pub cancel: AtomicBool,
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    /// 진행 개수를 알 수 없는 일(Windows 에 맡긴 복사, ZIP)이다: 보여 줄 것이 없으므로 화면을 거듭 그리지 않는다
    pub uncounted: AtomicBool,
    /// 건너뛴 것(돌고 도는 연결 폴더 등)을 작업 스레드가 적어 둠
    pub notes: std::sync::Mutex<Vec<String>>,
}

/// left = 취소되어 손대지 않은 항목
#[derive(Debug, Default)]
pub struct Outcome {
    pub done: Vec<PathBuf>,
    pub made: Vec<PathBuf>,
    /// 되돌릴 수 있는 이동: 원래 경로와 옮긴 경로
    pub moved: Vec<(PathBuf, PathBuf)>,
    pub failed: Vec<(PathBuf, String)>,
    pub left: Vec<PathBuf>,
    pub cancelled: bool,
    /// 끝나긴 했지만 알려야 할 것
    pub notes: Vec<String>,
}

/// 같은 이름이 있으면 "이름 - 복사본", "이름 - 복사본 (2)" … 로 비켜 간 경로
pub fn free_name(dir: &Path, name: &str, tag: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && !dir.join(name).is_dir() => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 1.. {
        let cand = if n == 1 && !tag.is_empty() {
            format!("{stem}{tag}{ext}")
        } else if tag.is_empty() {
            format!("{stem} ({}){ext}", n + 1)
        } else {
            format!("{stem}{tag} ({n}){ext}")
        };
        let c = dir.join(cand);
        if !c.exists() {
            return c;
        }
    }
    unreachable!()
}

fn stopped() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Interrupted, "취소됨")
}

/// 파일 하나 복사. 받는 자리를 '없을 때만 만들기'로 잡고, 그 열린 파일에 끝까지 직접 쓴다
/// (이름 확인과 쓰기 사이에 다른 프로그램이 같은 이름을 만들어도 덮어쓰지 않고 실패). 조금씩 쓰면서 취소 신호를 확인하고,
/// 취소·오류면 쓰다 만 파일을 지운다. 속성(수정 시각·읽기 전용·숨김)은 다 쓴 뒤에 맞춘다.
pub fn copy_file(src: &Path, dst: &Path, ctl: &Ctl) -> std::io::Result<()> {
    use std::io::{Read, Write};
    let md = std::fs::metadata(src)?;
    let mut i = std::fs::File::open(src)?;
    let mut o = std::fs::OpenOptions::new().write(true).create_new(true).open(dst)?; // 이미 있으면 여기서 AlreadyExists 로 끝남(남의 파일은 건드리지 않음)
    let mut buf = vec![0u8; if md.len() < 1024 * 1024 { 64 * 1024 } else { 1024 * 1024 }];
    let r = (|| -> std::io::Result<()> {
        loop {
            if ctl.cancel.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            let n = i.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            o.write_all(&buf[..n])?;
        }
    })();
    if let Err(e) = r {
        drop(o);
        let _ = std::fs::remove_file(dst);
        return Err(e);
    } // 우리가 만든 파일이므로 지워도 됨
    // Windows 의 복사처럼 "인터넷에서 받음" 표시도 옮긴다. 적으면 시각이 바뀌므로 시각은 그 뒤에
    if let Some(m) = crate::zips::mark(src) {
        crate::zips::set_mark(dst, &m);
    }
    if let Ok(t) = md.modified() {
        let _ = o.set_modified(t);
    }
    drop(o);
    if !copy_attrs(src, dst, &md) {
        if let Ok(mut n) = ctl.notes.lock() {
            n.push(format!(
                "{} — 내용은 복사했지만 속성(읽기 전용·숨김 등)을 맞추지 못함",
                dst.display()
            ));
        }
    }
    Ok(())
}
#[cfg(windows)]
fn copy_attrs(_src: &Path, dst: &Path, md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    let w: Vec<u16> = crate::win::long_wide(dst).into_iter().chain(Some(0)).collect();
    let a = md.file_attributes() & (0x1 | 0x2 | 0x4 | 0x20); // 읽기 전용·숨김·시스템·보관
    a == 0 || unsafe { windows_sys::Win32::Storage::FileSystem::SetFileAttributesW(w.as_ptr(), a) } != 0
}
#[cfg(not(windows))]
fn copy_attrs(_src: &Path, dst: &Path, md: &std::fs::Metadata) -> bool {
    std::fs::set_permissions(dst, md.permissions()).is_ok()
}

/// 이름 바꿔 옮기기 — 받는 자리에 이미 무언가 있으면 덮어쓰지 않고 AlreadyExists 로 실패한다(운영체제가 한 번에 판단).
/// 다른 드라이브라서 못 옮기는 경우 등은 그 밖의 오류로 돌려주고, 부르는 쪽이 복사 후 삭제로 넘어간다.
#[cfg(windows)]
pub fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    let w = |p: &Path| crate::win::long_wide(p).into_iter().chain(Some(0)).collect::<Vec<u16>>();
    let (a, b) = (w(from), w(to));
    // 옵션 0: 덮어쓰기(MOVEFILE_REPLACE_EXISTING)도, 드라이브 간 복사(MOVEFILE_COPY_ALLOWED)도 허용하지 않음
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileExW(a.as_ptr(), b.as_ptr(), 0) } != 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    if matches!(e.raw_os_error(), Some(183) | Some(80)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "같은 이름이 이미 있음",
        ));
    } // ERROR_ALREADY_EXISTS / ERROR_FILE_EXISTS
    Err(e)
}
#[cfg(unix)]
pub fn rename_noreplace(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| {
        std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|_| std::io::Error::other("경로에 쓸 수 없는 글자가 있음"))
    };
    let (a, b) = (c(from)?, c(to)?);
    #[cfg(target_os = "macos")]
    let rc = {
        unsafe extern "C" {
            fn renamex_np(from: *const std::ffi::c_char, to: *const std::ffi::c_char, flags: std::ffi::c_uint)
            -> std::ffi::c_int;
        }
        unsafe { renamex_np(a.as_ptr(), b.as_ptr(), 0x4) }
    }; // RENAME_EXCL
    #[cfg(not(target_os = "macos"))]
    let rc = {
        unsafe extern "C" {
            fn renameat2(
                od: std::ffi::c_int,
                o: *const std::ffi::c_char,
                nd: std::ffi::c_int,
                n: *const std::ffi::c_char,
                flags: std::ffi::c_uint,
            ) -> std::ffi::c_int;
        }
        unsafe { renameat2(-100, a.as_ptr(), -100, b.as_ptr(), 1) }
    }; // AT_FDCWD, RENAME_NOREPLACE
    if rc == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    if e.kind() == std::io::ErrorKind::AlreadyExists {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "같은 이름이 이미 있음",
        ));
    }
    Err(e)
}

/// 폴더째 복사. 연결 폴더(심볼릭 링크·정션)는 탐색기처럼 내용을 따라가 복사하되,
/// 지금 복사 중인 위쪽 폴더를 다시 가리키면(돌고 도는 구조) 그 연결 폴더는 건너뛰고 적어 둔다.
/// 실패·취소하면 '이번에 우리가 만든' 복사본만 통째로 지운다. 받는 자리에 원래 있던 것(만들기 단계에서 AlreadyExists)은 건드리지 않는다.
fn copy_tree(src: &Path, dst: &Path, ctl: &Ctl) -> std::io::Result<()> {
    if ctl.cancel.load(Ordering::Relaxed) {
        return Err(stopped());
    }
    if !src.is_dir() {
        return copy_file(src, dst, ctl);
    } // 파일: copy_file 이 쓰다 만 것을 스스로 지움
    let real = std::fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
    std::fs::create_dir(dst)?; // 여기서 실패하면 우리가 만든 것이 없음 → 지울 것도 없음
    let mut above = vec![real];
    let r = (|| {
        for e in std::fs::read_dir(src)? {
            let e = e?;
            copy_tree_in(&e.path(), &dst.join(e.file_name()), ctl, &mut above)?;
        }
        Ok(())
    })();
    if r.is_err() {
        let _ = std::fs::remove_dir_all(dst);
    } // 만들기에 성공한 뒤의 실패: 반쯤 복사된 폴더를 남기지 않음
    r
}
fn copy_tree_in(src: &Path, dst: &Path, ctl: &Ctl, above: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if ctl.cancel.load(Ordering::Relaxed) {
        return Err(stopped());
    }
    if src.is_dir() {
        let real = std::fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
        if above.contains(&real) || above.len() > 255 {
            if let Ok(mut n) = ctl.notes.lock() {
                n.push(format!("{} — 위쪽 폴더를 다시 가리키는 연결 폴더라 건너뜀", src.display()));
            }
            return Ok(());
        }
        std::fs::create_dir(dst)?;
        above.push(real);
        let r = (|| {
            for e in std::fs::read_dir(src)? {
                let e = e?;
                copy_tree_in(&e.path(), &dst.join(e.file_name()), ctl, above)?;
            }
            Ok(())
        })();
        above.pop();
        r
    } else {
        copy_file(src, dst, ctl)
    }
}

/// srcs 를 dest 폴더에 복사(cut 이면 이동). 이동할 곳에 같은 이름이 있으면 그 항목은 실패로 남긴다(덮어쓰지 않음)
pub fn transfer(srcs: &[PathBuf], dest: &Path, cut: bool, ctl: &Ctl) -> Outcome {
    let mut o = Outcome::default();
    ctl.total.store(srcs.len(), Ordering::Relaxed);
    for (i, s) in srcs.iter().enumerate() {
        if ctl.cancel.load(Ordering::Relaxed) {
            o.cancelled = true;
            o.left.extend_from_slice(&srcs[i..]);
            break;
        }
        ctl.done.store(i, Ordering::Relaxed);
        let Some(name) = s.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            o.failed.push((s.clone(), "이름을 알 수 없음".into()));
            continue;
        };
        if !s.exists() {
            o.failed.push((s.clone(), "원본이 없음".into()));
            continue;
        }
        if dest.starts_with(s) {
            o.failed.push((s.clone(), "자기 자신 안으로는 넣을 수 없음".into()));
            continue;
        }
        let r = if cut {
            if s.parent() == Some(dest) {
                o.done.push(s.clone());
                continue;
            } // 같은 자리: 할 일 없음
            let to = dest.join(&name);
            if to.exists() {
                Err(std::io::Error::other("같은 이름이 이미 있음"))
            } else {
                // 같은 드라이브면 이름만 바꿔 옮기고, 다른 드라이브면 복사한 뒤 원본을 지움. 복사가 끝나기 전에는 원본을 건드리지 않음
                rename_noreplace(s, &to)
                    .or_else(|e| {
                        if e.kind() == std::io::ErrorKind::AlreadyExists {
                            return Err(e);
                        } // 그사이 같은 이름이 생김: 덮어쓰지 않고 원본도 그대로
                        copy_tree(s, &to, ctl).and_then(|_| {
                            (if s.is_dir() {
                                std::fs::remove_dir_all(s)
                            } else {
                                std::fs::remove_file(s)
                            })
                            .map_err(|e| {
                                std::io::Error::other(format!(
                                    "옮길 곳에 복사는 끝났지만 원본을 지우지 못함 (양쪽에 다 있음): {e}"
                                ))
                            })
                        })
                    })
                    .map(|_| to)
            }
        } else {
            let to = free_name(dest, &name, " - 복사본");
            copy_tree(s, &to, ctl).map(|_| to)
        };
        match r {
            Ok(to) => {
                o.done.push(s.clone());
                if cut {
                    o.moved.push((s.clone(), to.clone()));
                }
                o.made.push(to);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                o.cancelled = true;
                o.left.extend_from_slice(&srcs[i..]);
                break;
            }
            Err(e) => o.failed.push((s.clone(), e.to_string())),
        }
    }
    ctl.done.store(srcs.len() - o.left.len(), Ordering::Relaxed);
    if let Ok(mut n) = ctl.notes.lock() {
        o.notes.append(&mut n);
    }
    o
}

/// 옮긴 것을 원래 자리로. pairs 는 (원래 경로, 지금 경로). 결과의 done·failed·left 는 지금 경로, made 는 원래 경로다.
/// 원래 자리에 무엇이 있으면 덮어쓰지 않고 실패로 남긴다
pub fn move_back(pairs: &[(PathBuf, PathBuf)], ctl: &Ctl) -> Outcome {
    let mut o = Outcome::default();
    ctl.total.store(pairs.len(), Ordering::Relaxed);
    for (i, (old, now)) in pairs.iter().enumerate() {
        if ctl.cancel.load(Ordering::Relaxed) {
            o.cancelled = true;
            o.left.extend(pairs[i..].iter().map(|p| p.1.clone()));
            break;
        }
        ctl.done.store(i, Ordering::Relaxed);
        let r = if now.symlink_metadata().is_err() {
            Err(std::io::Error::other("옮긴 자리에 없음 (그 뒤에 옮기거나 지움)"))
        } else if !old.parent().is_some_and(|p| p.is_dir()) {
            Err(std::io::Error::other("원래 폴더가 없음"))
        } else if old.starts_with(now) {
            Err(std::io::Error::other("자기 자신 안으로는 넣을 수 없음"))
        } else if old.symlink_metadata().is_ok() {
            Err(std::io::Error::other("원래 자리에 같은 이름이 있음"))
        } else {
            // 다른 디스크일 때만 복사하고 지운다. 열려 있어 옮기지 못하는 파일까지 복사하면 양쪽에 다 남는다
            rename_here(now, old).or_else(|e| match e.kind() {
                std::io::ErrorKind::CrossesDevices => copy_tree(now, old, ctl).and_then(|_| {
                    (if now.is_dir() {
                        std::fs::remove_dir_all(now)
                    } else {
                        std::fs::remove_file(now)
                    })
                    .map_err(|e| {
                        std::io::Error::other(format!(
                            "원래 자리로 복사는 끝났지만 옮긴 쪽을 지우지 못함 (양쪽에 다 있음): {e}"
                        ))
                    })
                }),
                _ => Err(e),
            })
        };
        match r {
            Ok(()) => {
                o.done.push(now.clone());
                o.made.push(old.clone());
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                o.cancelled = true;
                o.left.extend(pairs[i..].iter().map(|p| p.1.clone()));
                break;
            }
            Err(e) => o.failed.push((now.clone(), e.to_string())),
        }
    }
    ctl.done.store(pairs.len() - o.left.len(), Ordering::Relaxed);
    if let Ok(mut n) = ctl.notes.lock() {
        o.notes.append(&mut n);
    }
    o
}

pub fn to_trash(paths: &[PathBuf]) -> Outcome {
    let mut o = Outcome::default();
    for p in paths {
        match trash::delete(p) {
            Ok(_) => o.done.push(p.clone()),
            Err(e) => o.failed.push((p.clone(), e.to_string())),
        }
    }
    o
}

/// 여러 파일을 한 번에 휴지통으로 (파일마다 따로 보내면 Mac 에서는 하나씩 Finder 를 불러 매우 느리다).
/// 한꺼번에 보내다 실패하면 남은 것만 하나씩 보낸다. 지워졌는지는 부른 쪽이 파일이 남았는지로 확인한다
#[cfg(not(windows))]
pub fn to_trash_all(paths: &[PathBuf]) {
    for v in paths.chunks(200) {
        if trash::delete_all(v).is_err() {
            let left: Vec<PathBuf> = v.iter().filter(|p| p.symlink_metadata().is_ok()).cloned().collect();
            to_trash(&left);
        }
    }
}

/// 휴지통을 거치지 않고 바로 지움 (되돌릴 수 없음)
pub fn purge(paths: &[PathBuf]) -> Outcome {
    let mut o = Outcome::default();
    for p in paths {
        match if p.is_dir() {
            std::fs::remove_dir_all(p)
        } else {
            std::fs::remove_file(p)
        } {
            Ok(_) => o.done.push(p.clone()),
            Err(e) => o.failed.push((p.clone(), e.to_string())),
        }
    }
    o
}

/// 파일 이름으로 쓸 수 없는가. Windows 는 끝의 마침표를 떼고, CON 같은 장치 이름을 따로 쓴다
pub fn bad_name(n: &str, windows: bool) -> bool {
    let n = n.trim();
    if n.is_empty() || n == "." || n == ".." || n.contains(['/', '\\', '\0']) {
        return true;
    }
    windows && {
        let stem = n.split('.').next().unwrap_or("").trim_end().to_uppercase();
        let port = |p: &str| {
            stem.strip_prefix(p)
                .is_some_and(|x| x.len() == 1 && x.as_bytes()[0].is_ascii_digit() && x != "0")
        };
        n.contains(['<', '>', ':', '"', '|', '?', '*'])
            || n.contains(|c: char| c < ' ')
            || n.ends_with('.')
            || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
            || port("COM")
            || port("LPT")
    }
}
/// ZIP 안의 경로에 Windows 가 만들 수 없는 이름(? * | 등, CON)이 있는가. 끝의 마침표와 빈칸은 Windows 가 떼고 만든다
fn unusable(rel: &Path, windows: bool) -> bool {
    windows
        && rel
            .iter()
            .any(|c| bad_name(c.to_string_lossy().trim_end_matches(['.', ' ']), true))
}
/// 같은 이름인지 견줄 때 쓰는 글자. fold: 대소문자를 가리지 않는 폴더인가 (folds)
pub fn name_key(n: &str, fold: bool) -> String {
    let n = Path::new(n.trim());
    let k = crate::diff::key_as(n, fold, cfg!(target_os = "macos"));
    k.to_string_lossy().into_owned()
}
/// 이 폴더가 대소문자만 다른 이름을 같은 이름으로 보는가. 운영체제가 아니라 폴더에 물어본다
pub fn folds(dir: &Path) -> bool {
    !crate::diff::case_sensitive(dir)
}
/// 여러 개의 이름을 바꾼다. "1 → 2, 2 → 3" 처럼 새 이름을 아직 바꾸지 않은 다른 항목이 쓰고 있으면 그것부터 바꾼다.
/// 돌려주는 값: 바뀐 새 경로들, 바꾸지 못한 것의 차례와 까닭
pub fn rename_all(jobs: &[(PathBuf, String)]) -> (Vec<PathBuf>, Vec<(usize, String)>) {
    rename_each(jobs, rename)
}
/// 바꾼 이름을 되돌린다. 원래 있던 이름이므로 앞뒤의 빈칸까지 그대로 쓴다
pub fn rename_back(jobs: &[(PathBuf, String)]) -> (Vec<PathBuf>, Vec<(usize, String)>) {
    rename_each(jobs, |p, n| {
        if p.symlink_metadata().is_err() {
            return Err("지워졌거나 다른 곳으로 옮겨짐".into());
        }
        let to = p.parent().ok_or("위치를 알 수 없음")?.join(n);
        rename_to(p, to)
    })
}
fn rename_each(
    jobs: &[(PathBuf, String)],
    rename: impl Fn(&Path, &str) -> Result<PathBuf, String>,
) -> (Vec<PathBuf>, Vec<(usize, String)>) {
    use std::collections::{HashMap, HashSet, VecDeque};
    let (mut made, mut bad) = (vec![], vec![]);
    let own = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // 아직 바꾸지 않은 항목들이 쓰는 이름과, 그 이름이 비기를 기다리는 항목들
    let mut fold: HashMap<Option<&Path>, bool> = HashMap::new();
    for (p, _) in jobs {
        fold.entry(p.parent()).or_insert_with(|| p.parent().is_none_or(folds));
    }
    let key = |p: &Path, n: &str| name_key(n, fold[&p.parent()]);
    let mut names: HashSet<(Option<&Path>, String)> = jobs.iter().map(|(p, _)| (p.parent(), key(p, &own(p)))).collect();
    let mut wait: HashMap<(Option<&Path>, String), Vec<usize>> = HashMap::new();
    let mut todo: VecDeque<usize> = (0..jobs.len()).collect();
    while let Some(i) = todo.pop_front() {
        let (p, new) = &jobs[i];
        let (old, want) = ((p.parent(), key(p, &own(p))), (p.parent(), key(p, new)));
        if want != old && names.contains(&want) {
            wait.entry(want).or_default().push(i);
            continue;
        }
        if *new == own(p) {
            made.push(p.clone()); // 그대로인 것은 건드리지 않는다 (이름 앞뒤의 빈칸도)
        } else {
            match rename(p, new) {
                Ok(to) => made.push(to),
                Err(e) => bad.push((i, e)),
            }
        }
        names.remove(&old);
        for w in wait.remove(&old).unwrap_or_default().into_iter().rev() {
            todo.push_front(w);
        }
    }
    let left = wait.into_values().flatten();
    bad.extend(left.map(|i| (i, "서로의 이름으로는 한 번에 바꿀 수 없음".to_string())));
    bad.sort_by_key(|b| b.0);
    (made, bad)
}

pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let n = new_name.trim();
    if bad_name(n, cfg!(windows)) {
        return Err("쓸 수 없는 이름".into());
    }
    rename_to(path, path.parent().ok_or("위치를 알 수 없음")?.join(n))
}
fn rename_to(path: &Path, to: PathBuf) -> Result<PathBuf, String> {
    if to == path {
        return Ok(to);
    }
    #[cfg(target_os = "macos")]
    if only_case(path, &to) {
        return std::fs::rename(path, &to).map(|_| to).map_err(|e| e.to_string());
    }
    rename_here(path, &to).map(|_| to).map_err(|e| e.to_string())
}
/// 같은 디스크 안에서 옮기거나 이름을 바꾼다. 같은 이름이 있으면 실패한다
fn rename_here(path: &Path, to: &Path) -> std::io::Result<()> {
    let r = rename_noreplace(path, to);
    // 한 번에 확인하며 바꾸는 기능이 없는 디스크(일부 USB·네트워크 드라이브)에서는 먼저 보고 바꾼다
    #[cfg(unix)]
    let r = r.or_else(|e| match e.raw_os_error() {
        Some(libc::EINVAL | libc::ENOTSUP | libc::ENOSYS) if to.symlink_metadata().is_err() => std::fs::rename(path, to),
        Some(libc::EINVAL | libc::ENOTSUP | libc::ENOSYS) => Err(std::io::Error::other("같은 이름이 이미 있음")),
        _ => Err(e),
    });
    r
}

/// 대소문자만 바꾸는 것인가 (대소문자를 가리지 않는 Mac 디스크에서는 새 이름도 같은 파일로 보인다)
#[cfg(target_os = "macos")]
fn only_case(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &Path| p.symlink_metadata().ok().map(|m| (m.dev(), m.ino()));
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase() && id(a).is_some() && id(a) == id(b)
}

/// 이름 일괄 바꾸기에서 i 번째 파일의 새 이름. 확장자는 그대로 두고, 찾을 글자를 바꾼 뒤 틀({이름}, {번호})에 넣음
pub fn batch_name(
    name: &str,
    is_dir: bool,
    i: usize,
    find: &str,
    rep: &str,
    pattern: &str,
    start: usize,
    digits: usize,
) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(k) if k > 0 && !is_dir => (&name[..k], &name[k..]),
        _ => (name, ""),
    };
    let stem = if find.is_empty() {
        stem.to_string()
    } else {
        stem.replace(find, rep)
    };
    let pat = if pattern.trim().is_empty() { "{이름}" } else { pattern };
    format!(
        "{}{ext}",
        pat.replace("{이름}", &stem)
            .replace("{번호}", &format!("{:0w$}", start + i, w = digits.max(1)))
    )
}

/// 조금씩 옮기면서 취소 신호를 확인 (큰 파일 하나를 압축·풀기 하는 중에도 바로 멈추게)
pub fn copy_cancel(r: &mut impl std::io::Read, w: &mut impl std::io::Write, ctl: &Ctl) -> std::io::Result<u64> {
    let (mut buf, mut n) = (vec![0u8; 256 * 1024], 0u64);
    loop {
        if ctl.cancel.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let k = r.read(&mut buf)?;
        if k == 0 {
            return Ok(n);
        }
        w.write_all(&buf[..k])?;
        n += k as u64;
    }
}
/// 고른 항목들을 ZIP 하나로 묶음. 돌려주는 값: 만든 파일
pub fn zip_make(srcs: &[PathBuf], dir: &Path, ctl: &Ctl) -> Result<PathBuf, String> {
    use std::io::Write;
    let first = srcs.first().ok_or("고른 항목이 없음")?;
    let base = if srcs.len() == 1 {
        first.file_stem().unwrap_or_default().to_string_lossy().into_owned()
    } else {
        dir.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "묶음".into())
    };
    let out = free_name(dir, &format!("{base}.zip"), "");
    // '없을 때만 만들기': 이름을 고른 뒤 다른 작업이 같은 이름을 만들었으면 덮어쓰지 않고 실패
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&out)
        .map_err(|e| e.to_string())?;
    let run = move || -> Result<(), String> {
        let mut zw = zip::ZipWriter::new(file);
        let opt = zip::write::SimpleFileOptions::default();
        let mut stack: Vec<(PathBuf, String)> = srcs
            .iter()
            .rev()
            .map(|p| (p.clone(), p.file_name().unwrap_or_default().to_string_lossy().into_owned()))
            .collect();
        while let Some((p, name)) = stack.pop() {
            if ctl.cancel.load(Ordering::Relaxed) {
                return Err("취소됨".into());
            }
            // 연결 폴더(심볼릭 링크·정션)는 따라가지 않음: 위쪽을 가리키면 끝없이 돌기 때문. 건너뛴 것은 알림에 적음
            let is_link = std::fs::symlink_metadata(&p).map_or(false, |m| m.file_type().is_symlink());
            if is_link && p.is_dir() {
                if let Ok(mut n) = ctl.notes.lock() {
                    n.push(format!("{} — 연결 폴더라 압축에 넣지 않음", p.display()));
                }
                continue;
            }
            let md = std::fs::metadata(&p).ok();
            let opt = match md.as_ref().and_then(|m| m.modified().ok()).and_then(crate::zips::stamp) {
                Some(t) => opt.last_modified_time(t),
                None => opt,
            };
            if p.is_dir() {
                zw.add_directory(format!("{name}/"), opt).map_err(|e| e.to_string())?;
                let (mut kids, mut bad) = (Vec::new(), 0usize);
                for e in std::fs::read_dir(&p).map_err(|e| format!("{}: {e}", p.display()))? {
                    match e {
                        Ok(e) => kids.push(e.path()),
                        Err(_) => bad += 1,
                    }
                }
                if bad > 0 {
                    if let Ok(mut n) = ctl.notes.lock() {
                        n.push(format!("{} — {bad}개 항목을 읽지 못해 압축에 넣지 못함", p.display()));
                    }
                }
                kids.sort();
                kids.reverse();
                for k in kids {
                    let n = format!("{name}/{}", k.file_name().unwrap_or_default().to_string_lossy());
                    stack.push((k, n));
                }
            } else {
                // 4GB 넘는 파일은 큰 파일로 적어야 한다. 압축이 잘 안 되면 조금 커지고, 묶는 동안 파일이 커질 수도 있어 넉넉히 3GB 부터
                let big = md.is_none_or(|m| m.len() >= 3 << 30);
                zw.start_file(name, opt.large_file(big)).map_err(|e| e.to_string())?;
                let mut f = std::fs::File::open(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                copy_cancel(&mut f, &mut zw, ctl).map_err(|e| e.to_string())?;
            }
        }
        zw.finish().map_err(|e| e.to_string())?.flush().map_err(|e| e.to_string())
    };
    match run() {
        Ok(_) => Ok(out),
        Err(e) => {
            let _ = std::fs::remove_file(&out);
            Err(e)
        }
    }
}

/// ZIP 을 같은 이름의 새 폴더에 풂. 압축 파일 밖으로 나가는 경로는 무시
/// ZIP 풀기. 새 폴더를 만들어 그 안에 풀고, 실패하거나 취소되면 그 폴더째 지운다(반쯤 풀린 것을 남기지 않음).
/// 안전장치: 폴더 밖으로 나가는 경로는 버림 · 같은 경로가 두 번 나오면 덮어쓰지 않고 다른 이름으로 ·
/// 풀린 크기가 ZIP 에 적힌 크기를 넘으면 중단 · 적힌 전체 크기가 디스크 여유보다 크면 시작하지 않음
pub fn zip_extract(zipf: &Path, dir: &Path, ctl: &Ctl) -> Result<PathBuf, String> {
    zip_extract_free(zipf, dir, ctl, None)
}
pub fn zip_extract_free(zipf: &Path, dir: &Path, ctl: &Ctl, free: Option<u64>) -> Result<PathBuf, String> {
    let mut za = zip::ZipArchive::new(std::fs::File::open(zipf).map_err(|e| e.to_string())?)
        .map_err(|e| format!("ZIP 을 읽지 못함: {e}"))?;
    if za.len() > 500_000 {
        return Err(format!(
            "항목이 {}개나 들어 있는 ZIP 이라 풀지 않았습니다 (한도 50만 개)",
            za.len()
        ));
    }
    let mut total: u64 = 0;
    for i in 0..za.len() {
        if let Ok(f) = za.by_index_raw(i) {
            total = total.saturating_add(f.size());
        }
    }
    if let Some(free) = free {
        if total > free {
            return Err(format!(
                "풀면 {} 인데 디스크 여유가 {} 뿐이라 시작하지 않았습니다",
                crate::fsx::human(total),
                crate::fsx::human(free)
            ));
        }
    }
    let mark = crate::zips::mark(zipf);
    let out = free_name(dir, &zipf.file_stem().unwrap_or_default().to_string_lossy(), "");
    std::fs::create_dir(&out).map_err(|e| e.to_string())?;
    let r = (|| -> Result<(), String> {
        use std::io::Read;
        for i in 0..za.len() {
            if ctl.cancel.load(Ordering::Relaxed) {
                return Err("취소됨 — 풀던 폴더는 지웠습니다".into());
            }
            let mut f = za.by_index(i).map_err(|e| e.to_string())?;
            let place = crate::zips::place_of(&f).filter(|(rel, _)| !unusable(rel, cfg!(windows)));
            let Some((rel, is_dir)) = place else {
                if let Ok(mut n) = ctl.notes.lock() {
                    let name = crate::zips::name_of(&f).unwrap_or_default();
                    n.push(format!("폴더 밖을 가리키거나 쓸 수 없는 이름이라 풀지 않음: {name}"));
                }
                continue;
            };
            let mut to = out.join(rel);
            if is_dir {
                std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
                continue;
            }
            if let Some(par) = to.parent() {
                std::fs::create_dir_all(par).map_err(|e| e.to_string())?;
            }
            if to.exists() {
                // 같은 경로가 또 나옴(대소문자만 다른 이름 포함): 덮어쓰지 않음
                let (par, name) = (
                    to.parent().unwrap_or(&out).to_path_buf(),
                    to.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                );
                to = free_name(&par, &name, " - 중복");
                if let Ok(mut n) = ctl.notes.lock() {
                    n.push(format!("ZIP 안에 같은 경로가 두 번 있어 다른 이름으로 풂: {name}"));
                }
            }
            let size = f.size();
            let mut o = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&to)
                .map_err(|e| e.to_string())?;
            let n = copy_cancel(&mut (&mut f).take(size.saturating_add(1)), &mut o, ctl).map_err(|e| {
                if e.kind() == std::io::ErrorKind::Interrupted {
                    "취소됨 — 풀던 폴더는 지웠습니다".to_string()
                } else {
                    e.to_string()
                }
            })?;
            if n != size {
                return Err("풀린 크기가 ZIP 에 적힌 크기와 달라 중단했습니다 (손상되었거나 비정상 ZIP)".into());
            }
            if let Some(m) = &mark {
                crate::zips::set_mark(&to, m);
            }
            // 표시를 적으면 시각이 바뀌므로 시각은 맨 뒤에
            if let Some(t) = crate::zips::time_of(&f) {
                let _ = o.set_modified(t);
            }
        }
        Ok(())
    })();
    match r {
        Ok(()) => Ok(out),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&out);
            Err(e)
        }
    }
}

pub fn new_folder(dir: &Path) -> Result<PathBuf, String> {
    let p = free_name(dir, "새 폴더", "");
    std::fs::create_dir(&p).map(|_| p).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ndir_t_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    #[test]
    fn copy_never_overwrites() {
        let d = tmp("copy");
        let (a, b) = (d.join("a"), d.join("b"));
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::create_dir(&b).unwrap();
        std::fs::write(a.join("x.txt"), "1").unwrap();
        std::fs::write(a.join("sub/y.txt"), "2").unwrap();
        std::fs::write(b.join("x.txt"), "old").unwrap();
        let o = transfer(&[a.join("x.txt"), a.join("sub")], &b, false, &Ctl::default());
        assert_eq!((o.done.len(), o.failed.len()), (2, 0));
        assert_eq!(std::fs::read_to_string(b.join("x.txt")).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(b.join("x - 복사본.txt")).unwrap(), "1");
        assert!(b.join("sub/y.txt").exists());
        transfer(&[a.join("x.txt")], &b, false, &Ctl::default());
        assert!(b.join("x - 복사본 (2).txt").exists());
        transfer(&[a.join("x.txt")], &a, false, &Ctl::default());
        assert!(a.join("x - 복사본.txt").exists());
    }
    #[test]
    fn move_reports_each_item() {
        let d = tmp("move");
        let (a, b) = (d.join("a"), d.join("b"));
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        for n in ["1.txt", "2.txt", "3.txt"] {
            std::fs::write(a.join(n), n).unwrap();
        }
        std::fs::write(b.join("2.txt"), "keep").unwrap();
        let o = transfer(
            &[a.join("1.txt"), a.join("2.txt"), a.join("3.txt"), a.join("없음.txt")],
            &b,
            true,
            &Ctl::default(),
        );
        assert_eq!(o.done, vec![a.join("1.txt"), a.join("3.txt")]);
        assert_eq!(
            o.failed.iter().map(|f| f.0.clone()).collect::<Vec<_>>(),
            vec![a.join("2.txt"), a.join("없음.txt")]
        );
        assert!(
            a.join("2.txt").exists() && std::fs::read_to_string(b.join("2.txt")).unwrap() == "keep",
            "실패한 것은 원래 자리에 그대로"
        );
        assert!(transfer(&[a.clone()], &a.join("in"), true, &Ctl::default()).failed.len() == 1);
        let ctl = Ctl::default();
        ctl.cancel.store(true, Ordering::Relaxed);
        let o = transfer(&[a.join("2.txt")], &d, true, &ctl);
        assert!(
            o.cancelled && o.left == vec![a.join("2.txt")] && o.done.is_empty() && a.join("2.txt").exists(),
            "취소하면 남은 것은 그대로"
        );
    }
    #[test]
    fn rename_and_new_folder() {
        let d = tmp("ren");
        std::fs::write(d.join("a.txt"), "").unwrap();
        std::fs::write(d.join("b.txt"), "").unwrap();
        assert!(rename(&d.join("a.txt"), "b.txt").is_err());
        assert!(rename(&d.join("a.txt"), "a/b").is_err());
        assert!(rename(&d.join("a.txt"), "  ").is_err());
        assert_eq!(rename(&d.join("a.txt"), "한글 이름.txt").unwrap(), d.join("한글 이름.txt"));
        assert_eq!(
            batch_name("보고서_초안.docx", false, 0, "초안", "최종", "", 1, 2),
            "보고서_최종.docx"
        );
        assert_eq!(batch_name("a.pdf", false, 2, "", "", "{번호}. {이름}", 1, 2), "03. a.pdf");
        assert_eq!(batch_name("폴더.v1", true, 0, "", "", "{이름}_{번호}", 10, 3), "폴더.v1_010");
        std::fs::create_dir_all(d.join("묶을것/안")).unwrap();
        std::fs::write(d.join("묶을것/안/한글.txt"), "내용").unwrap();
        std::fs::write(d.join("묶을것/a.txt"), "A").unwrap();
        let z = zip_make(&[d.join("묶을것")], &d, &Ctl::default()).unwrap();
        assert_eq!(z, d.join("묶을것.zip"));
        let x = zip_extract(&z, &d, &Ctl::default()).unwrap();
        assert_eq!(x, d.join("묶을것 (2)"), "같은 이름 폴더가 있으면 비켜 감");
        assert_eq!(std::fs::read_to_string(x.join("묶을것/안/한글.txt")).unwrap(), "내용");
        std::fs::remove_dir_all(&x).unwrap();
        std::fs::remove_dir_all(d.join("묶을것")).unwrap();
        std::fs::remove_file(&z).unwrap();
        assert_eq!(new_folder(&d).unwrap(), d.join("새 폴더"));
        assert_eq!(new_folder(&d).unwrap(), d.join("새 폴더 (2)"));
    }
    #[cfg(unix)]
    #[test]
    fn copy_survives_link_loop() {
        let d = tmp("loop");
        let a = d.join("a");
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::write(a.join("sub/f.txt"), "1").unwrap();
        std::os::unix::fs::symlink(&a, a.join("sub/위로")).unwrap(); // 위쪽 폴더를 가리킴
        let out = d.join("out");
        std::fs::create_dir(&out).unwrap();
        std::os::unix::fs::symlink(&out, a.join("바깥")).unwrap(); // 돌지 않는 연결 폴더는 내용을 복사
        std::fs::write(out.join("o.txt"), "2").unwrap();
        let b = d.join("b");
        std::fs::create_dir(&b).unwrap();
        let o = transfer(&[a.clone()], &b, false, &Ctl::default());
        assert_eq!((o.done.len(), o.failed.len(), o.notes.len()), (1, 0, 1), "{:?}", o);
        assert!(b.join("a/sub/f.txt").exists() && !b.join("a/sub/위로").exists() && b.join("a/바깥/o.txt").exists());
    }
    #[test]
    fn zip_extract_cleans_up_and_keeps_duplicates() {
        use std::io::Write;
        let d = tmp("zipsafe");
        let z = d.join("dup.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&z).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("a.txt", o).unwrap();
            w.write_all(b"1").unwrap();
            w.start_file("A.TXT", o).unwrap();
            w.write_all(b"2").unwrap();
            w.start_file("../밖.txt", o).unwrap();
            w.write_all(b"3").unwrap();
            w.finish().unwrap();
        }
        let ctl = Ctl::default();
        let out = zip_extract(&z, &d, &ctl).unwrap();
        assert!(out.join("a.txt").exists() && !d.join("밖.txt").exists());
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2, "두 파일 모두 남아야 함");
        assert!(
            zip_extract_free(&z, &d, &Ctl::default(), Some(1)).is_err(),
            "여유 공간보다 크면 시작하지 않음"
        );
        let c = Ctl::default();
        c.cancel.store(true, Ordering::Relaxed);
        assert!(zip_extract(&z, &d, &c).is_err());
        assert!(
            !d.join("dup (2)").exists() && !d.join("dup - 복사본").exists(),
            "취소하면 풀던 폴더를 남기지 않음"
        );
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2, "ZIP 과 처음 푼 폴더만 있어야 함");
    }
    #[test]
    fn move_back_never_overwrites() {
        let d = tmp("undo");
        // 다른 디스크가 있으면 그쪽으로 (리눅스는 /dev/shm, Windows 자동 시험은 D:)
        let far = if cfg!(target_os = "linux") {
            PathBuf::from(format!("/dev/shm/ndir_undo_{}", std::process::id()))
        } else {
            std::env::current_dir()
                .unwrap()
                .join("target")
                .join(format!("ndir_undo_{}", std::process::id()))
        };
        for to in [d.join("받는 곳"), far] {
            let (a, ctl) = (d.join("원래"), Ctl::default());
            let _ = std::fs::remove_dir_all(&a);
            std::fs::create_dir_all(a.join("폴더/안")).unwrap();
            std::fs::create_dir_all(&to).unwrap();
            std::fs::write(a.join("1.txt"), "1").unwrap();
            std::fs::write(a.join("2.txt"), "2").unwrap();
            std::fs::write(a.join("폴더/안/3.txt"), "3").unwrap();
            let o = crate::transfer_os(&[a.join("1.txt"), a.join("2.txt"), a.join("폴더")], &to, true, &ctl);
            assert_eq!((o.done.len(), o.moved.len()), (3, 3), "{o:?}");
            assert!(!a.join("1.txt").exists() && to.join("폴더/안/3.txt").exists());
            // 그사이 원래 자리에 같은 이름이 생겼으면 그것만 남긴다
            std::fs::write(a.join("2.txt"), "새것").unwrap();
            let r = move_back(&o.moved, &ctl);
            assert_eq!((r.done.len(), r.failed.len()), (2, 1), "{r:?}");
            assert_eq!(std::fs::read_to_string(a.join("2.txt")).unwrap(), "새것");
            assert_eq!(std::fs::read_to_string(to.join("2.txt")).unwrap(), "2");
            assert_eq!(std::fs::read_to_string(a.join("폴더/안/3.txt")).unwrap(), "3");
            assert!(a.join("1.txt").exists() && !to.join("1.txt").exists() && !to.join("폴더").exists());
            // 비운 뒤 다시 하면 된다. 이미 되돌린 것을 또 되돌리지는 않는다
            std::fs::remove_file(a.join("2.txt")).unwrap();
            let r = move_back(&o.moved, &ctl);
            assert_eq!((r.done.len(), r.failed.len()), (1, 2), "{r:?}");
            assert_eq!(std::fs::read_to_string(a.join("2.txt")).unwrap(), "2");
            // 원래 폴더가 없어졌으면 만들지 않고 그대로 둔다
            let o = crate::transfer_os(&[a.join("1.txt")], &to, true, &ctl);
            std::fs::remove_dir_all(&a).unwrap();
            assert_eq!(move_back(&o.moved, &ctl).failed.len(), 1);
            assert!(to.join("1.txt").exists());
            // 복사와 같은 자리로의 이동은 적지 않는다
            assert!(crate::transfer_os(&[to.join("1.txt")], &d, false, &ctl).moved.is_empty());
            assert!(crate::transfer_os(&[to.join("1.txt")], &to, true, &ctl).moved.is_empty());
            let _ = std::fs::remove_file(d.join("1.txt"));
            let _ = std::fs::remove_dir_all(&to);
        }
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn zip_wrong_size_is_refused() {
        use std::io::Write;
        let d = tmp("zipsize");
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        w.start_file("a.txt", o).unwrap();
        w.write_all(&[b'a'; 1000]).unwrap();
        let b = w.finish().unwrap().into_inner();
        // 목차(PK 1 2)의 24번째 바이트부터가 원래 크기
        let at = b.windows(4).position(|x| x == b"PK\x01\x02").unwrap() + 24;
        for (n, ok) in [(1000u32, true), (1001, false), (999, false)] {
            let mut b = b.clone();
            b[at..at + 4].copy_from_slice(&n.to_le_bytes());
            let z = d.join(format!("{n}.zip"));
            std::fs::write(&z, b).unwrap();
            assert_eq!(zip_extract(&z, &d, &Ctl::default()).is_ok(), ok, "{n}");
            assert_eq!(d.join(n.to_string()).exists(), ok, "실패하면 풀던 폴더를 남기지 않음");
            assert_eq!(
                crate::fsx::zip_extract_one(&z.join("a.txt"), &Ctl::default()).is_ok(),
                ok,
                "{n}"
            );
        }
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn case_rename_all_asks_the_folder() {
        let d = tmp("caseren");
        assert_eq!((name_key("Ab", true), name_key("Ab", false)), ("ab".into(), "Ab".into()));
        let job = |a: &str, b: &str| (d.join(a), b.to_string());
        std::fs::write(d.join("Report.txt"), "1").unwrap();
        std::fs::write(d.join("b.txt"), "2").unwrap();
        // 대소문자를 가리는 폴더에서는 Report.txt 가 있어도 report.txt 를 만들 수 있다
        let (_, bad) = rename_all(&[job("Report.txt", "Report.txt"), job("b.txt", "report.txt")]);
        assert_eq!(bad.is_empty(), !folds(&d), "{bad:?}");
        assert_eq!(std::fs::read_to_string(d.join("Report.txt")).unwrap(), "1", "덮어쓰지 않는다");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn never_replaces_existing() {
        let d = tmp("norep");
        std::fs::write(d.join("a.txt"), "새것").unwrap();
        std::fs::write(d.join("b.txt"), "원래것").unwrap();
        let e = rename_noreplace(&d.join("a.txt"), &d.join("b.txt")).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(d.join("b.txt")).unwrap(), "원래것");
        assert!(d.join("a.txt").exists(), "실패하면 원본은 그대로");
        rename_noreplace(&d.join("a.txt"), &d.join("c.txt")).unwrap();
        assert!(!d.join("a.txt").exists() && d.join("c.txt").exists());
        std::fs::create_dir(d.join("폴더")).unwrap();
        std::fs::create_dir(d.join("있는폴더")).unwrap();
        assert!(rename_noreplace(&d.join("폴더"), &d.join("있는폴더")).is_err() && d.join("폴더").exists());
        // 복사: 받는 자리에 이미 있으면 덮어쓰지 않고, 그 파일을 지우지도 않음
        let e = copy_file(&d.join("c.txt"), &d.join("b.txt"), &Ctl::default()).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(d.join("b.txt")).unwrap(), "원래것");
        copy_file(&d.join("c.txt"), &d.join("d.txt"), &Ctl::default()).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("d.txt")).unwrap(), "새것");
        let c = Ctl::default();
        c.cancel.store(true, Ordering::Relaxed);
        assert!(
            copy_file(&d.join("c.txt"), &d.join("e.txt"), &c).is_err() && !d.join("e.txt").exists(),
            "취소하면 쓰다 만 파일을 남기지 않음"
        );
    }
    #[test]
    fn zip_korean_names_and_times() {
        use std::io::Write;
        let d = tmp("zipkr");
        // 한국어 Windows 방식(CP949, UTF-8 표시 없음)으로 이름을 적은 ZIP: 같은 길이의 이름으로 만든 뒤 바이트를 바꾼다
        let name = encoding_rs::EUC_KR.encode("계약서/보고서 최종.txt").0.into_owned();
        let same = "x".repeat(name.len());
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        let t = zip::DateTime::from_date_and_time(2024, 3, 5, 14, 20, 30).unwrap();
        w.start_file(same.as_str(), zip::write::SimpleFileOptions::default().last_modified_time(t))
            .unwrap();
        w.write_all("내용".as_bytes()).unwrap();
        let mut b = w.finish().unwrap().into_inner();
        for i in 0..=b.len() - name.len() {
            if &b[i..i + name.len()] == same.as_bytes() {
                b[i..i + name.len()].copy_from_slice(&name);
            }
        }
        let z = d.join("받은것.zip");
        std::fs::write(&z, b).unwrap();
        let top = crate::fsx::scan(&z).unwrap();
        assert_eq!(top.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["계약서"]);
        let one = crate::fsx::zip_extract_one(&z.join("계약서/보고서 최종.txt"), &Ctl::default()).unwrap();
        let out = zip_extract(&z, &d, &Ctl::default()).unwrap().join("계약서/보고서 최종.txt");
        assert!(!unusable(Path::new("계약서/보고서 1..txt"), true) && !unusable(Path::new("폴더./a"), true));
        for bad in ["a/b?.txt", "a*b/c.txt", "a|b", "CON", "a/nul.txt"] {
            assert!(unusable(Path::new(bad), true) && !unusable(Path::new(bad), false), "{bad}");
        }
        for f in [&one, &out] {
            assert_eq!(std::fs::read_to_string(f).unwrap(), "내용");
            let m = std::fs::metadata(f).unwrap().modified().unwrap();
            assert_eq!(crate::zips::stamp(m), Some(t), "{}", f.display());
        }
        // 묶을 때도 시각이 남는다
        let z = zip_make(&[out.clone()], &d, &Ctl::default()).unwrap();
        let back = zip_extract(&z, &d, &Ctl::default()).unwrap().join("보고서 최종.txt");
        assert_eq!(
            std::fs::metadata(back).unwrap().modified().unwrap(),
            std::fs::metadata(out).unwrap().modified().unwrap()
        );
    }
    #[test]
    fn rename_never_overwrites() {
        let d = tmp("ren2");
        let (a, b) = (d.join("a.txt"), d.join("b.txt"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        assert!(rename(&a, "b.txt").is_err());
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b");
        // 대소문자만 바꾸기
        assert_eq!(rename(&a, "A.txt").unwrap(), d.join("A.txt"));
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(names.contains(&"A.txt".into()) && !names.contains(&"a.txt".into()));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.join("없음"), d.join("끊긴 연결")).unwrap();
            assert!(rename(&b, "끊긴 연결").is_err());
            assert!(d.join("끊긴 연결").symlink_metadata().unwrap().file_type().is_symlink());
        }
        #[cfg(windows)]
        {
            let long = (0..5).fold(d.clone(), |p, _| p.join("가".repeat(60)));
            std::fs::create_dir_all(&long).unwrap();
            std::fs::write(long.join("a.txt"), "긴 경로").unwrap();
            assert!(rename(&long.join("a.txt"), "b.txt").is_ok());
        }
    }
    #[test]
    fn rename_many() {
        let d = tmp("renall");
        for n in ["1", "2", "3", "x"] {
            std::fs::write(d.join(n), n).unwrap();
        }
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap();
        let job = |a: &str, b: &str| (d.join(a), b.to_string());
        let (made, bad) = rename_all(&[job("1", "2"), job("2", "3"), job("3", "4")]);
        assert_eq!((made.len(), bad.len()), (3, 0));
        assert_eq!((read("2"), read("3"), read("4")), ("1".into(), "2".into(), "3".into()));
        let (made, bad) = rename_all(&[job("2", "3"), job("3", "2"), job("4", "x"), job("x", "x")]);
        assert_eq!(bad.iter().map(|b| b.0).collect::<Vec<_>>(), [0, 1, 2], "{made:?}");
        assert_eq!(
            (read("2"), read("3"), read("4"), read("x")),
            ("1".into(), "2".into(), "3".into(), "x".into())
        );
        // 그대로인 이름은 앞의 빈칸도 떼지 않는다
        std::fs::write(d.join(" 빈칸.txt"), "").unwrap();
        assert_eq!(rename_all(&[job(" 빈칸.txt", " 빈칸.txt")]).0, [d.join(" 빈칸.txt")]);
        // 되돌릴 때는 앞의 빈칸까지 살린다
        rename(&d.join(" 빈칸.txt"), "새.txt").unwrap();
        assert_eq!(rename_back(&[job("새.txt", " 빈칸.txt")]).0, [d.join(" 빈칸.txt")]);
        assert!(d.join(" 빈칸.txt").exists() && !d.join("빈칸.txt").exists());
        assert!(d.join(" 빈칸.txt").exists());
        // 길게 이어지는 것도 바로 끝난다
        let many: Vec<_> = (0..5000).map(|i| job(&format!("n{i}"), &format!("n{}", i + 1))).collect();
        for (p, _) in &many {
            std::fs::write(p, p.file_name().unwrap().to_str().unwrap()).unwrap();
        }
        let t = std::time::Instant::now();
        assert_eq!(rename_all(&many).0.len(), 5000);
        println!("5000개 {:?}", t.elapsed());
        assert_eq!((read("n1"), read("n5000")), ("n0".into(), "n4999".into()));
        for n in ["a?.txt", "a.", "CON", "con.txt", "Lpt1.log", "a:b", "", "..", "a/b"] {
            assert!(bad_name(n, true), "{n}");
        }
        for n in ["a.txt", "console.txt", "COM10", "보고서 (1).docx", ".gitignore"] {
            assert!(!bad_name(n, true), "{n}");
        }
        assert!(!bad_name("a?.txt", false));
    }
    /// 오래 걸려(수십 초) 평소에는 돌리지 않는다: cargo test --release -- --ignored over_4gb
    #[test]
    #[ignore]
    fn zip_over_4gb() {
        let d = tmp("zip4g");
        let f = d.join("큰 파일.bin");
        std::fs::File::create(&f).unwrap().set_len((4 << 30) + 12345).unwrap();
        let z = zip_make(&[f], &d, &Ctl::default()).unwrap();
        let out = zip_extract(&z, &d, &Ctl::default()).unwrap();
        assert_eq!(std::fs::metadata(out.join("큰 파일.bin")).unwrap().len(), (4 << 30) + 12345);
        let _ = std::fs::remove_dir_all(&d);
    }
}
