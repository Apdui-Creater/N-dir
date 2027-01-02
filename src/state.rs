//! 프로그램 상태: 처음 만들기, 설정 읽기·쓰기, 배치 저장·불러오기, 되돌리기
use super::*;

const STATE: &str = "state3.json";
/// 설정 읽기 → (설정, 알릴 것). 파일이 깨졌으면 지난번에 켤 때 남겨 둔 것(state3.bak.json)으로 되찾고,
/// 깨진 파일은 state3.bad.json 으로 남긴다 (그대로 두면 끝낼 때 덮어써 즐겨찾기를 되찾을 길이 없어진다)
fn read_state(d: &Path) -> (Option<Saved>, Option<&'static str>) {
    let (f, bak) = (d.join(STATE), d.join("state3.bak.json"));
    let read = |p: &Path| {
        let t = std::fs::read(p)?;
        Ok::<_, std::io::Error>(serde_json::from_slice::<Saved>(&t).ok().map(|s| (s, t)))
    };
    let mut broken = false;
    match read(&f) {
        Ok(Some((s, t))) => {
            let _ = std::fs::write(&bak, t);
            return (Some(s), None);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (None, None),
        Ok(None) => {
            broken = true;
            let _ = std::fs::rename(&f, d.join("state3.bad.json"));
        }
        // 읽지 못했을 뿐 깨졌는지는 모르므로 그대로 두고 한 벌만 남긴다
        Err(_) => {
            let _ = std::fs::copy(&f, d.join("state3.bad.json"));
        }
    }
    match read(&bak) {
        Ok(Some((s, t))) => {
            // 바로 적어 둔다: 저장은 끝낼 때 하므로, 그 전에 꺼지면 다음에 빈 설정으로 열린다
            if broken {
                let _ = std::fs::write(&f, t);
            }
            (Some(s), Some("설정 파일이 손상되어 지난번에 켰을 때의 설정으로 열었습니다"))
        }
        _ => (
            None,
            Some("설정 파일이 손상되어 처음 상태로 열었습니다. 손상된 파일은 설정 폴더에 state3.bad.json 으로 남겨 두었습니다"),
        ),
    }
}

impl App {
    pub(crate) fn new() -> Self {
        let (tx, rx) = channel();
        let (op_tx, op_rx) = channel();
        let (tree_tx, tree_rx) = channel();
        let (size_tx, size_rx) = channel();
        let (pv_tx, pv_rx) = channel();
        let (index_tx, index_rx) = channel();
        let mut a = App {
            tree: Node::Pane(0),
            panes: HashMap::new(),
            hidden: vec![],
            saved_tree: None,
            undo: vec![],
            undo_show: None,
            undoing: None,
            active: 0,
            next_pane: 0,
            next_tab: 0,
            show_hidden: false,
            tx,
            rx,
            dests: vec![],
            ctls: vec![],
            drag: None,
            pane_drag: None,
            held: vec![],
            steps_in: vec![],
            tabs_in: vec![],
            watcher: None,
            watch_rx: None,
            watched: Default::default(),
            polled: Default::default(),
            drive_rx: None,
            dirty: HashMap::new(),
            alt_menu: None,
            menu_side: (None, false),
            icons: Icons::new(),
            favorites: vec![],
            show_tree: true, // 처음 쓰는 사람에게는 폴더 트리를 켠 채로 (끄기: F9)
            tree_w: 220.0,
            tree_open: BTreeSet::new(),
            tree_kids: HashMap::new(),
            tree_wait: BTreeSet::new(),
            tree_goal: None,
            tree_seen: None,
            tree_sel: None,
            tree_pane: None,
            tree_view: (0.0, 0.0),
            tree_tx,
            tree_rx,
            find: None,
            tools: Default::default(),
            index: None,
            index_tx,
            index_rx,
            index_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            index_busy: Arc::new(AtomicBool::new(false)),
            index_slow_count: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            index_slow_busy: Arc::new(AtomicBool::new(false)),
            size_tx,
            size_rx,
            size_cancel: Arc::new(AtomicBool::new(false)),
            focus: None,
            purge: None,
            show_cols: [true; 3],
            statusbar: true,
            ontop: false,
            start: -1,
            about: false,
            about_was: false,
            update: Default::default(),
            lic: false,
            sendto: None,
            title: String::new(),
            shown: None,
            disk: None,
            disk_in: Default::default(),
            disk_busy: Default::default(),
            drop_ready: false,
            skip_drop: None,
            zones: vec![],
            pane_at: vec![],
            preview: false,
            pv_ready: None,
            pv: None,
            pv_tx,
            pv_rx,
            layouts: vec![],
            name_input: None,
            shortcut_input: None,
            fav_edit: None,
            batch: None,
            keep_dirs: false,
            hide_temp: false,
            filters: vec![],
            sync: false,
            ctl: None,
            file_drag: None,
            color_edit: None,
            v_down: false,
            help: false,
            fullscreen: false,
            zoom: 1.0,
            ext_colors: default_colors(),
            use_colors: true,
            colors: HashMap::new(),
            clip: None,
            clip_seq: 0,
            op_tx,
            op_rx,
            running: 0,
            notice: None,
            rename: None,
            renamed: None,
            inject: vec![],
            fake_hover: None,
            script: vec![],
            t0: std::time::Instant::now(),
        };
        if !a.load() {
            if !data_dir().join(STATE).exists() {
                a.import_old(); // 2.5 를 쓰던 사람은 즐겨찾기·색상을 이어받음
            }
            let ids: Vec<PaneId> = start_dirs()
                .into_iter()
                .map(|d| a.new_pane(vec![(d, Sort::default())], 0))
                .collect();
            a.tree = layout::preset(&ids);
            a.active = ids[0];
        }
        a.colors = a
            .ext_colors
            .iter()
            .filter_map(|(k, v)| Some((k.trim_start_matches('.').to_lowercase(), hex(v)?)))
            .collect();
        a.scan_layouts();
        // 파일 색인을 뒤에서 준비한다 (저장해 둔 것이 있으면 그것부터, 이어서 새로 훑은 것으로 바꿈). 시험 명령으로 돌릴 때는 하지 않는다
        if std::env::var_os("NDIR_SCRIPT").is_none() || std::env::var_os("NDIR_INDEX").is_some() {
            a.index_start(false, || {});
        }
        if a.start >= 0 {
            let k = a.start as usize;
            a.preset(k);
            a.undo.clear();
        } // '항상 이 배치로 시작'
        // 실행할 때 넘겨받은 것: 상태 파일(*.ndir)이면 그 상태로 시작, 폴더면 그 폴더를 새 탭으로 (바탕 화면의 상태 바로가기가 이렇게 엶)
        for arg in std::env::args_os().skip(1).map(PathBuf::from) {
            if arg.extension().is_some_and(|e| e.eq_ignore_ascii_case("ndir")) && arg.is_file() {
                a.load_layout_file(&arg);
                a.undo.clear();
            } else if arg.is_dir() {
                // 지금 창(지금 탭)을 그 폴더로 (2.5 와 같게)
                a.next_tab += 1;
                let id = a.next_tab;
                let act = a.active;
                if let Some(pp) = a.panes.get_mut(&act) {
                    let k = pp.cur.min(pp.tabs.len().saturating_sub(1));
                    if let Some(t) = pp.tabs.get_mut(k) {
                        let sort = t.sort;
                        *t = Tab::new(id, arg, sort);
                    }
                }
            }
        }
        if let Ok(sc) = std::env::var("NDIR_SCRIPT") {
            a.script = sc
                .split('|')
                .filter_map(|c| {
                    let (t, cmd) = c.trim().split_once(' ')?;
                    Some((t.parse().ok()?, cmd.to_string()))
                })
                .collect();
        }
        a
    }
    /// 2.5(파이썬판)의 settings.json 에서 즐겨찾기·확장자 색상·숨김 파일 표시를 가져옴
    pub(crate) fn import_old(&mut self) {
        let Ok(t) = std::fs::read_to_string(data_dir().join("settings.json")) else {
            return;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else {
            return;
        };
        if let Some(f) = v["favorites"].as_array() {
            self.favorites = f.iter().filter_map(|x| x.as_str()).map(PathBuf::from).collect();
        }
        if let Some(c) = v["ext_colors"].as_object() {
            self.ext_colors = c
                .iter()
                .filter_map(|(k, x)| Some((k.clone(), x.as_str()?.to_string())))
                .collect();
        }
        if let Some(b) = v["use_colors"].as_bool() {
            self.use_colors = b;
        }
        if let Some(b) = v["show_hidden"].as_bool() {
            self.show_hidden = b;
        }
    }
    pub(crate) fn new_pane(&mut self, tabs: Vec<(PathBuf, Sort)>, cur: usize) -> PaneId {
        let id = self.next_pane;
        self.next_pane += 1;
        let tabs: Vec<Tab> = tabs
            .into_iter()
            .map(|(p, s)| {
                self.next_tab += 1;
                Tab::new(self.next_tab, p, s)
            })
            .collect();
        let cur = cur.min(tabs.len().saturating_sub(1));
        self.panes.insert(
            id,
            Pane {
                view: 0,
                tree: false,
                tree_rect: None,
                colw: COLW,
                namew: NAMEW,
                tabs,
                cur,
                closed: vec![],
                filter: String::new(),
                addr: String::new(),
                addr_edit: false,
                err: None,
            },
        );
        id
    }
    pub(crate) fn load(&mut self) -> bool {
        let (s, note) = read_state(&data_dir());
        self.notice = note.map(|text| Notice {
            text: text.into(),
            bad: true,
            retry: None,
        });
        let Some(s) = s else { return false };
        self.show_hidden = s.show_hidden;
        self.favorites = s.favorites.clone();
        self.show_tree = s.show_tree;
        self.zoom = s.zoom.unwrap_or(1.0);
        if let Some(c) = s.ext_colors.clone() {
            self.ext_colors = c;
        }
        self.use_colors = s.use_colors.unwrap_or(true);
        self.keep_dirs = s.keep_dirs;
        self.hide_temp = s.hide_temp;
        self.filters = s.filters.clone();
        self.tree_w = s.tree_w.unwrap_or(220.0);
        self.show_cols = s.show_cols.unwrap_or([true; 3]);
        self.statusbar = s.statusbar.unwrap_or(true);
        self.ontop = s.ontop;
        self.start = s.start.unwrap_or(-1);
        self.set_layout(s)
    }
    /// 저장된 배치(창 나무와 창마다의 탭)를 지금 화면에 적용. 창은 새로 만들고, 이전 창들은 되돌리기를 위해 남겨 둠
    pub(crate) fn set_layout(&mut self, s: Saved) -> bool {
        let mut map = HashMap::new();
        for p in s.panes {
            if p.tabs.is_empty() {
                continue;
            }
            let id = self.new_pane(p.tabs, p.cur);
            if let Some(pp) = self.panes.get_mut(&id) {
                if let Some(c) = p.colw {
                    pp.colw = c;
                    // 유형 열의 예전 기본 너비(84)를 그대로 쓰던 창은 새 기본 너비로 ("Microsoft Word 문서" 가 보이게)
                    if p.namew.is_none() && c[1] == 84.0 {
                        pp.colw[1] = COLW[1];
                    }
                }
                pp.namew = p.namew.filter(|w| w.is_finite()).unwrap_or(NAMEW).clamp(60.0, 1000.0);
                pp.filter = p.filter;
                pp.view = p.view;
                let _ = p.tree; // 창별 폴더 트리는 없앰 (3.0.7): 예전 설정은 읽기만 하고 쓰지 않는다
                pp.tree = false;
            }
            map.insert(p.id, id);
        }
        fn remap(n: &Node, m: &HashMap<PaneId, PaneId>) -> Option<Node> {
            Some(match n {
                Node::Pane(p) => Node::Pane(*m.get(p)?),
                Node::Split { side, kids, fr } => Node::Split {
                    side: *side,
                    kids: kids.iter().map(|k| remap(k, m)).collect::<Option<Vec<_>>>()?,
                    fr: fr.clone(),
                },
            })
        }
        let Some(tree) = remap(&s.tree, &map) else {
            for id in map.values() {
                self.panes.remove(id);
            }
            return false;
        };
        self.tree = tree;
        self.hidden = s.hidden.iter().filter_map(|p| map.get(p).copied()).collect();
        self.active = map.get(&s.active).copied().unwrap_or_else(|| self.tree.pane_list()[0]);
        true
    }
    pub(crate) fn vo(&self) -> Vo {
        Vo {
            hidden: self.show_hidden,
            keep_dirs: self.keep_dirs,
            hide_temp: self.hide_temp,
        }
    }
    pub(crate) fn snapshot(&self) -> Saved {
        let mut ids = self.tree.pane_list();
        ids.extend(&self.hidden);
        let panes = ids
            .iter()
            .filter_map(|id| {
                self.panes.get(id).map(|p| SavedPane {
                    id: *id,
                    cur: p.cur,
                    tabs: p.tabs.iter().map(|t| (t.path.clone(), t.sort)).collect(),
                    colw: Some(p.colw),
                    namew: Some(p.namew),
                    filter: p.filter.clone(),
                    view: p.view,
                    tree: p.tree,
                })
            })
            .collect();
        Saved {
            tree: self.tree.clone(),
            hidden: self.hidden.clone(),
            active: self.active,
            panes,
            show_hidden: self.show_hidden,
            favorites: self.favorites.clone(),
            show_tree: self.show_tree,
            zoom: Some(self.zoom),
            ext_colors: Some(self.ext_colors.clone()),
            use_colors: Some(self.use_colors),
            keep_dirs: self.keep_dirs,
            hide_temp: self.hide_temp,
            filters: self.filters.clone(),
            tree_w: Some(self.tree_w),
            show_cols: Some(self.show_cols),
            statusbar: Some(self.statusbar),
            ontop: self.ontop,
            start: Some(self.start),
        }
    }
    pub(crate) fn scan_layouts(&mut self) {
        let mut v: Vec<PathBuf> = std::fs::read_dir(layout_dir())
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().map_or(false, |x| x == "ndir"))
                    .collect()
            })
            .unwrap_or_default();
        v.sort_by(|a, b| fsx::natural(&a.to_string_lossy(), &b.to_string_lossy()));
        self.layouts = v;
    }
    /// 지금 배치와 열린 탭을 상태 파일(*.ndir)로 저장하고 그 파일을 돌려줌. 같은 이름이 있으면 덮어쓰지 않고 번호를 붙임
    pub(crate) fn write_layout(&self, d: &Path, name: &str) -> Option<PathBuf> {
        let mut s = self.snapshot();
        s.favorites.clear();
        s.ext_colors = None;
        s.zoom = None;
        s.use_colors = None;
        std::fs::create_dir_all(d).ok()?;
        let f = d.join(format!("{name}.ndir"));
        let f = if f.exists() {
            ops::free_name(d, &format!("{name}.ndir"), "")
        } else {
            f
        };
        std::fs::write(&f, serde_json::to_string_pretty(&s).ok()?).ok()?;
        Some(f)
    }
    pub(crate) fn load_layout_file(&mut self, p: &Path) {
        match std::fs::read_to_string(p)
            .ok()
            .and_then(|t| serde_json::from_str::<Saved>(&t).ok())
        {
            Some(s) => {
                self.push_undo();
                let (t0, h0, a0) = (self.tree.clone(), self.hidden.clone(), self.active);
                self.hidden.clear();
                if self.set_layout(s) {
                    self.saved_tree = None;
                    self.notice = Some(Notice {
                        text: format!(
                            "배치를 불러옴: {} (되돌리기 Ctrl+Z)",
                            p.file_stem().unwrap_or_default().to_string_lossy()
                        ),
                        bad: false,
                        retry: None,
                    });
                } else {
                    self.tree = t0;
                    self.hidden = h0;
                    self.active = a0;
                    self.undo.pop();
                    self.notice = Some(Notice {
                        text: "배치 파일 내용이 맞지 않아 불러오지 못했습니다".into(),
                        bad: true,
                        retry: None,
                    });
                }
            }
            None => {
                self.notice = Some(Notice {
                    text: "배치 파일을 읽지 못했습니다".into(),
                    bad: true,
                    retry: None,
                })
            }
        }
    }
    /// 창 연동: 한 창에서 하위 폴더로 들어가거나 위로 올라가면, 보이는 다른 창도 같은 이름의 폴더로 따라감
    pub(crate) fn sync_others(&mut self, ctx: &egui::Context, p: PaneId, old: &Path, new: &Path) {
        if !self.sync {
            return;
        }
        for q in self.tree.pane_list() {
            if q == p {
                continue;
            }
            let Some(d) = self.cur_dir(q).filter(|d| d != Path::new(fsx::PC)) else {
                continue;
            };
            let to = if new.parent() == Some(old) {
                new.file_name().map(|n| d.join(n)).filter(|c| c.is_dir())
            } else if old.parent() == Some(new) {
                d.parent().map(Path::to_path_buf)
            } else {
                None
            };
            if let Some(t) = to {
                self.nav(ctx, q, t, true);
            }
        }
    }
    pub(crate) fn save_state(&self) {
        let s = self.snapshot();
        let d = data_dir();
        let _ = std::fs::create_dir_all(&d);
        if let Ok(t) = serde_json::to_string_pretty(&s) {
            let tmp = d.join("state3.json.tmp");
            // 디스크에 다 적힌 것을 확인하고 바꾼다: 그러지 않으면 정전 때 빈 파일이 남을 수 있다
            let wrote = std::fs::File::create(&tmp).and_then(|mut f| {
                std::io::Write::write_all(&mut f, t.as_bytes())?;
                f.sync_all()
            });
            if wrote.is_ok() {
                let _ = std::fs::rename(tmp, d.join(STATE));
            }
        }
    }

    pub(crate) fn push_undo(&mut self) {
        self.undo
            .push(Undo::Layout(self.tree.clone(), self.hidden.clone(), self.active));
        self.trim_undo();
    }
    /// 되돌릴 파일 작업을 적는다. pairs 가 비었으면 되돌릴 수 없는 작업이다
    pub(crate) fn push_files_undo(&mut self, u: FileUndo) {
        if u.pairs.is_empty() {
            self.undo_show = None;
            // 되돌릴 수 없는 것이 이어지면 마지막 하나만 적는다: 여러 번 복사해도 앞의 이동이 밀려나지 않게
            self.undo.pop_if(|x| matches!(x, Undo::Files(f) if f.pairs.is_empty()));
        } else {
            self.undo_show = Some(std::time::Instant::now());
        }
        self.undo.push(Undo::Files(u));
        self.trim_undo();
    }
    /// 되돌릴 수 없는 작업을 했다고 적는다
    pub(crate) fn no_undo(&mut self, what: &'static str) {
        self.push_files_undo(FileUndo {
            what,
            pairs: vec![],
            rename: false,
            skipped: 0,
            tried: false,
        });
    }
    /// 되돌리지 못하고 남은 것을 적는다. 단추는 다시 보이고, 실패한 것이면 Ctrl+Z 는 건너뛴다
    pub(crate) fn keep_undo(&mut self, mut u: FileUndo, failed: bool) {
        // 그 사이 지워졌거나 다른 데로 간 것은 다시 해도 안 되므로 버린다
        u.pairs.retain(|p| p.1.symlink_metadata().is_ok());
        if u.pairs.is_empty() {
            return;
        }
        u.tried = failed;
        self.undo_show = Some(std::time::Instant::now());
        self.undo.push(Undo::Files(u));
    }
    /// 되돌리지 못했을 때, 그 전에 한 일이 있으면 덧붙일 말
    pub(crate) fn undo_more(&self) -> &'static str {
        if self.undo.iter().any(|u| !matches!(u, Undo::Files(f) if f.tried)) {
            ". Ctrl+Z 를 한 번 더 누르면 그 전에 한 일을 되돌립니다"
        } else {
            ""
        }
    }
    /// 창 배치와 파일 작업을 20개씩만 남긴다
    fn trim_undo(&mut self) {
        for files in [false, true] {
            let same = |u: &Undo| matches!(u, Undo::Files(_)) == files;
            if self.undo.iter().filter(|u| same(u)).count() > 20
                && let Some(i) = self.undo.iter().position(same)
            {
                self.undo.remove(i);
            }
        }
    }
    pub(crate) fn preset(&mut self, kind: usize) {
        let kind = kind.min(5);
        let k = layout::PRESET_N[kind];
        let vis = self.tree.pane_list();
        if vis.len() == k && self.tree == layout::preset_kind(kind, &vis) {
            return;
        } // 같은 배치를 다시 누르면 그대로
        self.push_undo();
        if let Some(s) = self.saved_tree.clone() {
            let ids = s.pane_list();
            if vis.len() < k && ids.len() == k && ids.iter().all(|p| self.panes.contains_key(p)) {
                // 줄였다가 원래 수로 돌아옴: 비율·순서까지 그대로
                self.tree = s;
                self.hidden.retain(|p| !ids.contains(p));
                self.saved_tree = None;
                return;
            }
        }
        if k < vis.len() && self.saved_tree.as_ref().map_or(true, |s| s.pane_list().len() < vis.len()) {
            self.saved_tree = Some(self.tree.clone());
        }
        let (mut shown, hid, need) = layout::choose(&vis, &self.hidden, self.active, k);
        let dirs = start_dirs();
        for i in 0..need {
            let d = dirs[(shown.len() + i) % dirs.len()].clone();
            let id = self.new_pane(vec![(d, Sort::default())], 0);
            shown.push(id);
        }
        self.hidden = hid;
        self.tree = layout::preset_kind(kind, &shown);
        if !shown.contains(&self.active) {
            self.active = shown[0];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broken_state_is_kept_and_recovered() {
        let d = walk::temp("state");
        let (f, bad) = (d.join(STATE), d.join("state3.bad.json"));
        assert!(matches!(read_state(&d), (None, None)), "처음 켤 때는 알림이 없다");
        std::fs::write(
            &f,
            r#"{"tree":{"Pane":0},"hidden":[],"active":0,"panes":[],"show_hidden":false,"favorites":["/즐겨"],"show_tree":true}"#,
        )
        .unwrap();
        let (s, note) = read_state(&d);
        assert!(note.is_none() && s.unwrap().favorites == [PathBuf::from("/즐겨")]);
        std::fs::write(&f, "").unwrap(); // 정전으로 빈 파일이 된 경우
        let (s, note) = read_state(&d);
        assert_eq!(s.unwrap().favorites, [PathBuf::from("/즐겨")]);
        assert!(note.is_some() && bad.exists());
        // 되찾은 뒤 정상으로 끝내지 못해도 다음에 그대로 열린다
        let (s, note) = read_state(&d);
        assert!(note.is_none() && s.unwrap().favorites == [PathBuf::from("/즐겨")]);
        std::fs::write(&f, "{깨짐").unwrap();
        std::fs::write(d.join("state3.bak.json"), "{").unwrap();
        let (s, note) = read_state(&d);
        assert!(s.is_none() && note.is_some());
        assert_eq!(std::fs::read_to_string(&bad).unwrap(), "{깨짐");
    }
}
