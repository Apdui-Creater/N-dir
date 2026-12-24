//! 저장 공간 분석: 시스템·프로그램·내 파일의 용량, 폴더별 용량, 내 큰 파일, 유형별 비중, 오래된 파일, 삭제 추천.
//! 큰 파일·유형·오래된 파일은 내 파일만 다룬다. 여기서는 세기만 하고 파일은 건드리지 않는다.
use crate::walk;
use crate::zone::{self, Why, Zone};
use std::collections::{BinaryHeap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// 큰 파일·오래된 파일 목록에 보일 최대 수
pub const TOP: usize = 100;
/// 삭제 추천의 까닭마다 보일 최대 수
pub const TIPS: usize = 2000;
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
    pub zone: Zone,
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
/// 까닭이 같은 삭제 추천 묶음
pub struct Tip {
    pub why: Why,
    /// 모두 몇 개, 몇 바이트인지 (목록에는 큰 것부터 TIPS 개)
    pub files: usize,
    pub size: u64,
    pub items: Vec<Big>,
}
pub struct Usage {
    pub root: PathBuf,
    /// 드는 곳(Zone)마다 크기와 파일 수
    pub zones: [(u64, usize); zone::ZONES],
    pub tips: Vec<Tip>,
    /// 읽지 못한 시스템·프로그램 폴더의 수
    pub shut: usize,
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

fn keep(h: &mut BinaryHeap<std::cmp::Reverse<Big>>, top: usize, size: u64, path: impl FnOnce() -> PathBuf, mtime: i64) {
    if h.len() >= top && h.peek().is_some_and(|x| x.0.size >= size) {
        return;
    }
    h.push(std::cmp::Reverse(Big {
        size,
        path: path(),
        mtime,
    }));
    if h.len() > top {
        h.pop();
    }
}
fn sorted(h: BinaryHeap<std::cmp::Reverse<Big>>) -> Vec<Big> {
    let mut v: Vec<Big> = h.into_iter().map(|x| x.0).collect();
    v.sort_by(|a, b| b.size.cmp(&a.size).then(a.path.cmp(&b.path)));
    v
}

pub fn measure(root: &Path, now: i64, cancel: &AtomicBool, prog: &Prog) -> Usage {
    /// 폴더 하나에서 읽은 것
    #[derive(Default)]
    struct Raw {
        fact: zone::Fact,
        files: Vec<walk::File>,
        missed: usize,
        unread: bool,
    }
    let raw: Mutex<Vec<Raw>> = Mutex::default();
    let dirs = walk::walk(
        root,
        cancel,
        |_, _, _| false,
        |f| {
            let names: Vec<_> = f.files.iter().map(|x| x.name.to_string_lossy()).collect();
            let files: Vec<&str> = names.iter().map(|n| &**n).collect();
            let subs: Vec<_> = f.subs.iter().map(|n| n.to_string_lossy()).collect();
            let subs: Vec<&str> = subs.iter().map(|n| &**n).collect();
            let fact = zone::fact(f.dir, &files, &subs);
            drop(names);
            let sum = f.files.iter().filter(|x| !x.cloud).map(|x| x.size).sum();
            prog.files.fetch_add(f.files.len(), Ordering::Relaxed);
            prog.bytes.fetch_add(sum, Ordering::Relaxed);
            let mut a = raw.lock().unwrap();
            if a.len() <= f.id {
                a.resize_with(f.id + 1, Raw::default);
            }
            a[f.id] = Raw {
                fact,
                files: f.files,
                missed: f.missed,
                unread: f.unread,
            };
        },
    );
    let mut raw = raw.into_inner().unwrap();
    raw.resize_with(dirs.len(), Raw::default);
    let up: Vec<usize> = dirs.iter().map(|d| d.parent).collect();
    let facts: Vec<zone::Fact> = raw.iter().map(|r| r.fact).collect();
    let (zones, near) = zone::settle(root, &up, &facts);

    #[derive(Default)]
    struct Acc {
        zones: [(u64, usize); zone::ZONES],
        tips: HashMap<Why, (usize, u64, BinaryHeap<std::cmp::Reverse<Big>>)>,
        big: BinaryHeap<std::cmp::Reverse<Big>>,
        old: [(usize, u64, BinaryHeap<std::cmp::Reverse<Big>>); 3],
        exts: HashMap<String, (u64, usize)>,
        cloud: usize,
        unread: Vec<PathBuf>,
        shut: usize,
        missed: usize,
    }
    let mut a = Acc::default();
    let mut nodes: Vec<Node> = vec![];
    for (i, (d, r)) in dirs.into_iter().zip(raw).enumerate() {
        let dir = zones[i];
        let at = zone::place_names(&d.path);
        let (mut sum, mut n) = (0u64, 0usize);
        for x in &r.files {
            if x.cloud {
                a.cloud += 1;
                continue;
            }
            sum += x.size;
            n += 1;
            let name = x.name.to_string_lossy();
            let z = zone::file(dir, near[i], &d.path, &name, x.system);
            a.zones[z as usize].0 += x.size;
            a.zones[z as usize].1 += 1;
            // 고치거나 이 PC에 생긴 때 가운데 나중 것부터 센다. 어느 하나라도 모르면 권하지 않는다
            let idle = (x.mtime > 0 && x.made > 0).then(|| now - x.mtime.max(x.made));
            #[cfg(debug_assertions)] // 화면 시험용 파일은 방금 만든 것이라 수정 시각만 본다
            let idle = if std::env::var_os("NDIR_SYSROOT").is_some() {
                Some(now - x.mtime)
            } else {
                idle
            };
            let look = zone::Look {
                at: &at,
                dir,
                near: near[i],
                zone: z,
                name: &name,
                size: x.size,
                idle: idle.filter(|_| !x.hidden && !x.system),
            };
            if let Some(why) = zone::advise(&look) {
                let t = a.tips.entry(why).or_default();
                t.0 += 1;
                t.1 += x.size;
                keep(&mut t.2, TIPS, x.size, || d.path.join(&x.name), x.mtime);
            }
            // 시스템·프로그램 파일은 지울 거리가 아니므로 아래 목록에는 넣지 않는다
            if z != Zone::Mine {
                continue;
            }
            keep(&mut a.big, TOP, x.size, || d.path.join(&x.name), x.mtime);
            for k in 0..3 {
                if x.mtime > 0 && now - x.mtime > YEAR * (k as i64 + 1) {
                    a.old[k].0 += 1;
                    a.old[k].1 += x.size;
                    keep(&mut a.old[k].2, TOP, x.size, || d.path.join(&x.name), x.mtime);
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
        let bad = r.unread || r.missed > 0;
        if dir != Zone::Mine {
            a.shut += bad as usize;
        } else {
            a.missed += r.missed;
            if r.unread {
                a.unread.push(d.path.clone());
            }
        }
        nodes.push(Node {
            path: d.path,
            parent: d.parent,
            kids: vec![],
            size: sum,
            files: n,
            own: sum,
            own_files: n,
            bad,
            zone: dir,
        });
    }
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
    let tips = zone::WHYS
        .iter()
        .filter_map(|w| {
            let (files, size, h) = a.tips.remove(w)?;
            Some(Tip {
                why: *w,
                files,
                size,
                items: sorted(h),
            })
        })
        .collect();
    Usage {
        root: root.to_path_buf(),
        zones: a.zones,
        tips,
        shut: a.shut,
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

impl Usage {
    pub fn of(&self, z: Zone) -> u64 {
        self.zones[z as usize].0
    }
    /// 휴지통으로 옮겨 없어진 파일을 목록과 합계에서 옮겨 적는다 → 옮긴 크기
    pub fn moved(&mut self, gone: &std::collections::HashSet<PathBuf>) -> u64 {
        let mut all = 0;
        for t in &mut self.tips {
            let from = if t.why == Why::Temp { Zone::App } else { Zone::Mine };
            for x in t.items.iter().filter(|x| gone.contains(&x.path)) {
                all += x.size;
                (t.files, t.size) = (t.files.saturating_sub(1), t.size.saturating_sub(x.size));
                let z = &mut self.zones[from as usize];
                *z = (z.0.saturating_sub(x.size), z.1.saturating_sub(1));
                let b = &mut self.zones[Zone::Bin as usize];
                *b = (b.0 + x.size, b.1 + 1);
            }
            t.items.retain(|x| !gone.contains(&x.path));
        }
        self.tips.retain(|t| t.files > 0);
        self.big.retain(|x| !gone.contains(&x.path));
        for o in &mut self.old {
            for x in o.2.iter().filter(|x| gone.contains(&x.path)) {
                (o.0, o.1) = (o.0.saturating_sub(1), o.1.saturating_sub(x.size));
            }
            o.2.retain(|x| !gone.contains(&x.path));
        }
        all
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
        w("4.txt", 7);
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
        assert_eq!((u.kinds[0].name, u.kinds[0].size), ("문서", 527));
        assert_eq!(u.kinds[0].exts[0], ("pdf".to_string(), 400), "대문자 확장자도 함께 센다");
        assert_eq!((u.old[0].0, u.old[1].0, u.old[2].0), (1, 1, 0));
        assert!(u.unread.is_empty() && !u.nodes[0].bad);
        assert_eq!(u.zones[Zone::Mine as usize], (577, 124));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn program_files_stay_out_of_lists() {
        let d = walk::temp("usage_zone");
        std::fs::create_dir_all(d.join("앱/data")).unwrap();
        let w = |p: &str, n: usize| std::fs::write(d.join(p), vec![0u8; n]).unwrap();
        w("앱/a.exe", 10);
        w("앱/a.dll", 10);
        w("앱/data/큰것.dat", 900);
        w("내것.pdf", 50);
        let u = measure(&d, crate::index::now(), &AtomicBool::new(false), &Prog::default());
        assert_eq!((u.of(Zone::Mine), u.of(Zone::Program)), (50, 920));
        assert_eq!(u.big.len(), 1, "프로그램 파일은 큰 파일 목록에 나오지 않는다");
        assert_eq!(u.nodes[0].size, 970, "폴더별 용량에는 모두 들어간다");
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn finds_program_around() {
        let d = walk::temp("usage_near");
        for p in [
            "Game1/game.exe",
            "Game1/bin/x.dll",
            "Game1/data/one.pak",
            "App2/bin/a.exe",
            "App2/bin/a.dll",
            "App2/data/two.dat",
            "App3/a.exe",
            "App3/a.dll",
            "App3/data/three.mp4",
            "Game4/game.exe",
            "Game4/data/four.pak",
            "Game4/video/끝.mp4",
            "Riot/live/V.exe",
            "Riot/SG/Binaries/Win64/S.exe",
            "Riot/SG/Binaries/Win64/x.dll",
            "Riot/SG/Content/Movies/m.mp4",
            "Downloads/package.json",
            "Downloads/setup.exe",
            "Downloads/x.dll",
            "Downloads/자료/글.pdf",
        ] {
            std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
            std::fs::write(d.join(p), "1234").unwrap();
        }
        let go = |p: &Path| {
            let u = measure(p, crate::index::now(), &AtomicBool::new(false), &Prog::default());
            let mut v: Vec<String> = u
                .big
                .iter()
                .map(|b| b.path.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        };
        assert_eq!(go(&d), ["package.json", "setup.exe", "x.dll", "글.pdf", "끝.mp4"]);
        for p in ["Game1/data", "App2/data", "App3/data", "Game4/data", "Riot/SG/Content/Movies"] {
            assert!(go(&d.join(p)).is_empty(), "{p} 만 골라도 프로그램 폴더로 본다");
        }
        let r = d.join("Game4/video");
        let (_, near) = zone::settle(&r, &[0], &[Default::default()]);
        assert!(near[0], "위쪽 실행 파일도 본다");
        assert_eq!(go(&d.join("Downloads/자료")), ["글.pdf"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
