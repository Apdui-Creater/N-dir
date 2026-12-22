//! 저장 공간 분석: 폴더별 용량, 큰 파일, 유형별 비중, 오래된 파일. 보기만 하고 파일은 건드리지 않는다.
use crate::walk;
use std::collections::{BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// 큰 파일·오래된 파일 목록에 보일 최대 수
pub const TOP: usize = 100;
pub const YEAR: i64 = 365 * 24 * 3600;

pub struct Node {
    pub path: PathBuf,
    pub parent: usize,
    pub kids: Vec<usize>,
    /// 하위 폴더까지 모두 더한 크기와 파일 수
    pub size: u64,
    pub files: usize,
    /// 바로 아래 파일만
    pub own: u64,
    pub own_files: usize,
    /// 이 폴더나 하위 폴더에 읽지 못한 것이 있음
    pub bad: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Big {
    pub size: u64,
    pub path: PathBuf,
    pub mtime: i64,
}
pub struct Kind {
    pub name: &'static str,
    pub size: u64,
    pub files: usize,
    /// 확장자별 (큰 것부터)
    pub exts: Vec<(String, u64)>,
}
pub struct Usage {
    pub root: PathBuf,
    pub nodes: Vec<Node>,
    pub big: Vec<Big>,
    pub kinds: Vec<Kind>,
    /// 1년·2년·3년 넘게 고치지 않은 파일: (수, 크기 합, 큰 것부터 TOP 개)
    pub old: [(usize, u64, Vec<Big>); 3],
    /// 온라인 전용이라 용량에 넣지 않은 파일의 수
    pub cloud: usize,
    pub unread: Vec<PathBuf>,
    pub missed: usize,
    pub stopped: bool,
}
#[derive(Default)]
pub struct Prog {
    pub files: AtomicUsize,
    pub bytes: AtomicU64,
}

pub fn kind_of(ext: &str) -> &'static str {
    match ext {
        "pdf" | "doc" | "docx" | "docm" | "hwp" | "hwpx" | "xls" | "xlsx" | "xlsm" | "xlsb" | "csv" | "ppt" | "pptx" | "txt"
        | "rtf" | "md" | "odt" | "ods" | "odp" | "epub" => "문서",
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" | "svg" | "psd" | "ai" | "raw" | "cr2"
        | "nef" | "arw" | "dng" => "사진·그림",
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "mpg" | "mpeg" | "ts" => "동영상",
        "mp3" | "wav" | "flac" | "m4a" | "aac" | "ogg" | "wma" => "음악·녹음",
        "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "bz2" | "zst" | "alz" | "egg" | "iso" | "cab" => "압축 파일",
        "exe" | "msi" | "dll" | "sys" | "so" | "bin" | "lib" | "ocx" | "msix" | "appx" => "프로그램",
        "pst" | "ost" | "eml" | "msg" | "mbox" => "메일",
        _ => "그 밖",
    }
}

fn keep(h: &mut BinaryHeap<std::cmp::Reverse<Big>>, size: u64, path: impl FnOnce() -> PathBuf, mtime: i64) {
    if h.len() >= TOP && h.peek().is_some_and(|x| x.0.size >= size) {
        return;
    }
    h.push(std::cmp::Reverse(Big {
        size,
        path: path(),
        mtime,
    }));
    if h.len() > TOP {
        h.pop();
    }
}
fn sorted(h: BinaryHeap<std::cmp::Reverse<Big>>) -> Vec<Big> {
    let mut v: Vec<Big> = h.into_iter().map(|x| x.0).collect();
    v.sort_by(|a, b| b.size.cmp(&a.size).then(a.path.cmp(&b.path)));
    v
}

pub fn measure(root: &Path, now: i64, cancel: &AtomicBool, prog: &Prog) -> Usage {
    #[derive(Default)]
    struct Acc {
        own: Vec<(u64, usize, bool)>,
        big: BinaryHeap<std::cmp::Reverse<Big>>,
        old: [(usize, u64, BinaryHeap<std::cmp::Reverse<Big>>); 3],
        exts: HashMap<String, (u64, usize)>,
        cloud: usize,
        unread: Vec<PathBuf>,
        missed: usize,
    }
    let acc = Mutex::new(Acc::default());
    let dirs = walk::walk(
        root,
        cancel,
        |_, _, _| false,
        |f| {
            let mut a = acc.lock().unwrap();
            let (mut sum, mut n) = (0u64, 0usize);
            for x in &f.files {
                if x.cloud {
                    a.cloud += 1;
                    continue;
                }
                sum += x.size;
                n += 1;
                keep(&mut a.big, x.size, || f.dir.join(&x.name), x.mtime);
                for k in 0..3 {
                    if x.mtime > 0 && now - x.mtime > YEAR * (k as i64 + 1) {
                        a.old[k].0 += 1;
                        a.old[k].1 += x.size;
                        keep(&mut a.old[k].2, x.size, || f.dir.join(&x.name), x.mtime);
                    }
                }
                let ext = Path::new(&x.name)
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                let e = a.exts.entry(ext).or_default();
                e.0 += x.size;
                e.1 += 1;
            }
            if a.own.len() <= f.id {
                a.own.resize(f.id + 1, (0, 0, false));
            }
            a.own[f.id] = (sum, n, f.unread || f.missed > 0);
            a.missed += f.missed;
            if f.unread {
                a.unread.push(f.dir.to_path_buf());
            }
            prog.files.fetch_add(n, Ordering::Relaxed);
            prog.bytes.fetch_add(sum, Ordering::Relaxed);
        },
    );
    let mut a = acc.into_inner().unwrap();
    a.own.resize(dirs.len(), (0, 0, false));
    let mut nodes: Vec<Node> = dirs
        .into_iter()
        .zip(&a.own)
        .map(|(d, o)| Node {
            path: d.path,
            parent: d.parent,
            kids: vec![],
            size: o.0,
            files: o.1,
            own: o.0,
            own_files: o.1,
            bad: o.2,
        })
        .collect();
    // 아래 폴더의 번호가 언제나 더 크므로, 뒤에서부터 위 폴더에 더해 가면 된다
    for i in (1..nodes.len()).rev() {
        let (p, s, f, b) = (nodes[i].parent, nodes[i].size, nodes[i].files, nodes[i].bad);
        nodes[p].size += s;
        nodes[p].files += f;
        nodes[p].bad |= b;
        nodes[p].kids.push(i);
    }
    let sizes: Vec<u64> = nodes.iter().map(|n| n.size).collect();
    for n in &mut nodes {
        n.kids.sort_by(|a, b| sizes[*b].cmp(&sizes[*a]).then(a.cmp(b)));
    }
    let mut kinds: HashMap<&'static str, Kind> = HashMap::new();
    for (e, (s, n)) in a.exts {
        let name = kind_of(&e);
        let k = kinds.entry(name).or_insert(Kind {
            name,
            size: 0,
            files: 0,
            exts: vec![],
        });
        k.size += s;
        k.files += n;
        k.exts.push((e, s));
    }
    let mut kinds: Vec<Kind> = kinds.into_values().collect();
    kinds.sort_by(|a, b| b.size.cmp(&a.size).then(a.name.cmp(b.name)));
    for k in &mut kinds {
        k.exts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    }
    a.unread.sort();
    Usage {
        root: root.to_path_buf(),
        nodes,
        big: sorted(a.big),
        kinds,
        old: a.old.map(|(n, s, h)| (n, s, sorted(h))),
        cloud: a.cloud,
        unread: a.unread,
        missed: a.missed,
        stopped: cancel.load(Ordering::Relaxed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sums_and_lists() {
        let d = walk::temp("usage");
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::create_dir_all(d.join("c")).unwrap();
        let w = |p: &str, n: usize| std::fs::write(d.join(p), vec![0u8; n]).unwrap();
        w("a/1.pdf", 100);
        w("a/b/2.PDF", 300);
        w("c/3.mp4", 50);
        w("4", 7);
        for i in 0..120 {
            w(&format!("c/s{i}.txt"), 1);
        }
        let now = crate::index::now();
        let f = std::fs::OpenOptions::new().write(true).open(d.join("a/b/2.PDF")).unwrap();
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs((now - YEAR * 2 - 100) as u64);
        f.set_modified(t).unwrap();
        drop(f);
        let u = measure(&d, now, &AtomicBool::new(false), &Prog::default());
        assert_eq!((u.nodes[0].size, u.nodes[0].files), (577, 124));
        assert_eq!((u.nodes[0].own, u.nodes[0].own_files), (7, 1));
        let k0 = &u.nodes[u.nodes[0].kids[0]];
        assert_eq!((k0.path.clone(), k0.size), (d.join("a"), 400), "큰 폴더가 먼저");
        assert_eq!(u.big.len(), TOP);
        assert_eq!(u.big[0].path, d.join("a/b/2.PDF"));
        assert_eq!((u.kinds[0].name, u.kinds[0].size), ("문서", 520));
        assert_eq!(u.kinds[0].exts[0], ("pdf".to_string(), 400), "대문자 확장자도 함께 센다");
        assert_eq!((u.old[0].0, u.old[1].0, u.old[2].0), (1, 1, 0));
        assert!(u.unread.is_empty() && !u.nodes[0].bad);
        let _ = std::fs::remove_dir_all(&d);
    }
}
