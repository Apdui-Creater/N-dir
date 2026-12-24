//! 폴더 아래를 훑는 공통 부분: 저장 공간 분석, 중복 파일 찾기, 폴더 비교가 함께 쓴다.
//! 연결 폴더(심볼릭 링크·정션)는 따라가지 않으므로 돌고 도는 구조에서도 끝난다.
//! 읽지 못한 폴더와 항목은 버리지 않고 알려 준다.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};

pub struct File {
    pub name: OsString,
    pub size: u64,
    /// 수정 시각 (1970년부터의 초, 모르면 0)
    pub mtime: i64,
    /// 이 PC에 생긴 시각 (모르면 0). 받거나 복사해 온 파일은 수정 시각이 훨씬 옛날일 수 있다
    pub made: i64,
    /// 내용이 이 PC에 없고 클라우드에만 있는 파일 (열면 내려받기 시작함)
    pub cloud: bool,
    pub hidden: bool,
    /// 시스템 속성이 붙은 파일 (Windows)
    pub system: bool,
}
/// 폴더 하나를 읽은 결과
pub struct Found<'a> {
    pub id: usize,
    pub dir: &'a Path,
    pub files: Vec<File>,
    /// 안에 있는 폴더의 이름
    pub subs: Vec<OsString>,
    /// 따라가지 않은 연결 폴더·연결 파일
    pub links: Vec<OsString>,
    /// 읽지 못한 항목의 수
    pub missed: usize,
    /// 폴더 자체를 읽지 못함
    pub unread: bool,
}
/// 훑은 폴더. 번호는 찾은 차례라서 위 폴더의 번호가 언제나 더 작다 (맨 위 폴더는 0번이고 parent 도 0)
pub struct Dir {
    pub path: PathBuf,
    pub parent: usize,
}

pub fn secs(t: std::io::Result<std::time::SystemTime>) -> i64 {
    t.ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}
/// 온라인 전용 파일인가 (OneDrive 등이 붙이는 속성). 이런 파일은 읽기만 해도 내려받기가 시작된다
#[cfg(windows)]
pub fn is_cloud(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS
    m.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) != 0
}
/// Mac: iCloud 등에만 있고 내려받지 않은 파일 (SF_DATALESS)
#[cfg(target_os = "macos")]
pub fn is_cloud(m: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    m.st_flags() & 0x4000_0000 != 0
}
#[cfg(not(any(windows, target_os = "macos")))]
pub fn is_cloud(_m: &std::fs::Metadata) -> bool {
    false
}

#[cfg(windows)]
fn is_system(m: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 4 != 0
}
#[cfg(not(windows))]
fn is_system(_m: &std::fs::Metadata) -> bool {
    false
}

/// root 아래를 여러 스레드로 훑어 폴더마다 sink 를 부른다. skip(폴더, 하위 폴더 이름, 숨김) 이 참인 하위 폴더는 들어가지 않는다
pub fn walk(
    root: &Path,
    cancel: &AtomicBool,
    skip: impl Fn(&Path, &str, bool) -> bool + Sync,
    sink: impl Fn(Found) + Sync,
) -> Vec<Dir> {
    walk_if(root, cancel, skip, |f| {
        sink(f);
        true
    })
}
/// walk 와 같지만, sink 가 거짓을 돌려준 폴더는 그 아래로 들어가지 않는다 (안에 든 것을 보고 정할 때)
pub fn walk_if(
    root: &Path,
    cancel: &AtomicBool,
    skip: impl Fn(&Path, &str, bool) -> bool + Sync,
    sink: impl Fn(Found) -> bool + Sync,
) -> Vec<Dir> {
    struct Queue {
        all: Vec<Dir>,
        todo: Vec<usize>,
        busy: usize, // 지금 폴더를 읽고 있는 스레드 수 (0 이고 todo 도 비면 끝)
    }
    let first = Dir {
        path: root.to_path_buf(),
        parent: 0,
    };
    let q = Mutex::new(Queue {
        all: vec![first],
        todo: vec![0],
        busy: 0,
    });
    let cv = Condvar::new();
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let (id, dir) = {
                        let mut g = q.lock().unwrap();
                        loop {
                            if cancel.load(Ordering::Relaxed) {
                                cv.notify_all();
                                return;
                            }
                            if let Some(id) = g.todo.pop() {
                                g.busy += 1;
                                break (id, g.all[id].path.clone());
                            }
                            if g.busy == 0 {
                                cv.notify_all();
                                return;
                            }
                            g = cv.wait(g).unwrap();
                        }
                    };
                    let mut subs = vec![];
                    let mut f = Found {
                        id,
                        dir: &dir,
                        files: vec![],
                        subs: vec![],
                        links: vec![],
                        missed: 0,
                        unread: false,
                    };
                    match std::fs::read_dir(&dir) {
                        Err(_) => f.unread = true,
                        Ok(rd) => {
                            for (k, e) in rd.enumerate() {
                                // 항목이 아주 많은 폴더에서도 [중지]가 바로 먹도록 가끔 확인
                                if k % 256 == 255 && cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                let Some((e, ft)) = e.ok().and_then(|e| crate::index::file_type(&e).map(|t| (e, t))) else {
                                    f.missed += 1;
                                    continue;
                                };
                                let name = e.file_name();
                                let hidden = crate::index::hidden(&e, &name.to_string_lossy(), ft.is_dir());
                                if ft.is_dir() {
                                    if !skip(&dir, &name.to_string_lossy(), hidden) {
                                        subs.push(e.path());
                                    }
                                    f.subs.push(name);
                                } else if ft.is_file() {
                                    let Ok(m) = e.metadata() else {
                                        f.missed += 1;
                                        continue;
                                    };
                                    f.files.push(File {
                                        name,
                                        size: m.len(),
                                        mtime: secs(m.modified()),
                                        made: secs(m.created()),
                                        system: is_system(&m),
                                        cloud: is_cloud(&m),
                                        hidden,
                                    });
                                } else {
                                    f.links.push(name);
                                }
                            }
                        }
                    }
                    if !sink(f) {
                        subs.clear();
                    }
                    let mut g = q.lock().unwrap();
                    for p in subs {
                        let n = g.all.len();
                        g.all.push(Dir { path: p, parent: id });
                        g.todo.push(n);
                    }
                    g.busy -= 1;
                    cv.notify_all();
                }
            });
        }
    });
    q.into_inner().unwrap().all
}

#[cfg(test)]
pub fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("ndir_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn walks_all_once() {
        let d = temp("walk");
        for i in 0..30 {
            std::fs::create_dir_all(d.join(format!("a{i}/b"))).unwrap();
            std::fs::write(d.join(format!("a{i}/b/f")), "1234").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&d, d.join("loop")).unwrap();
        let (n, links) = (Mutex::new(0), Mutex::new(0));
        let dirs = walk(
            &d,
            &AtomicBool::new(false),
            |_, _, _| false,
            |f| {
                *n.lock().unwrap() += f.files.iter().map(|x| x.size).sum::<u64>();
                *links.lock().unwrap() += f.links.len();
            },
        );
        assert_eq!(*n.lock().unwrap(), 120);
        assert_eq!(dirs.len(), 61);
        assert!(dirs.iter().enumerate().skip(1).all(|(i, x)| x.parent < i));
        assert_eq!(*links.lock().unwrap(), if cfg!(unix) { 1 } else { 0 });
        let bad = Mutex::new(false);
        walk(
            &d.join("없음"),
            &AtomicBool::new(false),
            |_, _, _| false,
            |f| *bad.lock().unwrap() = f.unread,
        );
        assert!(*bad.lock().unwrap(), "없는 폴더는 '못 읽음'으로 알려 준다");
        let _ = std::fs::remove_dir_all(&d);
    }
}
