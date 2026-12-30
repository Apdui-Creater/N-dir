//! 저장 공간 분석: 시스템·프로그램·내 파일의 용량, 폴더별 용량, 내 큰 파일, 유형별 비중, 오래된 파일, 삭제 추천.
//! 큰 파일·유형·오래된 파일은 내 파일만 다룬다. 여기서는 세기만 하고 파일은 건드리지 않는다.
use crate::walk;
use crate::zone::{self, Why, Zone};
use std::collections::HashMap;
use std::ffi::OsString;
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

/// 큰 파일 후보. 폴더가 드는 곳은 다 훑은 뒤에야 정해지므로 그때까지만 들고 있는다
#[derive(Clone)]
struct Cand {
    size: u64,
    mtime: i64,
    dir: usize,
    name: OsString,
    /// 폴더가 드는 곳에 따른 답 (Guess)
    zones: Guess,
    /// 가까이에 실행 파일이 있는 폴더로 정해져도 권할 것인가 (다운로드 폴더의 iso 등)
    near_ok: bool,
}
/// 큰 것부터 cap 개쯤만 남기는 자리. 파일이 아무리 많아도 커지지 않는다
#[derive(Clone)]
struct Top {
    v: Vec<Cand>,
    cap: usize,
    floor: u64,
}
impl Top {
    fn new(cap: usize) -> Self {
        Top {
            v: vec![],
            cap,
            floor: 0,
        }
    }
    /// 남을 만큼 클 때만 make 로 만들어 넣는다
    fn add(&mut self, size: u64, make: impl FnOnce() -> Cand) {
        if size < self.floor {
            return;
        }
        self.v.push(make());
        if self.v.len() >= self.cap * 2 {
            self.trim();
        }
    }
    /// 큰 것부터 cap 개만 남긴다. 크기가 같으면 이름 차례
    fn trim(&mut self) {
        if self.v.len() > self.cap {
            self.v
                .select_nth_unstable_by(self.cap - 1, |a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
            self.v.truncate(self.cap);
            self.v.shrink_to(self.cap * 2);
            self.floor = self.v.iter().map(|x| x.size).min().unwrap_or(0);
        }
    }
    fn merge(&mut self, mut t: Top) {
        t.trim();
        for c in t.v {
            self.add(c.size, || c);
        }
    }
    /// 폴더가 정해진 뒤, 맞는 것만 큰 것부터 n 개
    fn take(self, n: usize, dirs: &[walk::Dir], ok: impl Fn(&Cand) -> bool) -> Vec<Big> {
        let mut v: Vec<Big> = self
            .v
            .into_iter()
            .filter(ok)
            .map(|c| Big {
                size: c.size,
                path: dirs[c.dir].path.join(c.name),
                mtime: c.mtime,
            })
            .collect();
        v.sort_by(|a, b| b.size.cmp(&a.size).then(a.path.cmp(&b.path)));
        v.truncate(n);
        v
    }
}
/// 큰 파일 목록의 후보. 게임 자료처럼 프로그램 파일로 밝혀질 수 있는 것이 아무리 많아도
/// 틀림없는 내 파일이 밀려나지 않게 따로 모은다
struct Bigs {
    sure: Top,
    maybe: Top,
}
impl Bigs {
    fn new(cap: usize) -> Self {
        Bigs {
            sure: Top::new(cap),
            maybe: Top::new(cap),
        }
    }
    fn of(&mut self, zones: Guess) -> &mut Top {
        // 문서·사진처럼 가까이에 실행 파일이 있어도 내 파일인 것
        let sure = zones[1] == Zone::Mine;
        if sure { &mut self.sure } else { &mut self.maybe }
    }
    fn merge(&mut self, b: Bigs) {
        self.sure.merge(b.sure);
        self.maybe.merge(b.maybe);
    }
    fn take(mut self, dirs: &[walk::Dir], ok: impl Fn(&Cand) -> bool) -> Vec<Big> {
        self.maybe.v.append(&mut self.sure.v);
        self.maybe.take(TOP, dirs, ok)
    }
}
/// 폴더가 [내 폴더, 실행 파일이 가까운 내 폴더, 개발 폴더] 일 때 그 파일이 드는 곳. 프로그램 폴더면 언제나 프로그램
type Guess = [Zone; 3];
fn settle(g: Guess, dir: Zone, near: bool) -> Zone {
    match dir {
        Zone::Mine => g[near as usize],
        Zone::Dev => g[2],
        z => z,
    }
}
/// 한 폴더에서 드는 곳과 확장자가 같은 파일을 더한 값
struct Sum {
    zones: Guess,
    ext: u32,
    n: u32,
    size: u64,
    /// 1년·2년·3년 넘게 고치지 않은 것 (없으면 자리를 쓰지 않는다)
    old: Option<Box<[(u32, u64); 3]>>,
}
/// 폴더 하나에서 읽은 것. 파일마다의 정보는 남기지 않는다
#[derive(Default)]
struct Raw {
    fact: zone::Fact,
    sums: Vec<Sum>,
    /// (까닭, near_ok, 파일 수, 크기 합)
    tips: Vec<(Why, bool, usize, u64)>,
    size: u64,
    files: usize,
    missed: usize,
    unread: bool,
}
/// 후보를 넉넉히 남겨 두는 수. 이 가운데 프로그램 파일로 밝혀진 것을 뺀 뒤 TOP 개를 보인다
const SPARE: usize = 5000;
/// 서로 다른 확장자를 따로 세는 최대 수. 넘으면 '그 밖의 확장자'로 묶는다
const EXTS: usize = 20_000;
const REST: &str = "그 밖의 확장자";
/// 확장자의 번호. 처음 나온 것이면 새로 매긴다
fn ext_id(ids: &mut HashMap<String, u32>, ext: String) -> u32 {
    if let Some(i) = ids.get(&ext) {
        return *i;
    }
    let ext = if ids.len() < EXTS || kind_of(&ext) != "그 밖" {
        ext
    } else {
        REST.into()
    };
    let n = ids.len() as u32;
    *ids.entry(ext).or_insert(n)
}

pub fn measure(root: &Path, now: i64, cancel: &AtomicBool, prog: &Prog) -> Usage {
    struct Acc {
        raw: Vec<Raw>,
        zones: [(u64, usize); zone::ZONES],
        ids: HashMap<String, u32>,
        big: Bigs,
        old: [Bigs; 3],
        tips: HashMap<Why, Top>,
        cloud: usize,
    }
    let acc = Mutex::new(Acc {
        raw: vec![],
        zones: Default::default(),
        ids: HashMap::new(),
        big: Bigs::new(SPARE),
        old: std::array::from_fn(|_| Bigs::new(SPARE)),
        tips: HashMap::new(),
        cloud: 0,
    });
    let dirs = walk::walk(
        root,
        cancel,
        |_, _, _| false,
        |f| {
            let names: Vec<_> = f.files.iter().map(|x| x.name.to_string_lossy()).collect();
            let subs: Vec<_> = f.subs.iter().map(|n| n.to_string_lossy()).collect();
            let mut r = Raw {
                fact: zone::fact(f.dir, &names, &subs),
                missed: f.missed,
                unread: f.unread,
                ..Default::default()
            };
            let place = r.fact.place;
            let at = zone::place_names(f.dir);
            let mut cloud = 0;
            // 이름을 살피고 더하는 일은 여러 스레드가 폴더마다 따로 하고, 모으는 일만 차례로 한다.
            // 파일이 수십만 개인 폴더도 있으므로 파일마다의 답은 남기지 않고, 합계와 큰 것 몇 개만 든다.
            // 큰 파일 후보는 폴더마다 TOP 개까지만: 큰 게임 자료가 수만 개 있는 폴더 하나가 다른 폴더의 후보를 밀어내지 않게 한다
            let mut exts: HashMap<String, u32> = HashMap::new();
            let mut slot: HashMap<(u32, Guess), usize> = HashMap::new();
            let mut big = Bigs::new(TOP);
            let mut old: [Bigs; 3] = std::array::from_fn(|_| Bigs::new(TOP));
            let mut tips: Vec<(Why, Top)> = vec![];
            for (x, name) in f.files.iter().zip(&names) {
                if x.cloud {
                    cloud += 1;
                    continue;
                }
                r.size += x.size;
                r.files += 1;
                // 고치거나 이 PC에 생긴 때 가운데 나중 것부터 센다. 어느 하나라도 모르면 권하지 않는다
                let idle = (x.mtime > 0 && x.made > 0).then(|| now - x.mtime.max(x.made));
                #[cfg(debug_assertions)] // 화면 시험용 파일은 방금 만든 것이라 수정 시각만 본다
                let idle = if std::env::var_os("NDIR_SYSROOT").is_some() {
                    Some(now - x.mtime)
                } else {
                    idle
                };
                let mine = |dir, near| zone::file(dir, near, f.dir, name, x.system);
                let zones = if place == Zone::Mine {
                    [mine(Zone::Mine, false), mine(Zone::Mine, true), mine(Zone::Dev, false)]
                } else {
                    [place; 3]
                };
                let advise = |near| {
                    zone::advise(&zone::Look {
                        at: &at,
                        dir: place,
                        near,
                        zone: zones[near as usize],
                        name,
                        size: x.size,
                        idle: idle.filter(|_| !x.hidden && !x.system),
                    })
                };
                let why = advise(false);
                // 자리만으로 정해지는 시스템·프로그램 파일은 크기만 더한다
                if place != Zone::Mine && why.is_none() {
                    continue;
                }
                let near_ok = why.is_some() && advise(true) == why;
                let cand = || Cand {
                    size: x.size,
                    mtime: x.mtime,
                    dir: f.id,
                    name: x.name.clone(),
                    zones,
                    near_ok,
                };
                if let Some(w) = why {
                    let t = match tips.iter().position(|t| t.0 == w) {
                        Some(i) => i,
                        None => {
                            tips.push((w, Top::new(SPARE)));
                            tips.len() - 1
                        }
                    };
                    tips[t].1.add(x.size, cand);
                    match r.tips.iter_mut().find(|t| (t.0, t.1) == (w, near_ok)) {
                        Some(t) => (t.2, t.3) = (t.2 + 1, t.3 + x.size),
                        None => r.tips.push((w, near_ok, 1, x.size)),
                    }
                }
                if place != Zone::Mine {
                    continue;
                }
                let ext = Path::new(&**name)
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                let ext = ext_id(&mut exts, ext);
                let i = *slot.entry((ext, zones)).or_insert_with(|| {
                    r.sums.push(Sum {
                        zones,
                        ext,
                        n: 0,
                        size: 0,
                        old: None,
                    });
                    r.sums.len() - 1
                });
                let s = &mut r.sums[i];
                s.n += 1;
                s.size += x.size;
                // 어떻게 정해져도 내 파일이 아니면 목록에 넣지 않는다
                let listed = zones.contains(&Zone::Mine);
                if listed {
                    big.of(zones).add(x.size, cand);
                }
                for k in 0..3 {
                    if listed && x.mtime > 0 && now - x.mtime > YEAR * (k as i64 + 1) {
                        let o = &mut s.old.get_or_insert_default()[k];
                        *o = (o.0 + 1, o.1 + x.size);
                        old[k].of(zones).add(x.size, cand);
                    }
                }
            }
            let mut a = acc.lock().unwrap();
            let a = &mut *a;
            a.cloud += cloud;
            if place != Zone::Mine {
                a.zones[place as usize].0 += r.size;
                a.zones[place as usize].1 += r.files;
            }
            a.big.merge(big);
            for (to, from) in a.old.iter_mut().zip(old) {
                to.merge(from);
            }
            for (w, t) in tips {
                a.tips.entry(w).or_insert_with(|| Top::new(SPARE)).merge(t);
            }
            // 폴더 안에서 매긴 확장자 번호를 모두가 쓰는 번호로 바꾼다
            let mut ids = vec![0; exts.len()];
            for (e, i) in exts {
                ids[i as usize] = ext_id(&mut a.ids, e);
            }
            for s in &mut r.sums {
                s.ext = ids[s.ext as usize];
            }
            r.sums.shrink_to_fit();
            r.tips.shrink_to_fit();
            prog.files.fetch_add(f.files.len(), Ordering::Relaxed);
            prog.bytes.fetch_add(r.size, Ordering::Relaxed);
            if a.raw.len() <= f.id {
                a.raw.resize_with(f.id + 1, Raw::default);
            }
            a.raw[f.id] = r;
        },
    );
    let mut a = acc.into_inner().unwrap();
    a.raw.resize_with(dirs.len(), Raw::default);
    let up: Vec<usize> = dirs.iter().map(|d| d.parent).collect();
    let facts: Vec<zone::Fact> = a.raw.iter().map(|r| r.fact).collect();
    let (zones, near) = zone::settle(root, &up, &facts);

    let of = |c: &Cand| settle(c.zones, zones[c.dir], near[c.dir]);
    // 내 폴더의 파일은 그 폴더가 정말 내 폴더일 때만 권한다
    let advised = |d: usize, w: Why, near_ok: bool| w == Why::Temp || zones[d] == Zone::Mine && (near_ok || !near[d]);
    let big = a.big.take(&dirs, |c| of(c) == Zone::Mine);
    let mut old = a.old.map(|t| (0, 0, t.take(&dirs, |c| of(c) == Zone::Mine)));
    let mut tips: Vec<Tip> = zone::WHYS
        .iter()
        .filter_map(|w| {
            let t = a.tips.remove(w)?;
            Some(Tip {
                why: *w,
                files: 0,
                size: 0,
                items: t.take(TIPS, &dirs, |c| advised(c.dir, *w, c.near_ok)),
            })
        })
        .collect();
    let mut exts = vec![(0u64, 0usize); a.ids.len()];
    let (mut unread, mut shut, mut missed) = (vec![], 0, 0);
    let mut nodes: Vec<Node> = vec![];
    for (i, (d, r)) in dirs.into_iter().zip(a.raw).enumerate() {
        for s in &r.sums {
            let z = settle(s.zones, zones[i], near[i]);
            a.zones[z as usize].0 += s.size;
            a.zones[z as usize].1 += s.n as usize;
            if z != Zone::Mine {
                continue;
            }
            let e = &mut exts[s.ext as usize];
            *e = (e.0 + s.size, e.1 + s.n as usize);
            for (o, x) in old.iter_mut().zip(s.old.iter().flat_map(|x| x.iter())) {
                (o.0, o.1) = (o.0 + x.0 as usize, o.1 + x.1);
            }
        }
        for (w, near_ok, n, size) in &r.tips {
            if let Some(t) = tips.iter_mut().find(|t| t.why == *w && advised(i, *w, *near_ok)) {
                (t.files, t.size) = (t.files + n, t.size + size);
            }
        }
        let bad = r.unread || r.missed > 0;
        if zones[i] != Zone::Mine {
            shut += bad as usize;
        } else {
            missed += r.missed;
            if r.unread {
                unread.push(d.path.clone());
            }
        }
        nodes.push(Node {
            path: d.path,
            parent: d.parent,
            kids: vec![],
            size: r.size,
            files: r.files,
            own: r.size,
            own_files: r.files,
            bad,
            zone: zones[i],
        });
    }
    tips.retain(|t| t.files > 0);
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
    for (e, i) in a.ids {
        let (s, n) = exts[i as usize];
        if n == 0 {
            continue;
        }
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
    unread.sort();
    Usage {
        root: root.to_path_buf(),
        zones: a.zones,
        tips,
        shut,
        nodes,
        big,
        kinds,
        old,
        cloud: a.cloud,
        unread,
        missed,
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
    fn many_files_in_one_folder() {
        let d = walk::temp("usage_many");
        // 읽는 차례와 상관없이 큰 것부터 TOP 개가 남고, 합계에는 모두 들어간다
        for i in 1..=450usize {
            let f = std::fs::File::create(d.join(format!("{i}.{}", if i % 2 == 0 { "txt" } else { "mp3" }))).unwrap();
            f.set_len(i as u64).unwrap();
        }
        let u = measure(&d, crate::index::now(), &AtomicBool::new(false), &Prog::default());
        let v: Vec<u64> = u.big.iter().map(|b| b.size).collect();
        assert_eq!(v, (351..=450).rev().collect::<Vec<u64>>());
        assert_eq!((u.nodes[0].size, u.nodes[0].files), (450 * 451 / 2, 450));
        assert_eq!(u.kinds.iter().map(|k| k.files).collect::<Vec<_>>(), [225, 225]);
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
    #[test]
    fn top_keeps_the_largest() {
        let mut t = Top::new(10);
        for i in 0..1000u64 {
            t.add(i * 7919 % 1000, || Cand {
                size: i * 7919 % 1000,
                mtime: 0,
                dir: 0,
                name: i.to_string().into(),
                zones: [Zone::Mine; 3],
                near_ok: true,
            });
            assert!(t.v.len() < 20, "파일이 많아도 커지지 않는다");
        }
        let d = [walk::Dir {
            path: "/".into(),
            parent: 0,
        }];
        let v: Vec<u64> = t.take(5, &d, |c| c.size != 998).iter().map(|b| b.size).collect();
        assert_eq!(v, [999, 997, 996, 995, 994]);
    }
    /// 게임 자료가 아주 많아도, 그보다 작은 내 파일이 큰 파일 목록에서 밀려나지 않는다
    #[test]
    fn many_game_files_do_not_push_mine_out() {
        let d = walk::temp("usage_many");
        std::fs::create_dir_all(d.join("Game/data")).unwrap();
        std::fs::create_dir_all(d.join("일")).unwrap();
        std::fs::write(d.join("Game/g.exe"), "1").unwrap();
        for i in 0..SPARE * 2 + 50 {
            std::fs::write(d.join(format!("Game/data/{i}.pak")), "123456").unwrap();
        }
        std::fs::write(d.join("일/메일.pst"), "123").unwrap();
        let u = measure(&d, crate::index::now(), &AtomicBool::new(false), &Prog::default());
        assert!(u.big.iter().any(|b| b.path.ends_with("일/메일.pst")));
        assert!(!u.big.iter().any(|b| b.path.extension().is_some_and(|e| e == "pak")));
        assert_eq!(u.of(Zone::Program), (SPARE as u64 * 2 + 50) * 6 + 1);
        let _ = std::fs::remove_dir_all(&d);
    }
    /// 받은 설치 묶음 안에서는 setup.exe 옆의 iso 도 설치 파일로 권한다
    #[test]
    fn iso_next_to_exe_is_an_installer() {
        let d = walk::temp("usage_iso");
        std::fs::create_dir_all(d.join("Downloads/묶음")).unwrap();
        for n in ["setup.exe", "disk.iso"] {
            std::fs::write(d.join("Downloads/묶음").join(n), "1234").unwrap();
        }
        let later = crate::index::now() + 40 * 86400;
        let u = measure(&d, later, &AtomicBool::new(false), &Prog::default());
        let t = u.tips.iter().find(|t| t.why == Why::Installer).unwrap();
        assert_eq!((t.files, t.size, t.items.len()), (1, 4, 1));
        assert!(t.items[0].path.ends_with("disk.iso"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
