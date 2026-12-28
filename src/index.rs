//! 파일 색인: 드라이브의 파일 이름을 한 번 훑어 메모리에 담아 두고, 검색어를 칠 때마다 그 안에서 바로 찾는다.
//! 관리자 권한 없이 폴더를 차례로 읽어 만든다(처음 한 번은 시간이 걸림). 만든 색인은 파일로 저장해 다음 실행 때 바로 쓴다.
//! 한글 초성(ㅌㅅㅂㄱㅅ → 투심보고서), 한영 오타(xntla → 투심, ㅔㅇㄹ → pdf)도 알아본다.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// 폴더 하나. 맨 위(드라이브)는 parent 가 NONE 이고 이름 자리에 전체 경로가 들어 있다. 하위 폴더는 항상 상위 폴더보다 뒤에 놓인다
#[derive(Clone, Copy)]
struct DirRec {
    parent: u32,
    off: u32,
    len: u16,
}
#[derive(Clone, Copy)]
struct FileRec {
    dir: u32,
    off: u32,
    len: u16,
    when: u32, // 수정 시각 (1970년부터의 초)
}
const NONE: u32 = u32::MAX;

/// 색인의 뒷부분(느린 드라이브: 네트워크·Google Drive)이 시작되는 자리와 그 부분을 훑은 시각
#[derive(Clone, Copy)]
struct Tail {
    dirs: u32,
    files: u32,
    arena: u32,
    roots: u32,
    built: i64,
    failed: u32,
    skipped: u32,
}

#[derive(Clone, Default)]
pub struct Index {
    dirs: Vec<DirRec>,
    files: Vec<FileRec>,
    arena: Vec<u8>, // 이름들을 이어 붙인 것 (UTF-8)
    pub roots: Vec<PathBuf>,
    /// 만든 시각 (1970년부터의 초). 느린 드라이브 부분이 붙어 있으면 앞부분(로컬)을 훑은 시각
    pub built: i64,
    /// 느린 드라이브 부분. 로컬은 자주, 느린 드라이브는 가끔 다시 훑으려고 따로 표시해 둔다
    tail: Option<Tail>,
    /// 열지 못한 폴더 수 (권한이 없는 다른 사용자 폴더 등). 그 안의 파일은 색인에 없다
    pub failed: u32,
    /// 폴더는 열었지만 그 안에서 읽지 못한 항목 수 (항목을 읽다 오류가 났거나 종류를 알 수 없었던 것). 이 항목들은 색인에 없다
    pub skipped: u32,
    /// 방금 훑으면서 다 읽지 못한 폴더 (폴더 번호, 참 = 아예 열지 못함 / 거짓 = 일부 항목만 못 읽음).
    /// 이전 색인에서 그 부분을 이어 붙일 때(fill_from) 쓰고, 저장하지는 않는다
    incomplete: Vec<(u32, bool)>,
    /// 폴더마다 하위 폴더 목록 (경로로 폴더를 찾을 때 씀). 처음 필요할 때 한 번 만든다
    kids: std::sync::OnceLock<Kids>,
}

/// 폴더별 하위 폴더 목록: start[d]..start[d+1] 자리의 ids 가 폴더 d 의 하위 폴더들. tops = 맨 위(드라이브) 폴더들
#[derive(Clone, Default)]
struct Kids {
    start: Vec<u32>,
    ids: Vec<u32>,
    tops: Vec<u32>,
}

/// 색인에 넣지 않는 폴더인가. depth = 드라이브 맨 위에서 몇 단계 아래의 폴더 안인지 (0 = 드라이브 바로 아래)
fn skip_dir(name: &str, depth: usize) -> bool {
    if depth == 0 {
        return name.starts_with('$')
            || ["windows", "system volume information", "recovery", "perflogs"]
                .iter()
                .any(|s| name.eq_ignore_ascii_case(s));
    }
    // 사용자 폴더 아래의 AppData (X:\Users\이름\AppData): 프로그램들의 내부 파일이라 뺀다
    depth == 2 && name.eq_ignore_ascii_case("appdata")
}

impl Index {
    pub fn files(&self) -> usize {
        self.files.len()
    }
    fn name(&self, off: u32, len: u16) -> &str {
        std::str::from_utf8(&self.arena[off as usize..off as usize + len as usize]).unwrap_or("")
    }
    fn dir_path(&self, mut d: u32) -> PathBuf {
        let mut parts: Vec<&str> = vec![];
        while d != NONE {
            let r = self.dirs[d as usize];
            parts.push(self.name(r.off, r.len));
            d = r.parent;
        }
        let mut p = PathBuf::new();
        for s in parts.iter().rev() {
            p.push(s);
        }
        p
    }
    /// 느린 드라이브 부분을 훑은 시각 (그런 부분이 없으면 None)
    pub fn tail_built(&self) -> Option<i64> {
        self.tail.map(|t| t.built)
    }
    /// 다른 색인을 뒤에 이어 붙인다(붙인 쪽이 "느린 드라이브 부분"이 된다). 크기가 한도를 넘으면 붙이지 않고 그대로 돌려준다
    pub fn append(mut self, o: Index) -> Index {
        let (d0, f0, a0) = (self.dirs.len() as u64, self.files.len() as u64, self.arena.len() as u64);
        let max = u32::MAX as u64 - 1;
        if self.tail.is_some()
            || d0 + o.dirs.len() as u64 > max
            || f0 + o.files.len() as u64 > max
            || a0 + o.arena.len() as u64 > max
        {
            return self;
        }
        let (d0, a0) = (d0 as u32, a0 as u32);
        self.tail = Some(Tail {
            dirs: d0,
            files: f0 as u32,
            arena: a0,
            roots: self.roots.len() as u32,
            built: o.built,
            failed: o.failed,
            skipped: o.skipped,
        });
        self.failed = self.failed.saturating_add(o.failed);
        self.skipped = self.skipped.saturating_add(o.skipped);
        self.dirs.extend(o.dirs.iter().map(|d| DirRec {
            parent: if d.parent == NONE { NONE } else { d.parent + d0 },
            off: d.off + a0,
            len: d.len,
        }));
        self.files.extend(o.files.iter().map(|f| FileRec {
            dir: f.dir + d0,
            off: f.off + a0,
            ..*f
        }));
        self.arena.extend_from_slice(&o.arena);
        self.roots.extend(o.roots);
        self.kids = Default::default();
        self
    }
    /// 느린 드라이브 부분을 뺀 앞부분(로컬)만의 색인
    pub fn head_index(&self) -> Index {
        let Some(t) = self.tail else { return self.clone() };
        Index {
            dirs: self.dirs[..t.dirs as usize].to_vec(),
            files: self.files[..t.files as usize].to_vec(),
            arena: self.arena[..t.arena as usize].to_vec(),
            roots: self.roots[..t.roots as usize].to_vec(),
            built: self.built,
            tail: None,
            failed: self.failed.saturating_sub(t.failed),
            skipped: self.skipped.saturating_sub(t.skipped),
            incomplete: vec![],
            kids: Default::default(),
        }
    }
    /// 로컬 부분의 맨 위 경로들
    pub fn head_roots(&self) -> &[PathBuf] {
        &self.roots[..self.tail.map_or(self.roots.len(), |t| t.roots as usize)]
    }
    fn kids(&self) -> &Kids {
        self.kids.get_or_init(|| {
            let n = self.dirs.len();
            let mut start = vec![0u32; n + 1];
            let mut tops = vec![];
            for (i, d) in self.dirs.iter().enumerate() {
                if d.parent == NONE {
                    tops.push(i as u32);
                } else {
                    start[d.parent as usize + 1] += 1;
                }
            }
            for i in 0..n {
                start[i + 1] += start[i];
            }
            let mut at = start.clone();
            let mut ids = vec![0u32; start[n] as usize];
            for (i, d) in self.dirs.iter().enumerate() {
                if d.parent != NONE {
                    let k = &mut at[d.parent as usize];
                    ids[*k as usize] = i as u32;
                    *k += 1;
                }
            }
            Kids { start, ids, tops }
        })
    }
    /// 느린 드라이브 부분만 떼어 낸 색인 (새로 훑은 로컬 색인 뒤에 다시 붙여 쓰려고)
    pub fn tail_index(&self) -> Option<Index> {
        let t = self.tail?;
        Some(Index {
            dirs: self.dirs[t.dirs as usize..]
                .iter()
                .map(|d| DirRec {
                    parent: if d.parent == NONE { NONE } else { d.parent - t.dirs },
                    off: d.off - t.arena,
                    len: d.len,
                })
                .collect(),
            files: self.files[t.files as usize..]
                .iter()
                .map(|f| FileRec {
                    dir: f.dir - t.dirs,
                    off: f.off - t.arena,
                    ..*f
                })
                .collect(),
            arena: self.arena[t.arena as usize..].to_vec(),
            roots: self.roots[t.roots as usize..].to_vec(),
            built: t.built,
            tail: None,
            failed: t.failed,
            skipped: t.skipped,
            incomplete: vec![],
            kids: Default::default(),
        })
    }
    /// 이 폴더가 색인에 들어 있는가 (색인을 만든 뒤에 생긴 폴더나 건너뛴 폴더면 false)
    pub fn has_dir(&self, p: &Path) -> bool {
        self.dir_id(p).is_some()
    }
    /// 이 경로가 들어 있는 색인의 맨 위(드라이브) 경로. 없으면 경로 그대로
    pub fn root_of(&self, p: &Path) -> PathBuf {
        let s = p.to_string_lossy();
        let roots: Vec<String> = self.roots.iter().map(|r| r.to_string_lossy().into_owned()).collect();
        match best_prefix(&s, roots.iter().map(|r| r.as_str())) {
            Some(i) => self.roots[i].clone(),
            None => p.to_path_buf(),
        }
    }
    /// 경로에 해당하는 폴더 번호 (색인에 없으면 None).
    /// 이름은 대소문자까지 똑같은 것을 먼저 찾고, 없을 때만 대소문자를 무시하고 찾는다
    /// (Mac·리눅스의 대소문자를 구분하는 볼륨에 Report 와 report 가 함께 있어도 맞는 쪽을 고른다. Windows 는 어차피 한쪽만 있다)
    fn dir_id(&self, p: &Path) -> Option<u32> {
        let s = p.to_string_lossy();
        #[cfg(target_os = "macos")]
        let s = nfc_hangul(&s).into_owned();
        let k = self.kids();
        let name_of = |i: u32| {
            let d = self.dirs[i as usize];
            self.name(d.off, d.len)
        };
        let ti = best_prefix(&s, k.tops.iter().map(|&i| name_of(i)))?;
        let mut cur = k.tops[ti];
        for part in s[name_of(cur).len()..].split(['\\', '/']).filter(|x| !x.is_empty()) {
            let kids = &k.ids[k.start[cur as usize] as usize..k.start[cur as usize + 1] as usize];
            cur = *kids
                .iter()
                .find(|&&c| name_of(c) == part)
                .or_else(|| kids.iter().find(|&&c| name_of(c).eq_ignore_ascii_case(part)))?;
        }
        Some(cur)
    }

    /// 방금 훑으면서 다 읽지 못한 폴더(incomplete)를 이전 색인(old)에서 채운다:
    /// 아예 열지 못한 폴더는 이전 색인의 그 폴더 아래 전체를, 일부 항목만 못 읽은 폴더는 이번에 보이지 않은 파일·하위 폴더를 이어 붙인다.
    /// (네트워크가 잠깐 끊기거나 권한 오류가 나도 전에 훑어 둔 파일이 검색에서 사라지지 않게)
    pub fn fill_from(&mut self, old: &Index) {
        let todo = std::mem::take(&mut self.incomplete);
        if todo.is_empty() || old.dirs.is_empty() {
            return;
        }
        // 이전 색인의 폴더별 파일 목록
        let mut start = vec![0u32; old.dirs.len() + 1];
        for f in &old.files {
            start[f.dir as usize + 1] += 1;
        }
        for i in 0..old.dirs.len() {
            start[i + 1] += start[i];
        }
        let mut at = start.clone();
        let mut fid = vec![0u32; old.files.len()];
        for (i, f) in old.files.iter().enumerate() {
            fid[at[f.dir as usize] as usize] = i as u32;
            at[f.dir as usize] += 1;
        }
        let ok = old.kids();
        let files_in = |d: u32| &fid[start[d as usize] as usize..start[d as usize + 1] as usize];
        let kids_in = |d: u32| &ok.ids[ok.start[d as usize] as usize..ok.start[d as usize + 1] as usize];
        let mut out = std::mem::take(self);
        // 일부만 못 읽은 폴더에서 이번에 이미 읽은 파일·하위 폴더 이름 (같은 것을 두 번 넣지 않게). 한 번만 훑어 모아 둔다
        type Names = std::collections::HashMap<u32, std::collections::HashSet<String>>;
        let partial: std::collections::HashSet<u32> = todo.iter().filter(|t| !t.1).map(|t| t.0).collect();
        let (mut seen_f, mut seen_d): (Names, Names) = Default::default();
        if !partial.is_empty() {
            for f in out.files.iter().filter(|f| partial.contains(&f.dir)) {
                seen_f.entry(f.dir).or_default().insert(out.name(f.off, f.len).to_string());
            }
            for d in out.dirs.iter().filter(|d| partial.contains(&d.parent)) {
                seen_d.entry(d.parent).or_default().insert(out.name(d.off, d.len).to_string());
            }
        }
        let none = std::collections::HashSet::new();
        for (id, whole) in todo {
            let Some(oid) = old.dir_id(&out.dir_path(id)) else { continue };
            let have_f = if whole { &none } else { seen_f.get(&id).unwrap_or(&none) };
            let have_d = if whole { &none } else { seen_d.get(&id).unwrap_or(&none) };
            for &fi in files_in(oid) {
                let f = old.files[fi as usize];
                let n = old.name(f.off, f.len);
                if !have_f.contains(n) {
                    out.push_file(id, n, f.when);
                }
            }
            // 하위 폴더는 그 아래 전체를 옮긴다
            let mut stack: Vec<(u32, u32)> = kids_in(oid)
                .iter()
                .filter(|&&c| !have_d.contains(old.name(old.dirs[c as usize].off, old.dirs[c as usize].len)))
                .map(|&c| (c, id))
                .collect();
            while let Some((oc, parent)) = stack.pop() {
                let d = old.dirs[oc as usize];
                let Some(nc) = out.push_dir(parent, old.name(d.off, d.len)) else {
                    break;
                };
                for &fi in files_in(oc) {
                    let f = old.files[fi as usize];
                    out.push_file(nc, old.name(f.off, f.len), f.when);
                }
                stack.extend(kids_in(oc).iter().map(|&c| (c, nc)));
            }
        }
        out.kids = Default::default();
        *self = out;
    }
    /// 방금 훑을 때 맨 위(드라이브) 폴더를 하나라도 아예 열지 못했는가
    pub fn root_failed(&self) -> bool {
        self.incomplete
            .iter()
            .any(|&(id, whole)| whole && self.dirs[id as usize].parent == NONE)
    }
    fn push_dir(&mut self, parent: u32, name: &str) -> Option<u32> {
        if self.dirs.len() as u64 + 1 >= u32::MAX as u64 || self.arena.len() as u64 + name.len() as u64 > u32::MAX as u64 {
            return None;
        }
        self.dirs.push(DirRec {
            parent,
            off: self.arena.len() as u32,
            len: name.len() as u16,
        });
        self.arena.extend_from_slice(name.as_bytes());
        Some(self.dirs.len() as u32 - 1)
    }
    fn push_file(&mut self, dir: u32, name: &str, when: u32) {
        if self.files.len() as u64 + 1 >= u32::MAX as u64 || self.arena.len() as u64 + name.len() as u64 > u32::MAX as u64 {
            return;
        }
        self.files.push(FileRec {
            dir,
            off: self.arena.len() as u32,
            len: name.len() as u16,
            when,
        });
        self.arena.extend_from_slice(name.as_bytes());
    }

    /// roots 아래를 여러 스레드로 훑어 색인을 만든다. count 에는 지금까지 찾은 파일 수를 계속 적어 준다(진행 표시용). 취소되면 None
    pub fn build(roots: Vec<PathBuf>, cancel: &AtomicBool, count: &AtomicUsize) -> Option<Index> {
        use std::sync::{Condvar, Mutex};
        struct Queue {
            todo: Vec<(u32, usize, PathBuf)>, // (폴더 번호, 깊이, 경로)
            busy: usize,
            dirs: Vec<DirRec>,
            arena: Vec<u8>, // 폴더 이름들
        }
        struct Local {
            files: Vec<FileRec>,
            arena: Vec<u8>,
            incomplete: Vec<(u32, bool)>,
        }
        let mut q0 = Queue {
            todo: vec![],
            busy: 0,
            dirs: vec![],
            arena: vec![],
        };
        for r in &roots {
            let s = r.to_string_lossy();
            let id = q0.dirs.len() as u32;
            q0.dirs.push(DirRec {
                parent: NONE,
                off: q0.arena.len() as u32,
                len: s.len().min(u16::MAX as usize) as u16,
            });
            q0.arena.extend_from_slice(&s.as_bytes()[..s.len().min(u16::MAX as usize)]);
            q0.todo.push((id, 0, r.clone()));
        }
        let q = (Mutex::new(q0), Condvar::new());
        let failed = AtomicUsize::new(0);
        let skipped = AtomicUsize::new(0);
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
        let locals: Vec<Local> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..workers)
                .map(|_| {
                    s.spawn(|| {
                        let mut me = Local {
                            files: vec![],
                            arena: vec![],
                            incomplete: vec![],
                        };
                        loop {
                            let (id, depth, dir) = {
                                let mut g = q.0.lock().unwrap();
                                loop {
                                    if cancel.load(Ordering::Relaxed) {
                                        q.1.notify_all();
                                        return me;
                                    }
                                    if let Some(t) = g.todo.pop() {
                                        g.busy += 1;
                                        break t;
                                    }
                                    if g.busy == 0 {
                                        q.1.notify_all();
                                        return me;
                                    }
                                    g = q.1.wait(g).unwrap();
                                }
                            };
                            let mut subs: Vec<String> = vec![];
                            let before = me.files.len();
                            let rd = std::fs::read_dir(&dir);
                            if rd.is_err() {
                                failed.fetch_add(1, Ordering::Relaxed);
                                me.incomplete.push((id, true));
                            }
                            if let Ok(rd) = rd {
                                let mut partial = false;
                                for (k, e) in rd.enumerate() {
                                    // 항목이 아주 많은 폴더(네트워크 등)에서도 [중지]가 바로 먹도록 가끔 확인
                                    if k % 256 == 255 && cancel.load(Ordering::Relaxed) {
                                        break;
                                    }
                                    // 항목을 읽다 오류가 나거나 종류를 알 수 없으면 조용히 버리지 않고 센다 (색인 상태 줄에 보여 줌)
                                    let Ok(e) = e else {
                                        skipped.fetch_add(1, Ordering::Relaxed);
                                        partial = true;
                                        continue;
                                    };
                                    let Some(ft) = file_type(&e) else {
                                        skipped.fetch_add(1, Ordering::Relaxed);
                                        partial = true;
                                        continue;
                                    };
                                    let name = e.file_name();
                                    let name = name.to_string_lossy();
                                    // Mac 은 한글 이름을 자모가 나뉜 꼴로 주기도 한다 → 한 글자로 모아 둔다 (검색어와 맞도록)
                                    #[cfg(target_os = "macos")]
                                    let name = std::borrow::Cow::<str>::Owned(nfc_hangul(&name).into_owned());
                                    if name.len() > u16::MAX as usize || hidden(&e, &name, ft.is_dir()) {
                                        continue;
                                    }
                                    if ft.is_dir() {
                                        // 연결 폴더(심볼릭 링크·정션)는 is_dir 이 아니라서 들어가지 않는다 → 돌고 도는 구조에서도 끝남
                                        if !skip_dir(&name, depth) {
                                            subs.push(name.into_owned());
                                        }
                                    } else if ft.is_file() {
                                        let when = e
                                            .metadata()
                                            .ok()
                                            .and_then(|m| m.modified().ok())
                                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                            .map_or(0, |d| d.as_secs().min(u32::MAX as u64) as u32);
                                        me.files.push(FileRec {
                                            dir: id,
                                            off: me.arena.len() as u32,
                                            len: name.len() as u16,
                                            when,
                                        });
                                        me.arena.extend_from_slice(name.as_bytes());
                                    }
                                }
                                if partial {
                                    me.incomplete.push((id, false));
                                }
                            }
                            count.fetch_add(me.files.len() - before, Ordering::Relaxed);
                            let mut g = q.0.lock().unwrap();
                            for n in subs {
                                let cid = g.dirs.len() as u32;
                                let off = g.arena.len() as u32;
                                g.dirs.push(DirRec {
                                    parent: id,
                                    off,
                                    len: n.len() as u16,
                                });
                                g.arena.extend_from_slice(n.as_bytes());
                                g.todo.push((cid, depth + 1, dir.join(&n)));
                            }
                            g.busy -= 1;
                            q.1.notify_all();
                        }
                    })
                })
                .collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let q = q.0.into_inner().ok()?;
        let (mut arena, dirs) = (q.arena, q.dirs);
        let mut files = Vec::with_capacity(locals.iter().map(|l| l.files.len()).sum());
        let mut incomplete = vec![];
        for l in locals {
            incomplete.extend(l.incomplete);
            let shift = arena.len() as u64;
            if shift + l.arena.len() as u64 > u32::MAX as u64 {
                break; // 이름만 4GB 를 넘는 경우(사실상 없음): 넘는 부분은 버림
            }
            arena.extend_from_slice(&l.arena);
            files.extend(l.files.into_iter().map(|f| FileRec {
                off: f.off + shift as u32,
                ..f
            }));
        }
        Some(Index {
            dirs,
            files,
            arena,
            roots,
            built: now(),
            tail: None,
            failed: failed.load(Ordering::Relaxed).min(u32::MAX as usize) as u32,
            skipped: skipped.load(Ordering::Relaxed).min(u32::MAX as usize) as u32,
            incomplete,
            kids: Default::default(),
        })
    }

    /// 이름이 검색어에 맞는 파일을 최신순으로 limit 개까지. scope 가 있으면 그 폴더 아래에서만.
    /// 돌려주는 값: (찾은 파일과 수정 시각, 맞는 파일의 전체 수). 취소되면 빈 결과
    pub fn search(&self, query: &str, scope: Option<&Path>, limit: usize, cancel: &AtomicBool) -> (Vec<(PathBuf, i64)>, usize) {
        // 먼저 친 그대로(초성 포함) 찾고, 하나도 없을 때만 한영 오타로 보고 다시 찾는다.
        // (처음부터 오타 변형까지 함께 찾으면 "go" 를 쳤을 때 "해" 가 들어간 파일까지 섞여 나온다)
        let strict = self.search_with(&Query::new(query, false), scope, limit, cancel);
        if strict.1 > 0 || cancel.load(Ordering::Relaxed) {
            return strict;
        }
        let loose = Query::new(query, true);
        if !loose.has_variants {
            return strict;
        }
        self.search_with(&loose, scope, limit, cancel)
    }

    fn search_with(&self, q: &Query, scope: Option<&Path>, limit: usize, cancel: &AtomicBool) -> (Vec<(PathBuf, i64)>, usize) {
        if q.is_empty() {
            return (vec![], 0);
        }
        // 찾을 범위에 드는 폴더 표시 (하위 폴더는 상위 폴더보다 뒤에 있으므로 한 번 훑으면 된다)
        let in_scope: Option<Vec<bool>> = match scope {
            None => None,
            Some(p) => {
                let Some(root) = self.dir_id(p) else { return (vec![], 0) };
                let mut v = vec![false; self.dirs.len()];
                v[root as usize] = true;
                for i in root as usize + 1..self.dirs.len() {
                    let par = self.dirs[i].parent;
                    v[i] = par != NONE && v[par as usize];
                }
                Some(v)
            }
        };
        let n = self.files.len();
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
        let chunk = n.div_ceil(workers).max(1);
        let mut hits: Vec<(u32, u32)> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..n)
                .step_by(chunk)
                .map(|lo| {
                    let in_scope = &in_scope;
                    s.spawn(move || {
                        let mut out = vec![];
                        let mut buf: Vec<char> = vec![];
                        for i in lo..(lo + chunk).min(n) {
                            if i % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                                return vec![];
                            }
                            let f = &self.files[i];
                            if in_scope.as_ref().is_some_and(|v| !v[f.dir as usize]) {
                                continue;
                            }
                            if q.matches(self.name(f.off, f.len), &mut buf) {
                                out.push((i as u32, f.when));
                            }
                        }
                        out
                    })
                })
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        });
        if cancel.load(Ordering::Relaxed) {
            return (vec![], 0);
        }
        let total = hits.len();
        // 최신순 (같은 시각이면 색인 순서대로 — 결과가 흔들리지 않게)
        let by = |a: &(u32, u32), b: &(u32, u32)| b.1.cmp(&a.1).then(a.0.cmp(&b.0));
        if hits.len() > limit {
            hits.select_nth_unstable_by(limit, by);
            hits.truncate(limit);
        }
        hits.sort_unstable_by(by);
        let out = hits
            .into_iter()
            .map(|(i, when)| {
                let f = &self.files[i as usize];
                (self.dir_path(f.dir).join(self.name(f.off, f.len)), when as i64)
            })
            .collect();
        (out, total)
    }

    /// scope 아래에서 이름과 수정 시각이 같은 파일끼리 묶는다. 중복 파일 찾기가 확인 전에 먼저 보여 줄 후보.
    /// 시스템 폴더는 빼고, dev 가 거짓이면 개발 폴더도 뺀다. → (살펴본 파일 수, 묶음마다 (경로, 수정 시각)). 색인에 없는 폴더면 None
    #[allow(clippy::type_complexity)]
    pub fn twins(&self, scope: &Path, dev: bool, cancel: &AtomicBool) -> Option<(usize, Vec<Vec<(PathBuf, i64)>>)> {
        use crate::dups;
        use std::hash::{Hash, Hasher};
        let root = self.dir_id(scope)? as usize;
        let n = self.dirs.len();
        // 안에 든 파일과 폴더의 이름으로 개발 폴더를 가린다
        let (mut mark, mut home) = (vec![false; n], vec![false; n]);
        if !dev {
            for f in &self.files {
                if dups::dev_file(self.name(f.off, f.len)) {
                    mark[f.dir as usize] = true;
                }
            }
            for d in self.dirs.iter().filter(|d| d.parent != NONE) {
                let name = self.name(d.off, d.len);
                mark[d.parent as usize] |= name == ".git";
                home[d.parent as usize] |= dups::home_sub(name);
            }
        }
        // 하위 폴더는 상위 폴더보다 뒤에 있으므로 한 번 훑으면 된다
        let mut on = vec![false; n];
        for i in root..n {
            let d = self.dirs[i];
            let top = d.parent == NONE;
            if i != root && (top || !on[d.parent as usize]) {
                continue;
            }
            let name = self.name(d.off, d.len);
            let system = !top && self.dirs[d.parent as usize].parent == NONE && {
                let p = self.dir_path(d.parent);
                dups::system_dir(&p, name)
            };
            on[i] = !(system || (!dev && !top && (dups::dev_parts(name) || (mark[i] && !home[i] && !dups::home_sub(name)))));
        }
        let mut count = 0;
        let mut v: Vec<(u64, u32)> = vec![];
        for (i, f) in self.files.iter().enumerate() {
            if i % 8192 == 0 && cancel.load(Ordering::Relaxed) {
                return None;
            }
            if !on[f.dir as usize] {
                continue;
            }
            count += 1;
            let name = self.name(f.off, f.len);
            if !crate::fsx::is_temp(name) {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (name.to_lowercase(), f.when).hash(&mut h);
                v.push((h.finish(), i as u32));
            }
        }
        v.sort_unstable();
        let mut out: Vec<&[(u64, u32)]> = v.chunk_by(|a, b| a.0 == b.0).filter(|g| g.len() > 1).collect();
        // 최근 것부터, 화면에 보여 줄 만큼만
        out.sort_by_key(|g| std::cmp::Reverse(self.files[g[0].1 as usize].when));
        let out = out
            .into_iter()
            .take(5000)
            .map(|g| {
                g.iter()
                    .take(100)
                    .map(|&(_, i)| {
                        let f = &self.files[i as usize];
                        (self.dir_path(f.dir).join(self.name(f.off, f.len)), f.when as i64)
                    })
                    .collect()
            })
            .collect();
        Some((count, out))
    }

    // ---- 파일로 저장하고 읽기 (다음 실행 때 다시 훑지 않고 바로 쓰기 위해). 형식: 표식 + 개수들 + 내용
    const MAGIC: &'static [u8; 8] = b"NDIRIX03";

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        use std::io::Write;
        let tmp = path.with_extension("tmp");
        {
            let mut w = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
            w.write_all(Self::MAGIC)?;
            w.write_all(&self.built.to_le_bytes())?;
            // 느린 드라이브 부분의 시작 자리 (없으면 전부 NONE)
            let t = self.tail.unwrap_or(Tail {
                dirs: NONE,
                files: NONE,
                arena: NONE,
                roots: NONE,
                built: 0,
                failed: 0,
                skipped: 0,
            });
            for v in [
                t.dirs,
                t.files,
                t.arena,
                t.roots,
                t.failed,
                self.failed,
                t.skipped,
                self.skipped,
            ] {
                w.write_all(&v.to_le_bytes())?;
            }
            w.write_all(&t.built.to_le_bytes())?;
            w.write_all(&(self.roots.len() as u32).to_le_bytes())?;
            for r in &self.roots {
                let s = r.to_string_lossy();
                w.write_all(&(s.len() as u32).to_le_bytes())?;
                w.write_all(s.as_bytes())?;
            }
            w.write_all(&(self.dirs.len() as u32).to_le_bytes())?;
            for d in &self.dirs {
                w.write_all(&d.parent.to_le_bytes())?;
                w.write_all(&d.off.to_le_bytes())?;
                w.write_all(&d.len.to_le_bytes())?;
            }
            w.write_all(&(self.files.len() as u32).to_le_bytes())?;
            for f in &self.files {
                w.write_all(&f.dir.to_le_bytes())?;
                w.write_all(&f.off.to_le_bytes())?;
                w.write_all(&f.len.to_le_bytes())?;
                w.write_all(&f.when.to_le_bytes())?;
            }
            w.write_all(&(self.arena.len() as u32).to_le_bytes())?;
            w.write_all(&self.arena)?;
            w.flush()?;
        }
        // 이전 색인을 먼저 지우지 않고 한 번에 바꿔치기한다 (바꾸다 실패해도 이전 색인은 남는다)
        std::fs::rename(&tmp, path)
    }

    /// 저장해 둔 색인을 읽는다. 형식이 다르거나 내용이 어긋나 있으면(잘린 파일 등) None
    pub fn load(path: &Path) -> Option<Index> {
        let b = std::fs::read(path).ok()?;
        let mut at = 0usize;
        let mut take = |n: usize| -> Option<&[u8]> {
            let s = b.get(at..at.checked_add(n)?)?;
            at += n;
            Some(s)
        };
        if take(8)? != Self::MAGIC {
            return None;
        }
        let u32_of = |s: &[u8]| u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
        let built = i64::from_le_bytes(take(8)?.try_into().ok()?);
        let t = [
            u32_of(take(4)?),
            u32_of(take(4)?),
            u32_of(take(4)?),
            u32_of(take(4)?),
            u32_of(take(4)?),
            u32_of(take(4)?),
            u32_of(take(4)?),
            u32_of(take(4)?),
        ];
        let t_built = i64::from_le_bytes(take(8)?.try_into().ok()?);
        let tail = (t[0] != NONE).then_some(Tail {
            dirs: t[0],
            files: t[1],
            arena: t[2],
            roots: t[3],
            built: t_built,
            failed: t[4],
            skipped: t[6],
        });
        let failed = t[5];
        let skipped = t[7];
        let nroots = u32_of(take(4)?) as usize;
        let mut roots = vec![];
        for _ in 0..nroots.min(64) {
            let n = u32_of(take(4)?) as usize;
            roots.push(PathBuf::from(std::str::from_utf8(take(n)?).ok()?));
        }
        let nd = u32_of(take(4)?) as usize;
        let raw = take(nd.checked_mul(10)?)?;
        let dirs: Vec<DirRec> = raw
            .chunks_exact(10)
            .map(|c| DirRec {
                parent: u32_of(&c[0..4]),
                off: u32_of(&c[4..8]),
                len: u16::from_le_bytes([c[8], c[9]]),
            })
            .collect();
        let nf = u32_of(take(4)?) as usize;
        let raw = take(nf.checked_mul(14)?)?;
        let files: Vec<FileRec> = raw
            .chunks_exact(14)
            .map(|c| FileRec {
                dir: u32_of(&c[0..4]),
                off: u32_of(&c[4..8]),
                len: u16::from_le_bytes([c[8], c[9]]),
                when: u32_of(&c[10..14]),
            })
            .collect();
        let na = u32_of(take(4)?) as usize;
        let arena = take(na)?.to_vec();
        // 어긋난 내용이 없는지: 이름 자리가 범위 안이고 글자로 읽히는지, 상위 폴더가 자기보다 앞에 있는지
        let ok_name = |off: u32, len: u16| {
            arena
                .get(off as usize..off as usize + len as usize)
                .is_some_and(|s| std::str::from_utf8(s).is_ok())
        };
        let dirs_ok = dirs
            .iter()
            .enumerate()
            .all(|(i, d)| ok_name(d.off, d.len) && (d.parent == NONE || (d.parent as usize) < i));
        let files_ok = files.iter().all(|f| ok_name(f.off, f.len) && (f.dir as usize) < dirs.len());
        // 느린 드라이브 부분의 경계: 범위 안이고, 그 부분의 폴더·파일·이름이 경계를 넘나들지 않는지
        let tail_ok = tail.is_none_or(|t| {
            let (td, tf, ta) = (t.dirs as usize, t.files as usize, t.arena);
            td <= dirs.len()
                && tf <= files.len()
                && ta as usize <= arena.len()
                && t.roots as usize <= roots.len()
                && dirs[td..]
                    .iter()
                    .all(|d| d.off >= ta && (d.parent == NONE || d.parent >= t.dirs))
                && dirs[..td].iter().all(|d| d.off < ta || d.len == 0)
                && files[tf..].iter().all(|f| f.off >= ta && f.dir >= t.dirs)
                && files[..tf].iter().all(|f| f.dir < t.dirs)
        });
        (dirs_ok && files_ok && tail_ok).then_some(Index {
            dirs,
            files,
            arena,
            roots,
            built,
            tail,
            failed,
            skipped,
            incomplete: vec![],
            kids: Default::default(),
        })
    }
}

/// 색인에서 빼는 항목: 숨김 파일·폴더, 시스템 파일(desktop.ini, Thumbs.db 등), Office 가 문서를 열어 둘 때 만드는 ~$ 임시 파일.
/// 폴더는 시스템 속성만으로는 빼지 않는다 (아이콘을 바꾼 일반 폴더에도 붙는 일이 있어서)
pub(crate) fn hidden(e: &std::fs::DirEntry, name: &str, is_dir: bool) -> bool {
    if !is_dir && name.starts_with("~$") {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let a = e.metadata().map_or(0, |m| m.file_attributes());
        const HIDDEN: u32 = 0x2;
        const SYSTEM: u32 = 0x4;
        if is_dir { a & HIDDEN != 0 } else { a & (HIDDEN | SYSTEM) != 0 }
    }
    #[cfg(not(windows))]
    {
        let _ = (e, is_dir);
        name.starts_with('.')
    }
}

/// 자모가 나뉜 한글(ᄐ+ᅮ → 투)을 한 글자로 모은다. 한글 자모가 없으면 그대로
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn nfc_hangul(s: &str) -> std::borrow::Cow<'_, str> {
    if !s.chars().any(|c| ('\u{1100}'..='\u{11FF}').contains(&c)) {
        return std::borrow::Cow::Borrowed(s);
    }
    let v: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < v.len() {
        let c = v[i];
        let l = c as u32;
        if (0x1100..=0x1112).contains(&l) && i + 1 < v.len() && (0x1161..=0x1175).contains(&(v[i + 1] as u32)) {
            let vi = v[i + 1] as u32 - 0x1161;
            let mut ti = 0;
            i += 2;
            if i < v.len() && (0x11A8..=0x11C2).contains(&(v[i] as u32)) {
                ti = v[i] as u32 - 0x11A7;
                i += 1;
            }
            out.push(char::from_u32(0xAC00 + ((l - 0x1100) * 21 + vi) * 28 + ti).unwrap_or(c));
            continue;
        }
        out.push(c);
        i += 1;
    }
    std::borrow::Cow::Owned(out)
}

/// 경로 s 가 어느 맨 위 경로(cands) 아래에 있는지: 가장 긴 것을 고르되, 대소문자까지 같은 것을 먼저 본다.
/// 경로의 경계도 맞아야 한다 ("/tmp/slow" 는 "/tmp/slowd" 의 맨 위가 아니다)
fn best_prefix<'a>(s: &str, cands: impl Iterator<Item = &'a str>) -> Option<usize> {
    let cands: Vec<&str> = cands.collect();
    let fits = |r: &str, exact: bool| {
        s.len() >= r.len()
            && s.is_char_boundary(r.len())
            && (if exact {
                &s[..r.len()] == r
            } else {
                s[..r.len()].eq_ignore_ascii_case(r)
            })
            && (s.len() == r.len() || r.ends_with(['\\', '/']) || s[r.len()..].starts_with(['\\', '/']))
    };
    for exact in [true, false] {
        if let Some((i, _)) = cands
            .iter()
            .enumerate()
            .filter(|(_, r)| fits(r, exact))
            .max_by_key(|(_, r)| r.len())
        {
            return Some(i);
        }
    }
    None
}

/// 항목의 종류. 알아내지 못하면 그 경로의 속성을 한 번 더 읽어 본다 (네트워크에서 잠깐 난 오류로 빠지지 않게). 그래도 안 되면 None
pub(crate) fn file_type(e: &std::fs::DirEntry) -> Option<std::fs::FileType> {
    e.file_type()
        .ok()
        .or_else(|| std::fs::symlink_metadata(e.path()).ok().map(|m| m.file_type()))
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// 느린 드라이브(네트워크·Google Drive)는 하루에 한 번만 다시 훑는다 ([색인 새로 만들기]를 누르면 바로).
/// 회사 NAS 같은 큰 공유 드라이브를 자주 훑으면 네트워크에 부담이 된다. 로컬은 찾기 창을 열 때마다(5분 넘게 묵었으면) 다시 훑는다
pub const SLOW_AGE: i64 = 24 * 3600;

/// 지금 쓰는 색인 (로컬 부분 + 느린 드라이브 부분). 로컬과 느린 드라이브를 따로 훑으므로, 끝난 쪽이 자기 부분만 바꿔 끼운다
static LATEST: std::sync::Mutex<Option<Arc<Index>>> = std::sync::Mutex::new(None);

/// 지금 쓰는 색인을 바꿔 끼우고, 저장하고, 화면에 보낸다. f 가 None 을 돌려주면 그대로 둔다
fn publish(cache: &Path, tx: &std::sync::mpsc::Sender<Arc<Index>>, f: impl FnOnce(Option<&Index>) -> Option<Index>) {
    let mut g = LATEST.lock().unwrap_or_else(|e| e.into_inner());
    let Some(ix) = f(g.as_deref()) else { return };
    if let Some(d) = cache.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = ix.save(cache);
    let ix = Arc::new(ix);
    *g = Some(ix.clone());
    let _ = tx.send(ix);
}

/// 뒤에서 색인을 만들어 보내 준다: 저장해 둔 것이 있으면 먼저 그것을(바로 쓸 수 있게), 이어서 새로 훑은 것을.
/// roots 는 (빠른 드라이브, 느린 드라이브). 로컬과 느린 드라이브는 서로 다른 작업으로 따로 훑는다
/// → 느린 드라이브를 오래 훑는 동안에도 로컬은 다시 훑어 새 파일이 바로 찾아진다.
/// prev = 지금 쓰고 있는 색인(있으면 저장해 둔 것은 읽지 않는다). force 면 느린 드라이브도 무조건 다시 훑는다.
/// busy·count = 로컬 작업, slow_busy·slow_count = 느린 드라이브 작업의 "만드는 중"과 찾은 파일 수
#[allow(clippy::too_many_arguments)]
pub fn spawn_build(
    roots: impl FnOnce() -> (Vec<PathBuf>, Vec<PathBuf>) + Send + 'static,
    cache: PathBuf,
    prev: Option<Arc<Index>>,
    force: bool,
    count: Arc<AtomicUsize>,
    busy: Arc<AtomicBool>,
    slow_count: Arc<AtomicUsize>,
    slow_busy: Arc<AtomicBool>,
    tx: std::sync::mpsc::Sender<Arc<Index>>,
    wake: impl Fn() + Send + Sync + 'static,
) {
    let local = !busy.swap(true, Ordering::SeqCst);
    if !local && !force && slow_busy.load(Ordering::SeqCst) {
        return; // 둘 다 이미 만드는 중
    }
    let wake = Arc::new(wake);
    std::thread::spawn(move || {
        let (fast, slow) = roots(); // 드라이브 목록을 묻는 일도 뒤에서 (드라이브가 잠들어 있으면 시간이 걸릴 수 있다)
        let tail_state = {
            let mut g = LATEST.lock().unwrap_or_else(|e| e.into_inner());
            if g.is_none() {
                *g = prev;
            }
            if g.is_none() {
                // 저장해 둔 색인은 로컬 드라이브 구성만 같으면 쓴다
                // (Windows 시작 직후 Google Drive 가 아직 안 붙었어도 버리지 않는다. 느린 드라이브 부분은 뒤에서 따로 맞춘다)
                if let Some(ix) = Index::load(&cache).filter(|ix| ix.head_roots() == fast.as_slice()) {
                    let ix = Arc::new(ix);
                    let _ = tx.send(ix.clone());
                    wake();
                    *g = Some(ix);
                }
            }
            g.as_ref()
                .and_then(|ix| ix.tail.map(|t| (ix.roots[t.roots as usize..].to_vec(), t.built)))
        };
        // 느린 드라이브를 다시 훑을 때: 눌러서 새로 만들 때, 훑어 둔 것이 없거나 드라이브 구성이 바뀌었을 때, 하루가 지났을 때
        let slow_due = !slow.is_empty() && (force || tail_state.is_none_or(|(r, built)| r != slow || now() - built >= SLOW_AGE));
        if slow_due && !slow_busy.swap(true, Ordering::SeqCst) {
            let (cache, tx, wake, slow_busy) = (cache.clone(), tx.clone(), wake.clone(), slow_busy.clone());
            std::thread::spawn(move || {
                let never = AtomicBool::new(false);
                slow_count.store(0, Ordering::Relaxed);
                if let Some(mut s) = Index::build(slow, &never, &slow_count) {
                    publish(&cache, &tx, |cur| {
                        // 열지 못한 폴더·일부 항목을 못 읽은 폴더는 전에 훑어 둔 것에서 채운다
                        // (드라이브가 통째로 끊겼으면 그 드라이브 전체를 그대로 둔다)
                        let old_tail = cur.and_then(|c| c.tail_index());
                        // 드라이브 맨 위를 아예 못 열었으면(VPN 이 꺼져 있는 등) 훑은 시각을 새로 매기지 않는다.
                        // 새로 매기면 다시 연결한 뒤에도 하루를 기다려야 다시 훑기 때문이다
                        if s.root_failed() {
                            s.built = old_tail.as_ref().map_or(0, |t| t.built);
                        }
                        if let Some(t) = &old_tail {
                            s.fill_from(t);
                        }
                        let head = match cur {
                            Some(c) => c.head_index(),
                            None => Index::build(vec![], &never, &AtomicUsize::new(0))?,
                        };
                        Some(head.append(s))
                    });
                }
                slow_busy.store(false, Ordering::SeqCst);
                wake();
            });
        }
        if local {
            let never = AtomicBool::new(false);
            count.store(0, Ordering::Relaxed);
            if let Some(a) = Index::build(fast, &never, &count) {
                // 느린 드라이브 부분은 지금 있는 것을 그대로 붙인다 (그쪽은 따로 훑어서 바꿔 끼운다)
                publish(&cache, &tx, |cur| {
                    Some(match cur.and_then(|c| c.tail_index()) {
                        Some(t) => a.append(t),
                        None => a,
                    })
                });
            }
            busy.store(false, Ordering::SeqCst);
        }
        wake();
    });
}

// ---------------------------------------------------------------- 검색어

/// 검색어 한 덩어리(띄어쓰기로 나눈 것 하나)와 그 변형들. 변형 중 하나라도 이름에 들어 있으면 맞는 것으로 본다
struct Term {
    /// 글자 그대로 찾는 변형들 (영문 대소문자는 가리지 않음). 소문자로 바꿔 둔 UTF-8
    plain: Vec<Vec<u8>>,
    /// 초성이 섞인 변형들: ㄱ~ㅎ 은 그 초성으로 시작하는 글자와도 맞는다
    cho: Vec<Vec<char>>,
}
struct Query {
    terms: Vec<Term>,
    /// * ? ; 가 들어 있으면 예전 방식(와일드카드)으로 맞춘다
    wild: Option<String>,
    /// 한영 오타 변형이 하나라도 들어 있는가
    has_variants: bool,
}

impl Query {
    /// loose 면 한영 오타 변형(xntla → 투심, ㅔㅇㄹ → pdf)도 함께 찾는다
    fn new(q: &str, loose: bool) -> Query {
        let q = q.trim();
        if q.contains(['*', '?', ';']) {
            return Query {
                terms: vec![],
                wild: Some(q.to_string()),
                has_variants: false,
            };
        }
        let mut has_variants = false;
        let terms = q
            .split_whitespace()
            .map(|t| {
                let mut vars: Vec<String> = vec![t.to_string()];
                // 한글로 치려다 영문으로 친 것: xntla → 투심 (온전한 글자들로 바뀔 때만)
                // 숫자·기호가 섞여 있어도 된다(vkdlf_1 → 파일_1). 바꾸고도 영문자나 낱자가 남으면 한글을 치려던 것이 아니다
                if loose && t.is_ascii() && t.chars().any(|c| c.is_ascii_alphabetic()) {
                    let h = eng_to_han(t);
                    let whole = h.chars().any(|c| ('가'..='힣').contains(&c))
                        && !h.chars().any(|c| c.is_ascii_alphabetic() || ('ㄱ'..='ㅣ').contains(&c));
                    if whole {
                        vars.push(h);
                    }
                }
                // 영문으로 치려다 한글로 친 것: ㅔㅇㄹ → pdf
                if loose && t.chars().any(is_hangul) {
                    let e = han_to_eng(t);
                    if e.is_ascii() && e != t {
                        vars.push(e);
                    }
                }
                has_variants |= vars.len() > 1;
                let (mut plain, mut cho) = (vec![], vec![]);
                for v in vars {
                    if v.chars().any(is_cho) {
                        cho.push(v.chars().map(|c| c.to_ascii_lowercase()).collect());
                    } else {
                        plain.push(v.to_ascii_lowercase().into_bytes());
                    }
                }
                Term { plain, cho }
            })
            .collect();
        Query {
            terms,
            wild: None,
            has_variants,
        }
    }
    fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.wild.as_ref().is_none_or(|w| w.is_empty())
    }
    /// buf 는 글자 단위로 볼 때 쓰는 임시 공간 (이름마다 새로 잡지 않으려고 받아 씀)
    fn matches(&self, name: &str, buf: &mut Vec<char>) -> bool {
        if let Some(w) = &self.wild {
            return crate::fsx::matches(name, w);
        }
        let mut decoded = false;
        self.terms.iter().all(|t| {
            if t.plain.iter().any(|p| contains_fold(name.as_bytes(), p)) {
                return true;
            }
            if t.cho.is_empty() {
                return false;
            }
            if !decoded {
                buf.clear();
                buf.extend(name.chars().map(|c| c.to_ascii_lowercase()));
                decoded = true;
            }
            t.cho.iter().any(|p| contains_cho(buf, p))
        })
    }
}

/// hay 안에 pat 이 들어 있는가. 영문 대소문자는 가리지 않는다 (pat 은 소문자로 바꿔 둔 것)
fn contains_fold(hay: &[u8], pat: &[u8]) -> bool {
    if pat.is_empty() {
        return true;
    }
    if hay.len() < pat.len() {
        return false;
    }
    let first = pat[0];
    'outer: for i in 0..=hay.len() - pat.len() {
        if hay[i].to_ascii_lowercase() != first {
            continue;
        }
        for k in 1..pat.len() {
            if hay[i + k].to_ascii_lowercase() != pat[k] {
                continue 'outer;
            }
        }
        return true;
    }
    false
}

/// 글자 단위로: pat 의 초성 낱자(ㄱ~ㅎ)는 그 초성으로 시작하는 글자와도 맞는다
fn contains_cho(hay: &[char], pat: &[char]) -> bool {
    if pat.is_empty() {
        return true;
    }
    if hay.len() < pat.len() {
        return false;
    }
    (0..=hay.len() - pat.len()).any(|i| {
        pat.iter()
            .enumerate()
            .all(|(k, &p)| hay[i + k] == p || (is_cho(p) && cho_of(hay[i + k]) == Some(p)))
    })
}

// ---------------------------------------------------------------- 한글

const CHO: [char; 19] = [
    'ㄱ', 'ㄲ', 'ㄴ', 'ㄷ', 'ㄸ', 'ㄹ', 'ㅁ', 'ㅂ', 'ㅃ', 'ㅅ', 'ㅆ', 'ㅇ', 'ㅈ', 'ㅉ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ',
];
const JUNG: [char; 21] = [
    'ㅏ', 'ㅐ', 'ㅑ', 'ㅒ', 'ㅓ', 'ㅔ', 'ㅕ', 'ㅖ', 'ㅗ', 'ㅘ', 'ㅙ', 'ㅚ', 'ㅛ', 'ㅜ', 'ㅝ', 'ㅞ', 'ㅟ', 'ㅠ', 'ㅡ', 'ㅢ', 'ㅣ',
];
/// 받침 (0번은 받침 없음)
const JONG: [char; 28] = [
    '\0', 'ㄱ', 'ㄲ', 'ㄳ', 'ㄴ', 'ㄵ', 'ㄶ', 'ㄷ', 'ㄹ', 'ㄺ', 'ㄻ', 'ㄼ', 'ㄽ', 'ㄾ', 'ㄿ', 'ㅀ', 'ㅁ', 'ㅂ', 'ㅄ', 'ㅅ', 'ㅆ',
    'ㅇ', 'ㅈ', 'ㅊ', 'ㅋ', 'ㅌ', 'ㅍ', 'ㅎ',
];
/// 두 낱자가 합쳐진 것: (합친 것, 앞, 뒤)
const PAIRS: [(char, char, char); 18] = [
    ('ㅘ', 'ㅗ', 'ㅏ'),
    ('ㅙ', 'ㅗ', 'ㅐ'),
    ('ㅚ', 'ㅗ', 'ㅣ'),
    ('ㅝ', 'ㅜ', 'ㅓ'),
    ('ㅞ', 'ㅜ', 'ㅔ'),
    ('ㅟ', 'ㅜ', 'ㅣ'),
    ('ㅢ', 'ㅡ', 'ㅣ'),
    ('ㄳ', 'ㄱ', 'ㅅ'),
    ('ㄵ', 'ㄴ', 'ㅈ'),
    ('ㄶ', 'ㄴ', 'ㅎ'),
    ('ㄺ', 'ㄹ', 'ㄱ'),
    ('ㄻ', 'ㄹ', 'ㅁ'),
    ('ㄼ', 'ㄹ', 'ㅂ'),
    ('ㄽ', 'ㄹ', 'ㅅ'),
    ('ㄾ', 'ㄹ', 'ㅌ'),
    ('ㄿ', 'ㄹ', 'ㅍ'),
    ('ㅀ', 'ㄹ', 'ㅎ'),
    ('ㅄ', 'ㅂ', 'ㅅ'),
];
/// 두벌식 자판: (영문 글쇠, 한글 낱자)
const KEYS: [(char, char); 33] = [
    ('q', 'ㅂ'),
    ('w', 'ㅈ'),
    ('e', 'ㄷ'),
    ('r', 'ㄱ'),
    ('t', 'ㅅ'),
    ('y', 'ㅛ'),
    ('u', 'ㅕ'),
    ('i', 'ㅑ'),
    ('o', 'ㅐ'),
    ('p', 'ㅔ'),
    ('a', 'ㅁ'),
    ('s', 'ㄴ'),
    ('d', 'ㅇ'),
    ('f', 'ㄹ'),
    ('g', 'ㅎ'),
    ('h', 'ㅗ'),
    ('j', 'ㅓ'),
    ('k', 'ㅏ'),
    ('l', 'ㅣ'),
    ('z', 'ㅋ'),
    ('x', 'ㅌ'),
    ('c', 'ㅊ'),
    ('v', 'ㅍ'),
    ('b', 'ㅠ'),
    ('n', 'ㅜ'),
    ('m', 'ㅡ'),
    ('Q', 'ㅃ'),
    ('W', 'ㅉ'),
    ('E', 'ㄸ'),
    ('R', 'ㄲ'),
    ('T', 'ㅆ'),
    ('O', 'ㅒ'),
    ('P', 'ㅖ'),
];

/// 초성 낱자(ㄱ~ㅎ)인가
pub(crate) fn is_cho(c: char) -> bool {
    ('ㄱ'..='ㅎ').contains(&c)
}
fn is_hangul(c: char) -> bool {
    ('가'..='힣').contains(&c) || ('ㄱ'..='ㅣ').contains(&c)
}
/// 한글 글자의 초성 (한글 글자가 아니면 None)
pub(crate) fn cho_of(c: char) -> Option<char> {
    ('가'..='힣').contains(&c).then(|| CHO[(c as u32 - 0xAC00) as usize / 588])
}
fn pair(a: char, b: char) -> Option<char> {
    PAIRS.iter().find(|p| p.1 == a && p.2 == b).map(|p| p.0)
}
fn unpair(c: char) -> Option<(char, char)> {
    PAIRS.iter().find(|p| p.0 == c).map(|p| (p.1, p.2))
}

/// 영문 글쇠로 친 것을 한글로 (두벌식). xntla → 투심. 한글 글쇠가 아닌 글자는 그대로 둔다
pub fn eng_to_han(s: &str) -> String {
    let jamo: Vec<char> = s
        .chars()
        .map(|c| {
            KEYS.iter()
                .find(|k| k.0 == c)
                .or_else(|| KEYS.iter().find(|k| k.0 == c.to_ascii_lowercase()))
                .map_or(c, |k| k.1)
        })
        .collect();
    compose(&jamo)
}

/// 낱자들을 글자로 모은다 (초성 + 중성 + 받침). 뒤에 모음이 오면 받침은 다음 글자의 초성으로 넘어간다
fn compose(jamo: &[char]) -> String {
    let mut out = String::new();
    let (mut cho, mut jung, mut jong): (Option<char>, Option<char>, Option<char>) = (None, None, None);
    fn flush(out: &mut String, cho: &mut Option<char>, jung: &mut Option<char>, jong: &mut Option<char>) {
        match (cho.take(), jung.take(), jong.take()) {
            (Some(c), Some(v), j) => {
                let (ci, vi) = (
                    CHO.iter().position(|x| *x == c).unwrap_or(0),
                    JUNG.iter().position(|x| *x == v).unwrap_or(0),
                );
                let ji = j.and_then(|j| JONG.iter().position(|x| *x == j)).unwrap_or(0);
                out.extend(char::from_u32(0xAC00 + (ci * 588 + vi * 28 + ji) as u32));
            }
            (c, v, _) => {
                out.extend(c);
                out.extend(v);
            }
        }
    }
    for &j in jamo {
        let vowel = JUNG.contains(&j);
        let cons = CHO.contains(&j);
        if vowel {
            if let (Some(_), Some(v), None) = (cho, jung, jong) {
                // 겹모음이 되면 합치고, 안 되면 새 글자
                match pair(v, j) {
                    Some(p) => jung = Some(p),
                    None => {
                        flush(&mut out, &mut cho, &mut jung, &mut jong);
                        jung = Some(j);
                    }
                }
            } else if cho.is_some() && jung.is_none() {
                jung = Some(j);
            } else if let Some(t) = jong {
                // 받침이 다음 글자의 초성으로 넘어감 (겹받침이면 뒤쪽 것만)
                let (keep, next) = match unpair(t) {
                    Some((a, b)) => (Some(a), b),
                    None => (None, t),
                };
                jong = keep;
                flush(&mut out, &mut cho, &mut jung, &mut jong);
                cho = Some(next);
                jung = Some(j);
            } else {
                // 앞에 초성이 없는 모음
                match jung.and_then(|v| pair(v, j)) {
                    Some(p) if cho.is_none() => jung = Some(p),
                    _ => {
                        flush(&mut out, &mut cho, &mut jung, &mut jong);
                        jung = Some(j);
                    }
                }
            }
        } else if cons {
            match (cho, jung, jong) {
                (Some(_), Some(_), None) if JONG.contains(&j) => jong = Some(j),
                (Some(_), Some(_), Some(t)) => match pair(t, j) {
                    Some(p) if JONG.contains(&p) => jong = Some(p),
                    _ => {
                        flush(&mut out, &mut cho, &mut jung, &mut jong);
                        cho = Some(j);
                    }
                },
                _ => {
                    flush(&mut out, &mut cho, &mut jung, &mut jong);
                    cho = Some(j);
                }
            }
        } else {
            flush(&mut out, &mut cho, &mut jung, &mut jong);
            out.push(j);
        }
    }
    flush(&mut out, &mut cho, &mut jung, &mut jong);
    out
}

/// 한글로 친 것을 영문 글쇠로 (두벌식). ㅔㅇㄹ → pdf, 투심 → xntla
pub fn han_to_eng(s: &str) -> String {
    let mut out = String::new();
    let mut key = |out: &mut String, j: char| {
        let parts = match unpair(j) {
            Some((a, b)) => vec![a, b],
            None => vec![j],
        };
        for p in parts {
            out.push(KEYS.iter().find(|k| k.1 == p).map_or(p, |k| k.0));
        }
    };
    for c in s.chars() {
        if ('가'..='힣').contains(&c) {
            let n = (c as u32 - 0xAC00) as usize;
            key(&mut out, CHO[n / 588]);
            key(&mut out, JUNG[n % 588 / 28]);
            if n % 28 != 0 {
                key(&mut out, JONG[n % 28]);
            }
        } else if ('ㄱ'..='ㅣ').contains(&c) {
            key(&mut out, c);
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hangul_keys() {
        assert_eq!(eng_to_han("xntla"), "투심");
        assert_eq!(eng_to_han("xnwktlaqhrhtj"), "투자심보고서");
        assert_eq!(eng_to_han("dksgo"), "안해");
        assert_eq!(eng_to_han("rkqt"), "값");
        assert_eq!(eng_to_han("rkqtdl"), "값이");
        assert_eq!(eng_to_han("dhk"), "와");
        assert_eq!(eng_to_han("Rhc"), "꽃");
        assert_eq!(han_to_eng("ㅔㅇㄹ"), "pdf");
        assert_eq!(han_to_eng("투심"), "xntla");
        assert_eq!(han_to_eng("값"), "rkqt");
        assert_eq!(cho_of('투'), Some('ㅌ'));
        assert_eq!(cho_of('a'), None);
        assert_eq!(nfc_hangul("\u{1110}\u{116E}\u{1109}\u{1175}\u{11B7}.docx"), "투심.docx");
        assert_eq!(nfc_hangul("abc 투심"), "abc 투심");
    }

    #[test]
    fn query_matching() {
        let hit = |q: &str, name: &str| Query::new(q, true).matches(name, &mut vec![]);
        assert!(
            !Query::new("go", false).matches("해외출장.docx", &mut vec![]),
            "오타 변형은 따로 켤 때만"
        );
        assert!(Query::new("go", true).matches("해외출장.docx", &mut vec![]));
        assert!(hit("투심", "2026 투심보고서_v2.docx"));
        assert!(hit("ㅌㅅㅂㄱㅅ", "2026 투심보고서_v2.docx"), "초성");
        assert!(hit("ㅌㅅ보고", "투심보고서.docx"), "초성과 글자를 섞어도");
        assert!(!hit("ㅌㅅㅂㄱㅅ", "투자보고서.docx"));
        assert!(hit("xntla", "투심보고서.docx"), "한글을 영문 글쇠로 친 것");
        // 도움말과 다운로드 페이지에 적은 예
        for q in ["ㅇㅎㄱㅎㅅ", "ㅇㅎ계획", "여행 계획서", "dugod"] {
            assert!(hit(q, "여행계획서.hwp"), "{q}");
        }
        assert!(hit("vkdlf_1", "파일_1.txt"), "숫자·기호가 섞여 있어도");
        assert!(
            !hit("report", "ㄱ데ㅐㄱㅅ.txt"),
            "온전한 글자로 바뀌지 않으면 한글 오타로 보지 않는다"
        );
        assert!(hit("ㅔㅇㄹ", "report.PDF"), "영문을 한글 글쇠로 친 것");
        assert!(
            hit("REPORT", "report.pdf") && hit("report", "Report.PDF"),
            "영문 대소문자는 가리지 않음"
        );
        assert!(
            hit("투심 docx", "투심보고서.docx") && !hit("투심 pdf", "투심보고서.docx"),
            "띄어 쓴 단어는 모두 들어 있어야"
        );
        assert!(
            hit("*.pdf;*.docx", "a.docx") && !hit("*.pdf", "a.docx"),
            "와일드카드는 예전 방식"
        );
        assert!(Query::new("   ", true).is_empty());
    }

    #[test]
    fn build_search_save_load() {
        let d = std::env::temp_dir().join(format!("ndir_ix_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("딜/투심")).unwrap();
        std::fs::create_dir_all(d.join("기타")).unwrap();
        for p in [
            "딜/투심/투심보고서_v1.docx",
            "딜/투심/투심보고서_v2.docx",
            "딜/메모.txt",
            "기타/투심 요약.pdf",
            "report.PDF",
            "딜/투심/~$심보고서_v2.docx",
            "딜/.숨김 투심.txt",
        ] {
            std::fs::write(d.join(p), "x").unwrap();
        }
        // Windows 에서는 이름이 아니라 숨김 속성으로 가린다
        #[cfg(windows)]
        {
            let st = std::process::Command::new("attrib")
                .arg("+h")
                .arg(d.join("딜/.숨김 투심.txt"))
                .status()
                .unwrap();
            assert!(st.success());
        }
        let never = AtomicBool::new(false);
        let count = AtomicUsize::new(0);
        let ix = Index::build(vec![d.clone()], &never, &count).unwrap();
        assert_eq!((ix.files(), count.load(Ordering::Relaxed)), (5, 5));
        let names = |ix: &Index, q: &str, scope: Option<&Path>| {
            let (v, total) = ix.search(q, scope, 100, &never);
            assert_eq!(v.len(), total);
            assert!(
                v.iter().all(|(p, when)| p.is_file() && *when > 0),
                "실제 경로와 수정 시각이 나온다"
            );
            let mut n: Vec<String> = v
                .iter()
                .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            n.sort();
            n
        };
        assert_eq!(names(&ix, "투심", None).len(), 3);
        assert_eq!(names(&ix, "ㅌㅅㅂㄱㅅ", None).len(), 2);
        assert_eq!(names(&ix, "xntla", Some(&d.join("딜"))).len(), 2, "폴더 안에서만");
        assert_eq!(names(&ix, "투심", Some(&d.join("기타"))), vec!["투심 요약.pdf"]);
        assert_eq!(names(&ix, "ㅔㅇㄹ", None), vec!["report.PDF", "투심 요약.pdf"]);
        assert_eq!(
            names(&ix, "report", None),
            vec!["report.PDF"],
            "글자 그대로 맞는 것이 있으면 오타 변형은 쓰지 않음"
        );
        assert!(names(&ix, "투심", Some(&d.join("없는 폴더"))).is_empty());
        assert_eq!(ix.search("투심", None, 2, &never).0.len(), 2, "한도까지만");
        assert_eq!(ix.search("투심", None, 2, &never).1, 3, "맞는 전체 수는 따로 알려 줌");
        assert!(
            ix.has_dir(&d.join("딜/투심")) && !ix.has_dir(&d.join("딜/새 폴더")),
            "색인에 없는 폴더는 따로 알 수 있다"
        );
        assert_eq!(ix.root_of(&d.join("딜/메모.txt")), d);
        // 느린 드라이브 부분을 붙이고 떼어도 같다. 붙인 부분에서도 찾고, 범위 지정도 맞다
        let slow = d.join("기타");
        let local = Index::build(vec![d.join("딜")], &never, &count).unwrap();
        let tail = Index::build(vec![slow.clone()], &never, &count).unwrap();
        let joined = local.clone().append(tail);
        assert_eq!(joined.files(), 4);
        assert_eq!(names(&joined, "투심", None).len(), 3);
        assert_eq!(names(&joined, "투심", Some(&slow)), vec!["투심 요약.pdf"]);
        assert_eq!(names(&joined, "ㅔㅇㄹ", None), vec!["투심 요약.pdf"]);
        let back = joined.tail_index().unwrap();
        assert_eq!((back.files(), back.roots.clone()), (1, vec![slow.clone()]));
        assert_eq!(names(&back, "투심", None), vec!["투심 요약.pdf"]);
        let f2 = d.join("ix2.bin");
        joined.save(&f2).unwrap();
        let re = Index::load(&f2).unwrap();
        assert!(re.tail_built().is_some());
        assert_eq!(names(&re, "투심", Some(&slow)), vec!["투심 요약.pdf"]);
        assert_eq!(re.tail_index().unwrap().files(), 1);
        // 앞부분(로컬)만 떼어 내기: 로컬 드라이브 구성 비교와 느린 드라이브 부분 바꿔 끼우기에 쓴다
        let head = re.head_index();
        assert_eq!(
            (head.files(), head.roots.clone(), head.tail_built()),
            (3, vec![d.join("딜")], None)
        );
        assert_eq!(re.head_roots(), &[d.join("딜")][..]);
        assert!(re.has_dir(&slow) && re.has_dir(&d.join("딜/투심")) && !re.has_dir(&d.join("딜/없는 폴더")));
        let swapped = head.append(Index::build(vec![slow.clone()], &never, &count).unwrap());
        assert_eq!(names(&swapped, "투심", None).len(), 3);
        // 저장했다 읽어도 같다. 잘린 파일은 받지 않는다
        let f = d.join("ix.bin");
        ix.save(&f).unwrap();
        let back = Index::load(&f).unwrap();
        assert_eq!(
            (back.files(), back.roots.clone(), back.built),
            (5, ix.roots.clone(), ix.built)
        );
        assert_eq!(names(&back, "투심", None), names(&ix, "투심", None));
        let bytes = std::fs::read(&f).unwrap();
        std::fs::write(&f, &bytes[..bytes.len() - 7]).unwrap();
        assert!(Index::load(&f).is_none());
        assert!(skip_dir("Windows", 0) && skip_dir("$Recycle.Bin", 0) && skip_dir("AppData", 2));
        assert!(!skip_dir("Windows", 1) && !skip_dir("AppData", 3) && !skip_dir("Users", 0));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 이름만 모아 정렬 (지운 파일을 이전 색인에서 이어 붙인 경우도 보므로 실제로 있는지는 따지지 않는다)
    fn plain_names(ix: &Index, q: &str, scope: Option<&Path>) -> Vec<String> {
        let never = AtomicBool::new(false);
        let mut n: Vec<String> = ix
            .search(q, scope, 100, &never)
            .0
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        n.sort();
        n
    }

    #[test]
    fn fill_from_old_index() {
        let d = std::env::temp_dir().join(format!("ndir_fill_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for p in ["나스/끊김/하위", "나스/일부", "나스/정상"] {
            std::fs::create_dir_all(d.join(p)).unwrap();
        }
        for p in [
            "나스/끊김/투심_a.pdf",
            "나스/끊김/하위/투심_b.pdf",
            "나스/일부/투심_c.pdf",
            "나스/일부/투심_d.pdf",
            "나스/정상/투심_e.pdf",
        ] {
            std::fs::write(d.join(p), "x").unwrap();
        }
        let (never, count) = (AtomicBool::new(false), AtomicUsize::new(0));
        let root = d.join("나스");
        let old = Index::build(vec![root.clone()], &never, &count).unwrap();
        assert_eq!(plain_names(&old, "투심", None).len(), 5);
        // 다시 훑을 때 "끊김" 폴더는 아예 못 열고, "일부" 폴더는 투심_d 를 못 읽었다고 치자
        std::fs::remove_dir_all(d.join("나스/끊김/하위")).unwrap();
        std::fs::remove_file(d.join("나스/끊김/투심_a.pdf")).unwrap();
        std::fs::remove_file(d.join("나스/일부/투심_d.pdf")).unwrap();
        std::fs::write(d.join("나스/정상/투심_f.pdf"), "x").unwrap();
        let mut new = Index::build(vec![root.clone()], &never, &count).unwrap();
        assert!(new.incomplete.is_empty());
        assert_eq!(plain_names(&new, "투심", None).len(), 3);
        new.incomplete = vec![
            (new.dir_id(&d.join("나스/끊김")).unwrap(), true),
            (new.dir_id(&d.join("나스/일부")).unwrap(), false),
        ];
        new.fill_from(&old);
        assert_eq!(
            plain_names(&new, "투심", None),
            vec![
                "투심_a.pdf",
                "투심_b.pdf",
                "투심_c.pdf",
                "투심_d.pdf",
                "투심_e.pdf",
                "투심_f.pdf"
            ],
            "못 읽은 부분은 이전 것으로 채우고, 이번에 읽은 것은 두 번 넣지 않는다"
        );
        assert_eq!(plain_names(&new, "투심", Some(&d.join("나스/끊김/하위"))), vec!["투심_b.pdf"]);
        // 드라이브(맨 위)를 통째로 못 열었으면 그 아래 전체를 그대로 둔다
        let empty = d.join("빈곳");
        std::fs::create_dir_all(&empty).unwrap();
        let mut gone = Index::build(vec![empty.clone()], &never, &count).unwrap();
        gone.incomplete = vec![(0, true)];
        let mut old_e = old.clone();
        old_e.roots = vec![empty.clone()];
        old_e.dirs[0].off = old_e.arena.len() as u32;
        let es = empty.to_string_lossy().into_owned();
        old_e.dirs[0].len = es.len() as u16;
        old_e.arena.extend_from_slice(es.as_bytes());
        assert!(gone.root_failed() && !new.root_failed());
        gone.fill_from(&old_e);
        assert_eq!(plain_names(&gone, "투심", None).len(), 5);
        // 저장했다 읽어도 읽지 못한 항목 수가 남는다
        gone.skipped = 7;
        let f = d.join("ix.bin");
        gone.save(&f).unwrap();
        let back = Index::load(&f).unwrap();
        assert_eq!((back.skipped, back.files()), (7, 5));
        // 실제로 열 수 없는 폴더 (관리자 권한이면 열리므로 그때는 건너뜀)
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let lock = d.join("나스/잠김");
            std::fs::create_dir_all(&lock).unwrap();
            std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o000)).unwrap();
            if std::fs::read_dir(&lock).is_err() {
                let ix = Index::build(vec![root.clone()], &never, &count).unwrap();
                let id = ix.dir_id(&lock).unwrap();
                assert!(ix.incomplete.contains(&(id, true)) && ix.failed == 1);
            }
            std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn case_sensitive_folders() {
        let d = std::env::temp_dir().join(format!("ndir_case_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Report")).unwrap();
        std::fs::write(d.join("Report/큰 투심.pdf"), "x").unwrap();
        let _ = std::fs::create_dir_all(d.join("report"));
        let _ = std::fs::write(d.join("report/작은 투심.pdf"), "x");
        let (never, count) = (AtomicBool::new(false), AtomicUsize::new(0));
        let ix = Index::build(vec![d.clone()], &never, &count).unwrap();
        // 대소문자를 구분하는 볼륨(리눅스, 대소문자 구분 APFS)에서만 두 폴더가 따로 생긴다
        let both = std::fs::read_dir(&d).unwrap().count() == 2;
        // 시험 환경에서 대소문자 구분 볼륨을 일부러 붙여 돌릴 때는 반드시 두 폴더가 따로 있어야 한다
        if std::env::var_os("NDIR_EXPECT_CASE_SENSITIVE").is_some() {
            assert!(both, "대소문자를 구분하는 볼륨이어야 한다");
        }
        if both {
            assert_eq!(plain_names(&ix, "투심", Some(&d.join("Report"))), vec!["큰 투심.pdf"]);
            assert_eq!(plain_names(&ix, "투심", Some(&d.join("report"))), vec!["작은 투심.pdf"]);
            assert_ne!(ix.dir_id(&d.join("Report")), ix.dir_id(&d.join("report")));
        } else {
            // 대소문자를 구분하지 않는 볼륨: 대소문자가 달라도 같은 폴더로 찾는다
            assert_eq!(ix.dir_id(&d.join("Report")), ix.dir_id(&d.join("REPORT")));
            assert_eq!(plain_names(&ix, "투심", Some(&d.join("REPORT"))).len(), 2);
        }
        // 맨 위 경로는 경로의 경계까지 맞아야 한다
        assert_eq!(best_prefix("/tmp/slowd/a", ["/tmp/slow", "/tmp"].into_iter()), Some(1));
        assert_eq!(best_prefix("/Data/x", ["/data", "/Data"].into_iter()), Some(1));
        assert_eq!(best_prefix("C:\\Users", ["c:\\"].into_iter()), Some(0));
        let _ = std::fs::remove_dir_all(&d);
    }
}
