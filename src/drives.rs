//! 드라이브(USB 메모리, 외장 디스크, 연결한 네트워크 드라이브)가 생기거나 빠지는 것을 알아내 화면에 반영한다
use super::*;

/// 드라이브 → 안에 든 디스크의 번호. 0 = 빈 카드 슬롯처럼 디스크가 없음
type Now = std::collections::BTreeMap<PathBuf, u32>;

#[derive(Default, PartialEq, Debug)]
pub(crate) struct Change {
    gone: Vec<PathBuf>,
    came: Vec<PathBuf>,
}

#[cfg(windows)]
fn now() -> Now {
    win::drive_marks().into_iter().collect()
}
#[cfg(not(windows))]
fn now() -> Now {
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

impl App {
    /// 1초마다 드라이브 목록을 다른 스레드에서 살피고, 달라졌으면 내 PC·폴더 트리·그 드라이브를 연 탭을 고친다
    pub(crate) fn drives_changed(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.drive_rx else {
            let (tx, rx) = std::sync::mpsc::channel();
            let c = ctx.clone();
            std::thread::spawn(move || {
                let mut old = now();
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(1));
                    let new = now();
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
                    t.seq += 1;
                    t.pending = None;
                    t.entries.clear();
                    t.shown.clear();
                    t.sel.clear();
                    t.dsized.clear();
                    (t.anchor, t.cursor, t.want) = (None, None, None);
                    t.unread = 0;
                    t.real = false;
                    t.loaded = i == cur;
                    if i == cur {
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
    #[cfg(windows)]
    #[test]
    fn finds_system_drive() {
        let c = std::env::var("SystemDrive").unwrap() + "\\";
        let old = now();
        assert!(old.get(Path::new(&c)).is_some_and(|n| *n != 0));
        // 쓰지 않는 글자에 폴더를 드라이브로 붙였다 떼어, 생기고 빠진 것을 알아보는지
        let d = (b'E'..=b'Z')
            .map(|x| format!("{}:", x as char))
            .find(|x| !old.contains_key(Path::new(&format!("{x}\\"))))
            .unwrap();
        let subst = |a: &str| assert!(std::process::Command::new("subst").args([&d, a]).status().unwrap().success());
        let root = vec![PathBuf::from(format!("{d}\\"))];
        subst(&std::env::temp_dir().to_string_lossy());
        let new = now();
        subst("/D");
        assert_eq!(diff(&old, &new).map(|c| c.came), Some(root.clone()));
        assert_eq!(diff(&new, &now()).map(|c| c.gone), Some(root));
    }
}
