//! 드라이브(USB 메모리, 외장 디스크, 연결한 네트워크 드라이브)가 생기거나 빠지는 것을 알아내 화면에 반영한다
use super::*;

/// 드라이브 → 안에 든 디스크의 번호. 0 = 빈 카드 슬롯처럼 디스크가 없음
type Now = std::collections::BTreeMap<PathBuf, u32>;

#[derive(Default, PartialEq, Debug)]
pub(crate) struct Change {
    gone: Vec<PathBuf>,
    came: Vec<PathBuf>,
}

/// N-dir 가 복사·이동·삭제를 하는 중인가. 그동안은 USB 에 말을 걸지 않는다: 느린 USB 메모리는 쓰는 중에
/// 목록을 읽거나 디스크를 확인하면 더 느려질 수 있다. 끝나면 받는 폴더를 다시 읽으므로(ops_done) 놓치는 것은 없다
static BUSY: AtomicBool = AtomicBool::new(false);
pub(crate) fn set_busy(on: bool) {
    BUSY.store(on, Ordering::Relaxed);
}
/// running 에 잡히지 않고 곧바로 하는 삭제용: 이것이 살아 있는 동안도 작업 중으로 친다
#[cfg(windows)]
pub(crate) struct Quiet(());
#[cfg(windows)]
impl Quiet {
    pub(crate) fn new() -> Self {
        QUIET.fetch_add(1, Ordering::Relaxed);
        Quiet(())
    }
}
#[cfg(windows)]
impl Drop for Quiet {
    fn drop(&mut self) {
        QUIET.fetch_sub(1, Ordering::Relaxed);
    }
}
static QUIET: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub(crate) fn busy() -> bool {
    BUSY.load(Ordering::Relaxed) || QUIET.load(Ordering::Relaxed) > 0
}

/// 작업 중에는 디스크에 묻지 않고 드라이브 글자만 본다(빠진 것은 그래도 안다). 그때 번호는 old 의 것을 쓴다
#[cfg(windows)]
fn now(old: &Now) -> Now {
    let ask = !busy();
    win::drive_marks(|p| if ask { None } else { old.get(p).copied() })
        .into_iter()
        .collect()
}
#[cfg(not(windows))]
fn now(_old: &Now) -> Now {
    ["/Volumes", "/mnt", "/media"]
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten().map(|e| (e.path(), 1)))
        .collect()
}
/// 달라진 것이 있으면 무엇이 빠지고 생겼는지. 같은 글자에 다른 디스크를 꽂았으면 양쪽에 다 들어간다
fn diff(old: &Now, new: &Now) -> Option<Change> {
    let only = |a: &Now, b: &Now| {
        a.iter()
            .filter(|(p, n)| **n != 0 && b.get(*p) != Some(n))
            .map(|(p, _)| p.clone())
            .collect()
    };
    (old != new).then(|| Change {
        gone: only(old, new),
        came: only(new, old),
    })
}

/// 뺐다 꽂을 수 있는 드라이브의 폴더인가. 이런 폴더를 감시기로 지켜보면 폴더를 계속 열어 두게 되어
/// Windows 의 '안전하게 제거'가 사용 중이라며 거절된다. 그래서 poll_dirs 로 살핀다
#[cfg(windows)]
pub(crate) fn polled(p: &Path) -> bool {
    win::is_removable(p)
}
#[cfg(not(windows))]
pub(crate) fn polled(_p: &Path) -> bool {
    // 시험용
    std::env::var_os("NDIR_SCRIPT").is_some() && std::env::var_os("NDIR_POLL").is_some()
}
/// 폴더 안의 이름·크기·수정 시각을 뭉친 값. 읽을 수 없으면 None
/// (폴더 자신의 수정 시각은 USB 에 흔한 FAT·exFAT 에서 바뀌지 않으므로 쓰지 않는다)
fn mark(dir: &Path) -> Option<u64> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        e.file_name().hash(&mut h);
        if let Ok(m) = e.metadata() {
            (m.len(), m.modified().ok()).hash(&mut h);
        }
    }
    Some(h.finish())
}
/// dirs 의 폴더를 2초마다(읽는 데 오래 걸리면 그 10배 간격으로) 살펴, 달라지면 바뀐 폴더로 알린다
pub(crate) fn poll_dirs(
    dirs: Arc<std::sync::Mutex<std::collections::HashSet<PathBuf>>>,
    tx: std::sync::mpsc::Sender<PathBuf>,
    wake: impl Fn() + Send + 'static,
) {
    std::thread::spawn(move || {
        let mut old: HashMap<PathBuf, u64> = HashMap::new();
        loop {
            let mut spent = std::time::Duration::ZERO;
            let v = dirs.lock().map(|d| d.clone()).unwrap_or_default();
            old.retain(|p, _| v.contains(p));
            for p in v {
                // 하던 작업이 끝날 때까지 쉰다
                while busy() {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
                let t = std::time::Instant::now();
                let m = mark(&p);
                spent += t.elapsed();
                let Some(m) = m else { continue };
                // 처음 보는 폴더도 한 번 알린다: 목록을 읽은 뒤 여기서 처음 볼 때까지 바뀐 것을 놓치지 않게
                if old.insert(p.clone(), m) != Some(m) {
                    if tx.send(p).is_err() {
                        return;
                    }
                    wake();
                }
            }
            std::thread::sleep((spent * 10).max(std::time::Duration::from_secs(2)));
        }
    });
}

impl App {
    /// 1초마다 드라이브 목록을 다른 스레드에서 살피고, 달라졌으면 내 PC·폴더 트리·그 드라이브를 연 탭을 고친다
    pub(crate) fn drives_changed(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.drive_rx else {
            let (tx, rx) = std::sync::mpsc::channel();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let mut old = now(&Now::new());
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let new = now(&old);
                    if let Some(d) = diff(&old, &new) {
                        if tx.send(d).is_err() {
                            return;
                        }
                        c.request_repaint();
                    }
                    old = new;
                }
            });
            self.drive_rx = Some(rx);
            return;
        };
        for c in rx.try_iter().collect::<Vec<_>>() {
            self.apply_drives(ctx, &c);
        }
    }
    fn apply_drives(&mut self, ctx: &egui::Context, c: &Change) {
        let on = |v: &[PathBuf], p: &Path| v.iter().any(|d| p.starts_with(d));
        // 트리: 빠진 드라이브에서 읽어 둔 것은 버리고, 드라이브 목록은 새로 읽힐 때까지 지금 것을 보여 준다
        // (Mac 은 드라이브가 /Volumes 안에 보이므로 그 폴더도 다시 읽는다)
        let up = |p: &PathBuf| c.gone.iter().chain(&c.came).any(|d| d.parent() == Some(p));
        self.tree_kids.retain(|p, _| !on(&c.gone, p) && !on(&c.came, p) && !up(p));
        self.tree_wait.retain(|p| !on(&c.gone, p) && !on(&c.came, p));
        self.tree_read(ctx, PathBuf::from(fsx::PC));
        if self.tools.usage.is_some() || self.tools.dups.is_some() {
            self.tools.read_drives(ctx);
        }
        let mut go = vec![];
        for (id, pp) in self.panes.iter_mut() {
            let cur = pp.cur.min(pp.tabs.len() - 1);
            for (i, t) in pp.tabs.iter_mut().enumerate() {
                if on(&c.gone, &t.path) {
                    // 자리는 그대로 두고 목록만 비운다: 절전에서 깨어나거나 다시 꽂으면 보던 폴더가 그대로 나오게
                    // 다른 드라이브의 폴더를 여는 중이었으면 그대로 열리게 둔다
                    let leaving = t.pending.as_ref().is_some_and(|x| !on(&c.gone, &x.0));
                    if !leaving {
                        t.seq += 1;
                        t.pending = None;
                    }
                    t.entries.clear();
                    t.shown.clear();
                    t.sel.clear();
                    t.dsized.clear();
                    (t.anchor, t.cursor, t.want) = (None, None, None);
                    t.unread = 0;
                    t.real = false;
                    t.loaded = i == cur;
                    if i == cur && !leaving {
                        let why = "드라이브 연결 끊김, 다시 꽂으면 표시";
                        pp.err = Some((t.path.clone(), why.into()));
                    }
                }
                if on(&c.came, &t.path) || t.path == Path::new(fsx::PC) {
                    if i == cur {
                        // 드라이브 목록이 바뀌었다고 다른 폴더를 여는 중이던 것을 취소하지 않는다
                        if t.pending.as_ref().is_none_or(|x| x.0 == t.path) {
                            go.push((*id, t.path.clone()));
                        }
                    } else {
                        t.loaded = false;
                    }
                }
            }
        }
        for (id, p) in go {
            self.nav(ctx, id, p, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drive_changes() {
        let m = |v: &[(&str, u32)]| -> Now { v.iter().map(|x| (PathBuf::from(x.0), x.1)).collect() };
        let c = |gone: &[&str], came: &[&str]| {
            let f = |v: &[&str]| v.iter().map(PathBuf::from).collect();
            Some(Change {
                gone: f(gone),
                came: f(came),
            })
        };
        let base = m(&[("C:", 1)]);
        assert_eq!(diff(&base, &base), None);
        assert_eq!(diff(&base, &m(&[("C:", 1), ("D:", 7)])), c(&[], &["D:"]));
        assert_eq!(diff(&m(&[("C:", 1), ("D:", 7)]), &base), c(&["D:"], &[]));
        // 다른 USB 로 바꿔 꽂음 / 빈 카드 슬롯이 생김 / 슬롯에 카드를 넣음
        assert_eq!(diff(&m(&[("D:", 7)]), &m(&[("D:", 8)])), c(&["D:"], &["D:"]));
        assert_eq!(diff(&base, &m(&[("C:", 1), ("E:", 0)])), c(&[], &[]));
        assert_eq!(diff(&m(&[("E:", 0)]), &m(&[("E:", 5)])), c(&[], &["E:"]));
    }
    #[test]
    fn folder_mark_changes() {
        let d = walk::temp("mark");
        std::fs::write(d.join("a"), "1").unwrap();
        let m = mark(&d);
        assert!(m.is_some() && m == mark(&d));
        std::fs::write(d.join("a"), "22").unwrap();
        let n = mark(&d);
        assert_ne!(m, n);
        std::fs::rename(d.join("a"), d.join("b")).unwrap();
        assert_ne!(n, mark(&d));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(mark(&d), None);
    }
    #[cfg(windows)]
    #[test]
    fn finds_system_drive() {
        let c = std::env::var("SystemDrive").unwrap() + "\\";
        let old = now(&Now::new());
        assert!(old.get(Path::new(&c)).is_some_and(|n| *n != 0));
        // 쓰지 않는 글자에 폴더를 드라이브로 붙였다 떼어, 생기고 빠진 것을 알아보는지
        let d = (b'E'..=b'Z')
            .map(|x| format!("{}:", x as char))
            .find(|x| !old.contains_key(Path::new(&format!("{x}\\"))))
            .unwrap();
        let subst = |a: &str| assert!(std::process::Command::new("subst").args([&d, a]).status().unwrap().success());
        let root = vec![PathBuf::from(format!("{d}\\"))];
        subst(&std::env::temp_dir().to_string_lossy());
        let new = now(&old);
        subst("/D");
        assert_eq!(diff(&old, &new).map(|c| c.came), Some(root.clone()));
        assert_eq!(diff(&new, &now(&new)).map(|c| c.gone), Some(root));
    }
}
