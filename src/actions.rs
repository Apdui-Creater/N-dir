//! 동작 처리: 화면과 단축키가 요청한 동작(Act)을 실제로 수행
use super::*;

/// 이름을 바꿀 항목들의 폴더가 대소문자를 가리지 않는가, 그 폴더에 있는 고르지 않은 항목들의 이름
fn names_beside(items: &[(PathBuf, bool, usize)]) -> (bool, std::collections::HashSet<String>) {
    let own: std::collections::HashSet<&Path> = items.iter().map(|x| x.0.as_path()).collect();
    let dirs: BTreeSet<&Path> = items.iter().filter_map(|x| x.0.parent()).collect();
    let fold = dirs.iter().any(|d| ops::folds(d));
    let names = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|r| r.flatten())
        .filter(|e| !own.contains(e.path().as_path()))
        .map(|e| ops::name_key(&e.file_name().to_string_lossy(), fold))
        .collect();
    (fold, names)
}

impl App {
    pub(crate) fn apply(&mut self, ctx: &egui::Context, a: Act) {
        match a {
            Act::Run(k) => {
                let dir = self.cur_dir(self.active).filter(|d| d.is_dir()).unwrap_or_else(home);
                let exe = std::env::current_exe().ok();
                let spawn = |c: &mut std::process::Command| {
                    let _ = c.spawn();
                };
                match k {
                    0 => {
                        if let Some(e) = exe {
                            let _ = std::process::Command::new(e).spawn();
                        }
                    }
                    1 => {
                        #[cfg(windows)]
                        sys::console("cmd.exe", &dir);
                        if cfg!(target_os = "macos") {
                            let _ = std::process::Command::new("open").args(["-a", "Terminal"]).arg(&dir).spawn();
                        }
                    }
                    2 => {
                        #[cfg(windows)]
                        sys::console("powershell.exe", &dir);
                    }
                    3 => {
                        spawn(sys::tool("rundll32.exe").arg("shell32.dll,#61"));
                    }
                    4 | 5 => {
                        self.save_state();
                        if let Some(e) = exe {
                            #[cfg(windows)]
                            if k == 5 {
                                spawn(sys::tool("powershell.exe").args([
                                    "-NoProfile",
                                    "-Command",
                                    &format!("Start-Process -FilePath {} -Verb RunAs", sys::quote(&e.to_string_lossy())),
                                ]));
                            }
                            if k == 4 {
                                let _ = std::process::Command::new(e).spawn();
                            }
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    6 => {
                        spawn(
                            sys::tool("rundll32.exe")
                                .arg("shell32.dll,SHHelpShortcuts_RunDLL")
                                .arg("Connect"),
                        );
                    }
                    7 => {
                        self.save_state();
                        sys::open(data_dir().join("state3.json"));
                    }
                    8 => {
                        let v = self.selection(self.active);
                        let t = v.first().cloned().unwrap_or(dir.clone());
                        if cfg!(windows) {
                            let _ = sys::tool("explorer.exe").arg(format!("/select,{}", t.display())).spawn();
                        } else if cfg!(target_os = "macos") {
                            let _ = std::process::Command::new("open").arg("-R").arg(&t).spawn();
                        } else {
                            sys::open(&dir);
                        }
                    }
                    _ => {
                        if let Some(e) = exe {
                            let on = autostart_on();
                            if on {
                                spawn(sys::tool("reg.exe").args(["delete", RUN_KEY, "/v", "N-dir", "/f"]));
                            } else {
                                spawn(sys::tool("reg.exe").args([
                                    "add",
                                    RUN_KEY,
                                    "/v",
                                    "N-dir",
                                    "/t",
                                    "REG_SZ",
                                    "/d",
                                    &format!("\"{}\"", e.display()),
                                    "/f",
                                ]));
                            }
                            self.notice = Some(Notice {
                                text: if on {
                                    "윈도우 시작할 때 자동 실행을 껐습니다".into()
                                } else {
                                    "윈도우 시작할 때 N-dir 가 자동으로 켜집니다".into()
                                },
                                bad: false,
                                retry: None,
                            });
                        }
                    }
                }
            }
            Act::ReloadAll => {
                for p in self.tree.pane_list() {
                    self.apply(ctx, Act::Reload(p));
                }
            }
            Act::Equalize => {
                self.push_undo();
                self.tree.equalize();
                self.saved_tree = None;
            }
            Act::ToggleCol(k) => {
                self.show_cols[k.min(2)] = !self.show_cols[k.min(2)];
            }
            Act::ToggleStatus => {
                self.statusbar = !self.statusbar;
            }
            Act::NewText => {
                if let Some(dir) = self.cur_dir(self.active).filter(|d| d.is_dir()) {
                    let f = ops::free_name(&dir, "새 텍스트 문서.txt", "");
                    match std::fs::write(&f, "") {
                        Ok(_) => {
                            self.no_undo("새로 만들기");
                            self.reload_dirs(ctx, &[dir], &[f.clone()]);
                            self.rename = Some(Rename {
                                tab: self.tab_id(),
                                text: f.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                                path: f,
                                focus: true,
                            });
                        }
                        Err(e) => {
                            self.notice = Some(Notice {
                                text: format!("파일을 만들지 못했습니다: {e}"),
                                bad: true,
                                retry: None,
                            })
                        }
                    }
                }
            }
            Act::OnTop => {
                self.ontop = !self.ontop;
                ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(if self.ontop {
                    egui::WindowLevel::AlwaysOnTop
                } else {
                    egui::WindowLevel::Normal
                }));
            }
            Act::StartMode(k) => {
                self.start = k;
            }
            Act::ToggleColors => {
                self.use_colors = !self.use_colors;
            }
            Act::SendTo(mv) => {
                if self.selection(self.active).is_empty() {
                    self.notice = Some(Notice {
                        text: "보낼 항목을 먼저 고르세요".into(),
                        bad: true,
                        retry: None,
                    });
                } else {
                    self.sendto = Some((mv, String::new()));
                }
            }
            Act::SendGo(dest, mv) => {
                self.sendto = None;
                let v = self.selection(self.active);
                if dest.is_dir() && !v.is_empty() {
                    self.run_transfer(ctx, v, dest, mv, None);
                } else {
                    self.notice = Some(Notice {
                        text: format!("폴더를 찾지 못했습니다: {}", dest.display()),
                        bad: true,
                        retry: None,
                    });
                }
            }
            Act::About => {
                self.about = !self.about;
            }
            Act::Licenses => {
                self.lic = !self.lic;
            }
            Act::CopyContact => {
                ctx.copy_text(CONTACT.to_string());
                self.notice = Some(Notice {
                    text: format!("연락처를 복사했습니다: {CONTACT}"),
                    bad: false,
                    retry: None,
                });
            }
            Act::MailTo(subj) => {
                sys::open(format!(
                    "mailto:{CONTACT}?subject=N-dir%20{VERSION}%20{}",
                    subj.replace(' ', "%20")
                ));
            }
            Act::SortTabs(p) => {
                let sh = self.vo();
                if let Some(pp) = self.panes.get_mut(&p) {
                    let (f, so) = (pp.filter.clone(), pp.tab().sort);
                    for t in pp.tabs.iter_mut() {
                        t.sort = so;
                        t.refresh(&f, sh);
                    }
                }
            }
            Act::SortAll(p) => {
                let sh = self.vo();
                if let Some(so) = self.panes.get_mut(&p).map(|pp| pp.tab().sort) {
                    for pp in self.panes.values_mut() {
                        let f = pp.filter.clone();
                        for t in pp.tabs.iter_mut() {
                            t.sort = so;
                            t.refresh(&f, sh);
                        }
                    }
                }
            }
            Act::OpenIn(side) => {
                let a = self.active;
                if let Some(d) = self.selection(a).into_iter().find(|p| p.is_dir()) {
                    self.push_undo();
                    let id = self.new_pane(vec![(d, Sort::default())], 0);
                    self.tree.split(a, id, side, false);
                    self.saved_tree = None;
                    self.active = id;
                }
            }
            Act::FavPath(d) => {
                if !self.favorites.contains(&d) {
                    self.favorites.push(d.clone());
                    self.notice = Some(Notice {
                        text: format!("즐겨찾기에 추가: {}", d.display()),
                        bad: false,
                        retry: None,
                    });
                }
            }
            Act::ViewMode(p, v) => {
                if let Some(pp) = self.panes.get_mut(&p) {
                    pp.view = v;
                    pp.tab().want = pp.tab().cursor;
                }
            }
            Act::PaneTree(p) => {
                if let Some(pp) = self.panes.get_mut(&p) {
                    pp.tree = !pp.tree;
                    if pp.tree && pp.tree_rect.is_none() {
                        self.notice = Some(Notice {
                            text: "이 창에 폴더 트리를 켰습니다 (창이 좁으면 넓힐 때 나타납니다)".into(),
                            bad: false,
                            retry: None,
                        });
                    }
                }
            }
            Act::Magnify => {
                if cfg!(windows) {
                    let _ = sys::tool("magnify.exe").spawn();
                } else {
                    self.notice = Some(Notice {
                        text: "화면 돋보기는 Windows 에서만 됩니다".into(),
                        bad: false,
                        retry: None,
                    });
                }
            }
            Act::FindMore => {
                if let Some(f) = &mut self.find {
                    f.limit_n += FIND_LIMIT;
                    f.again = true;
                }
            }
            Act::SplitBefore(p, side) => {
                if let Some(path) = self.cur_dir(p) {
                    self.push_undo();
                    let id = self.new_pane(vec![(path, Sort::default())], 0);
                    self.tree.split(p, id, side, true);
                    self.saved_tree = None;
                    self.active = id;
                }
            }
            Act::SortSet(p, so) => {
                let sh = self.vo();
                if let Some(pp) = self.panes.get_mut(&p) {
                    let f = pp.filter.clone();
                    let t = pp.tab();
                    t.sort = so;
                    t.refresh(&f, sh);
                }
            }
            Act::AskPurge => {
                let v = self.selection(self.active);
                if !v.is_empty() {
                    // Windows: 탐색기와 똑같은 확인 창을 Windows 가 띄움
                    #[cfg(windows)]
                    {
                        self.no_undo("완전 삭제");
                        if !win::shell_delete(&v, false) {
                            self.notice = Some(Notice {
                                text: "삭제를 취소했거나 일부를 지우지 못했습니다 — 남은 항목은 그대로 있습니다".into(),
                                bad: true,
                                retry: None,
                            });
                        }
                        let dirs: Vec<PathBuf> = v
                            .iter()
                            .filter_map(|f| f.parent().map(Path::to_path_buf))
                            .collect::<BTreeSet<_>>()
                            .into_iter()
                            .collect();
                        self.reload_dirs(ctx, &dirs, &[]);
                    }
                    #[cfg(not(windows))]
                    {
                        self.purge = Some(v);
                    }
                }
            }
            Act::Purge => {
                if let Some(v) = self.purge.take() {
                    let (tx, c2) = (self.op_tx.clone(), ctx.clone());
                    self.running += 1;
                    std::thread::spawn(move || {
                        let out = ops::purge(&v);
                        let _ = tx.send(OpDone {
                            cut: None,
                            what: "완전 삭제",
                            dest: None,
                            out,
                        });
                        c2.request_repaint();
                    });
                }
            }
            Act::DupTab(p, i) => {
                self.next_tab += 1;
                let id = self.next_tab;
                if let Some(pp) = self.panes.get_mut(&p) {
                    if i < pp.tabs.len() {
                        let o = &pp.tabs[i];
                        let mut t = Tab::new(id, o.path.clone(), o.sort); // 선택과 방문 기록까지 그대로 복제
                        t.sel = o.sel.clone();
                        t.hist = o.hist.clone();
                        t.hpos = o.hpos;
                        t.anchor = o.anchor;
                        t.cursor = o.cursor;
                        pp.tabs.insert(i + 1, t);
                        pp.cur = i + 1;
                    }
                }
            }
            Act::CloseOthers(p, i) => {
                if let Some(pp) = self.panes.get_mut(&p) {
                    if i < pp.tabs.len() {
                        let keep = pp.tabs.remove(i);
                        for t in pp.tabs.drain(..) {
                            pp.closed.push((t.path, t.sort));
                        }
                        pp.tabs.push(keep);
                        pp.cur = 0;
                        pp.err = None;
                    }
                }
            }
            Act::ViewOpt(k) => {
                if k == 0 {
                    self.keep_dirs = !self.keep_dirs;
                } else {
                    self.hide_temp = !self.hide_temp;
                }
                let sh = self.vo();
                for pp in self.panes.values_mut() {
                    let f = pp.filter.clone();
                    for t in pp.tabs.iter_mut() {
                        t.refresh(&f, sh);
                    }
                }
            }
            Act::FilterSave => {
                if let Some(pp) = self.panes.get(&self.active) {
                    let f = pp.filter.trim().to_string();
                    if !f.is_empty() && !self.filters.contains(&f) {
                        self.filters.push(f.clone());
                        self.notice = Some(Notice {
                            text: format!("필터를 저장함: {f}"),
                            bad: false,
                            retry: None,
                        });
                    }
                }
            }
            Act::FilterUse(f) => {
                let a = self.active;
                if let Some(pp) = self.panes.get_mut(&a) {
                    pp.filter = f;
                }
                self.apply(ctx, Act::Refilter(a));
            }
            Act::FilterDel(i) => {
                if i < self.filters.len() {
                    self.filters.remove(i);
                }
            }
            Act::TogglePreview => {
                self.preview = !self.preview;
            }
            Act::Zip | Act::Unzip => {
                let unzip = matches!(a, Act::Unzip);
                let mut v = self.selection(self.active);
                if unzip {
                    v.retain(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")));
                }
                if v.is_empty() {
                    self.notice = Some(Notice {
                        text: if unzip {
                            "ZIP 파일을 먼저 고르세요".into()
                        } else {
                            "ZIP 으로 묶을 항목을 먼저 고르세요".into()
                        },
                        bad: true,
                        retry: None,
                    });
                } else if let Some(dir) = self.cur_dir(self.active).filter(|d| d != Path::new(fsx::PC)) {
                    let (tx, c2) = (self.op_tx.clone(), ctx.clone());
                    self.running += 1;
                    let ctl = Arc::new(ops::Ctl::default());
                    ctl.uncounted.store(true, Ordering::Relaxed);
                    self.ctl = Some(ctl.clone());
                    self.ctls.push(ctl.clone());
                    std::thread::spawn(move || {
                        let mut out = ops::Outcome::default();
                        if unzip {
                            for z in &v {
                                match ops::zip_extract_free(z, &dir, &ctl, disk_free_of(&dir)) {
                                    Ok(m) => {
                                        out.done.push(z.clone());
                                        out.made.push(m);
                                    }
                                    Err(_) if ctl.cancel.load(Ordering::Relaxed) => {
                                        out.cancelled = true;
                                        out.left.push(z.clone());
                                    }
                                    Err(e) => out.failed.push((z.clone(), e)),
                                }
                            }
                        } else {
                            match ops::zip_make(&v, &dir, &ctl) {
                                Ok(m) => {
                                    out.done = v.clone();
                                    out.made.push(m);
                                }
                                Err(_) if ctl.cancel.load(Ordering::Relaxed) => {
                                    out.cancelled = true;
                                    out.left = v.clone();
                                }
                                Err(e) => out.failed.push((v[0].clone(), e)),
                            }
                        }
                        if let Ok(mut n) = ctl.notes.lock() {
                            out.notes.append(&mut n);
                        }
                        let _ = tx.send(OpDone {
                            cut: None,
                            what: if unzip { "압축 풀기" } else { "압축" },
                            dest: Some(dir),
                            out,
                        });
                        c2.request_repaint();
                    });
                }
            }
            Act::LayoutAsk => {
                self.name_input = Some(String::new());
            }
            Act::LayoutSave(name) => {
                let name: String = name.trim().chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
                if !name.is_empty() {
                    let mut s = self.snapshot();
                    s.favorites.clear();
                    s.ext_colors = None;
                    s.zoom = None;
                    s.use_colors = None;
                    let d = layout_dir();
                    let _ = std::fs::create_dir_all(&d);
                    let f = d.join(format!("{name}.ndir"));
                    let f = if f.exists() {
                        ops::free_name(&d, &format!("{name}.ndir"), "")
                    } else {
                        f
                    }; // 같은 이름이 있으면 덮어쓰지 않고 번호를 붙임
                    match serde_json::to_string_pretty(&s).ok().and_then(|t| std::fs::write(&f, t).ok()) {
                        Some(_) => {
                            self.notice = Some(Notice {
                                text: format!("배치를 저장함: {}", f.file_stem().unwrap_or_default().to_string_lossy()),
                                bad: false,
                                retry: None,
                            })
                        }
                        None => {
                            self.notice = Some(Notice {
                                text: "배치를 저장하지 못했습니다".into(),
                                bad: true,
                                retry: None,
                            })
                        }
                    }
                    self.scan_layouts();
                }
            }
            Act::LayoutLoad(p) => self.load_layout_file(&p),
            Act::LayoutDel(p) => {
                let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                let ok = trash::delete(&p).is_ok();
                self.notice = Some(Notice {
                    text: if ok {
                        format!("저장한 배치를 휴지통으로 옮김: {name}")
                    } else {
                        format!("저장한 배치를 지우지 못했습니다: {name}")
                    },
                    bad: !ok,
                    retry: None,
                });
                self.scan_layouts();
            }
            Act::LayoutFolder => {
                let d = layout_dir();
                let _ = std::fs::create_dir_all(&d);
                sys::open(d);
            }
            Act::ToggleSync => {
                self.sync = !self.sync;
                self.notice = Some(Notice {
                    text: if self.sync {
                        "창 연동 이동 켬 — 한 창에서 폴더를 옮기면 다른 창도 같은 이름의 폴더로 따라갑니다".into()
                    } else {
                        "창 연동 이동 끔".into()
                    },
                    bad: false,
                    retry: None,
                });
            }
            Act::BatchOpen => {
                let v = self.selection(self.active);
                if v.len() >= 1 {
                    let items: Vec<_> = v
                        .into_iter()
                        .enumerate()
                        .map(|(i, p)| {
                            let d = p.is_dir();
                            (p, d, i)
                        })
                        .collect();
                    let (fold, taken) = names_beside(&items);
                    self.batch = Some(Batch {
                        fold,
                        taken,
                        items,
                        failed: String::new(),
                        find: String::new(),
                        rep: String::new(),
                        pattern: "{이름}".into(),
                        start: 1,
                        digits: 2,
                    });
                } else {
                    self.notice = Some(Notice {
                        text: "이름을 바꿀 항목을 먼저 고르세요".into(),
                        bad: true,
                        retry: None,
                    });
                }
            }
            Act::BatchApply => {
                if let Some(mut b) = self.batch.take() {
                    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let jobs: Vec<(PathBuf, String)> = b
                        .items
                        .iter()
                        .map(|(p, d, no)| {
                            let new = ops::batch_name(&name(p), *d, *no, &b.find, &b.rep, &b.pattern, b.start, b.digits);
                            (p.clone(), new)
                        })
                        .collect();
                    // 바뀌지 않는 것도 함께 넘긴다: 그 이름을 새 이름으로 쓰려는 것을 가려내게
                    let (made, bad) = ops::rename_all(&jobs);
                    let ok = jobs.iter().filter(|j| name(&j.0) != j.1).count().saturating_sub(bad.len());
                    let mut dirs: Vec<PathBuf> = jobs.iter().filter_map(|j| j.0.parent().map(Path::to_path_buf)).collect();
                    dirs.sort();
                    dirs.dedup();
                    self.reload_dirs(ctx, &dirs, &made);
                    let pairs: Vec<_> = jobs
                        .iter()
                        .enumerate()
                        .filter(|(i, j)| name(&j.0) != j.1 && !bad.iter().any(|b| b.0 == *i))
                        .map(|(_, j)| (j.0.clone(), j.0.with_file_name(j.1.trim())))
                        .filter(|p| p.0 != p.1)
                        .collect();
                    self.renamed_undo(pairs);
                    let text = match bad.first() {
                        None => format!("{ok}개 이름 바꿈"),
                        Some((i, e)) => format!("{ok}개 이름 바꿈, {}개 실패 — {}: {e}", bad.len(), name(&jobs[*i].0)),
                    };
                    if !bad.is_empty() {
                        // 바꾸지 못한 것만 남겨 창을 그대로 둔다: 적어 넣은 것을 고쳐 다시 할 수 있게
                        let keep: Vec<usize> = bad.iter().map(|x| x.0).collect();
                        b.items = keep.into_iter().map(|i| b.items[i].clone()).collect();
                        (b.fold, b.taken) = names_beside(&b.items);
                        b.failed = text.clone();
                        self.batch = Some(b);
                    }
                    self.notice = Some(Notice {
                        text,
                        bad: !bad.is_empty(),
                        retry: None,
                    });
                }
            }
            Act::ExportList(kind) => {
                if let Some(pp) = self.panes.get_mut(&self.active) {
                    let t = pp.tab();
                    let rows: Vec<[String; 4]> = t
                        .shown
                        .iter()
                        .map(|&i| {
                            let e = &t.entries[i];
                            [
                                e.name.clone(),
                                e.mtime
                                    .map(|m| {
                                        chrono::DateTime::<chrono::Local>::from(m)
                                            .format("%Y-%m-%d %H:%M")
                                            .to_string()
                                    })
                                    .unwrap_or_default(),
                                if e.dir && !t.dsized.contains(&e.path) {
                                    String::new()
                                } else {
                                    fsx::human(e.size)
                                },
                                fsx::kind_name(e.dir, &e.ext),
                            ]
                        })
                        .collect();
                    let title = t.path.to_string_lossy().into_owned();
                    let d = out_dir();
                    let _ = std::fs::create_dir_all(&d);
                    let f = d.join(format!(
                        "목록_{}_{}.{}",
                        t.name().replace(['\\', '/', ':'], ""),
                        chrono::Local::now().format("%Y%m%d_%H%M%S"),
                        ["txt", "csv", "html"][kind.min(2) as usize]
                    ));
                    match std::fs::write(&f, extra::list_text(&title, &rows, kind)) {
                        Ok(_) => {
                            sys::open(&f);
                            self.notice = Some(Notice {
                                text: format!("목록을 저장함: {}", f.display()),
                                bad: false,
                                retry: None,
                            });
                        }
                        Err(e) => {
                            self.notice = Some(Notice {
                                text: format!("목록을 저장하지 못했습니다: {e}"),
                                bad: true,
                                retry: None,
                            })
                        }
                    }
                }
            }
            Act::CancelOp => {
                for c in &self.ctls {
                    c.cancel.store(true, Ordering::Relaxed);
                }
            }
            Act::DragFiles(p, path) => {
                // 창 안에서는 N-dir 이 직접 끌기를 처리한다(화면이 살아 있어 자동 스크롤·놓일 곳 표시가 됨). 마우스가 창 밖으로 나가면 DragOut 으로 넘어감
                self.active = p;
                let sel = self.selection(p);
                let files = if sel.contains(&path) { sel } else { vec![path] };
                self.file_drag = Some(files);
            }
            Act::DragOut(files) => {
                // Windows: 운영체제의 끌어다 놓기로 넘김 → 탐색기·다른 프로그램에 놓을 수 있음 (다시 N-dir 위로 돌아와 놓아도 됨). 놓을 때까지 여기서 기다림
                #[cfg(not(windows))]
                let _ = files;
                #[cfg(windows)]
                {
                    let res = win::drag_out(&files);
                    // 우리 창으로 돌아와 놓였으면 그 자리와 놓는 순간의 키 (받는 쪽이 적어 둔 것). 다른 프로그램에 놓았거나 취소했으면 None
                    let own = win::take_own_drop();
                    // 우리 창에 놓였는데 자리를 알아내지 못한 경우: 어디로 옮길지 짐작하지 않고 그만둔다
                    let lost = matches!(own, Some((None, _, _)));
                    let here = own
                        .and_then(|(at, _, _)| at)
                        .map(|(x, y)| Pos2::new(x, y) / ctx.pixels_per_point());
                    let (key_ctrl, key_shift) = own.map_or((false, false), |o| (o.1, o.2));
                    let dirs: Vec<PathBuf> = files
                        .iter()
                        .filter_map(|f| f.parent().map(Path::to_path_buf))
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    match (res, here) {
                        _ if lost => {
                            self.notice = Some(Notice {
                                text: "놓은 자리를 알 수 없어 옮기지 않았습니다. 다시 끌어다 놓아 주세요".into(),
                                bad: true,
                                retry: None,
                            })
                        }
                        (Ok(0), Some(_)) => {
                            self.notice = Some(Notice {
                                text: "끌어다 놓기가 취소되었거나 받아들여지지 않았습니다 (결과 0)".into(),
                                bad: false,
                                retry: None,
                            })
                        }
                        (Ok(0), None) => {} // 놓지 않고 취소
                        (Ok(_), Some(pos)) => {
                            // 우리 창 위에 놓음: 그 자리의 폴더로 직접 옮김
                            match self
                                .zones
                                .iter()
                                .rev()
                                .find(|(r, _)| r.contains(pos))
                                .map(|z| z.1.clone())
                                .filter(|t| t != Path::new(fsx::PC) && t.is_dir())
                            {
                                Some(t) => {
                                    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_os_string());
                                    let list: Vec<PathBuf> = files
                                        .iter()
                                        .filter(|f| f.parent() != Some(t.as_path()) && !t.starts_with(f))
                                        .cloned()
                                        .collect();
                                    // Ctrl = 복사, Shift = 이동, 아무것도 안 누르면 같은 드라이브는 이동·다른 드라이브는 복사
                                    let copy = key_ctrl || (!key_shift && list.first().map_or(true, |f| root(f) != root(&t)));
                                    if list.is_empty() {
                                        self.notice = Some(Notice {
                                            text: "같은 폴더에 놓아 옮길 것이 없습니다".into(),
                                            bad: false,
                                            retry: None,
                                        });
                                    } else {
                                        self.run_transfer(ctx, list, t, !copy, None);
                                    }
                                }
                                None => {
                                    self.notice = Some(Notice {
                                        text: "파일 목록이 있는 창 위에 놓아 주세요 (내 PC 화면에는 놓을 수 없습니다)".into(),
                                        bad: true,
                                        retry: None,
                                    })
                                }
                            }
                        }
                        (Ok(e), None) => {
                            self.notice = Some(Notice {
                                text: format!(
                                    "다른 프로그램에 {}개를 {}",
                                    files.len(),
                                    match e {
                                        2 => "옮겼습니다",
                                        4 => "바로가기로 놓았습니다",
                                        _ => "복사했습니다",
                                    }
                                ),
                                bad: false,
                                retry: None,
                            });
                            self.reload_dirs(ctx, &dirs, &[]);
                        }
                        (Err(code), _) => {
                            self.notice = Some(Notice {
                                text: format!("끌어다 놓기를 시작하지 못했습니다 (오류 {code:#X})"),
                                bad: true,
                                retry: None,
                            })
                        }
                    }
                    ctx.request_repaint();
                }
            }
            Act::ColorsOpen => {
                // 같은 색끼리 한 줄로 묶어 보여 줌
                let mut groups: Vec<(String, Color32)> = vec![];
                let mut keys: Vec<&String> = self.ext_colors.keys().collect();
                keys.sort();
                for k in keys {
                    if let Some(c) = hex(&self.ext_colors[k]) {
                        match groups.iter_mut().find(|g| g.1 == c) {
                            Some(g) => {
                                g.0.push(' ');
                                g.0.push_str(k);
                            }
                            None => groups.push((k.clone(), c)),
                        }
                    }
                }
                self.color_edit = Some(groups);
            }
            Act::ShellMenu(items) => {
                // Windows 기본 우클릭 메뉴. items = 고른 항목에 대해(파일·폴더 우클릭) / 아니면 지금 폴더 자체에 대해
                let sel = self.selection(self.active);
                let v = if items && !sel.is_empty() {
                    sel
                } else {
                    self.cur_dir(self.active).into_iter().collect()
                };
                let v: Vec<PathBuf> = v.into_iter().filter(|p| p != Path::new(fsx::PC) && p.exists()).collect();
                #[cfg(windows)]
                if !v.is_empty() {
                    // N-dir 에만 있는 기능은 메뉴 맨 위에 끼워 넣음
                    let mut extra: Vec<(u32, &str)> = vec![];
                    if items {
                        if v.len() == 1 && v[0].is_dir() {
                            extra.extend([
                                (1, "새 탭에서 열기"),
                                (2, "오른쪽 새 창에서 열기"),
                                (3, "아래 새 창에서 열기"),
                                (4, "즐겨찾기에 추가"),
                            ]);
                        }
                        if v.len() > 1 {
                            extra.push((5, "이름 일괄 바꾸기…"));
                        }
                        extra.extend([(6, "폴더로 복사…"), (7, "폴더로 이동…")]);
                    }
                    // 이름 바꾸기·삭제·잘라내기·복사는 N-dir 쪽 동작으로 (목록 안에서 이름 고치기, 잘라낸 항목 흐리게 표시 등)
                    let take: &[&str] = if items { &["rename", "delete", "cut", "copy"] } else { &[] };
                    match win::shell_menu(&v, &extra, take) {
                        win::ShellPick::Failed => {
                            self.notice = Some(Notice {
                                text: "Windows 메뉴를 열지 못했습니다".into(),
                                bad: true,
                                retry: None,
                            })
                        }
                        win::ShellPick::Done => {}
                        win::ShellPick::Extra(n) => {
                            let a = match n {
                                1 => Some(Act::NewTabAt),
                                2 => Some(Act::OpenIn(true)),
                                3 => Some(Act::OpenIn(false)),
                                4 => Some(Act::FavPath(v[0].clone())),
                                5 => Some(Act::BatchOpen),
                                6 => Some(Act::SendTo(false)),
                                7 => Some(Act::SendTo(true)),
                                _ => None,
                            };
                            if let Some(a) = a {
                                self.apply(ctx, a);
                            }
                        }
                        win::ShellPick::Verb(verb) => {
                            let a = match verb.as_str() {
                                "rename" => Some(Act::StartRename),
                                "delete" => Some(Act::Delete),
                                "cut" => Some(Act::Copy(true)),
                                "copy" => Some(Act::Copy(false)),
                                _ => None,
                            };
                            if let Some(a) = a {
                                self.apply(ctx, a);
                            }
                        }
                    }
                }
                #[cfg(not(windows))]
                let _ = (v, items);
            }
            Act::Props => {
                let v = self.selection(self.active);
                let t = v.first().cloned().or_else(|| self.cur_dir(self.active));
                if let Some(_p) = t.filter(|d| d != Path::new(fsx::PC)) {
                    #[cfg(windows)]
                    win::properties(&_p);
                    // Mac: Finder 의 "정보 가져오기" 창
                    #[cfg(target_os = "macos")]
                    {
                        // 경로는 명령문에 끼워 넣지 않고 인자로 넘긴다 (이름에 따옴표·줄바꿈이 있어도 안전)
                        let run = std::process::Command::new("osascript")
                            .args([
                                "-e",
                                "on run argv",
                                "-e",
                                "tell application \"Finder\"",
                                "-e",
                                "open information window of (POSIX file (item 1 of argv) as alias)",
                                "-e",
                                "activate",
                                "-e",
                                "end tell",
                                "-e",
                                "end run",
                            ])
                            .arg(&_p)
                            .spawn();
                        if run.is_err() {
                            self.notice = Some(Notice {
                                text: "정보 창을 열지 못했습니다".into(),
                                bad: true,
                                retry: None,
                            });
                        }
                    }
                    #[cfg(not(any(windows, target_os = "macos")))]
                    {
                        self.notice = Some(Notice {
                            text: "속성 창은 Windows 와 Mac 에서만 됩니다".into(),
                            bad: false,
                            retry: None,
                        });
                    }
                }
            }
            Act::SelectOnly(p, path) => {
                self.active = p;
                if let Some(pp) = self.panes.get_mut(&p) {
                    let t = pp.tab();
                    if !t.sel.contains(&path) {
                        t.cursor = t.shown.iter().position(|&i| t.entries[i].path == path);
                        t.anchor = t.cursor;
                        t.sel = [path].into_iter().collect();
                    }
                }
            }
            Act::Move(k, shift) => {
                if let Some(pp) = self.panes.get_mut(&self.active) {
                    let t = pp.tab();
                    let n = t.shown.len();
                    if n > 0 {
                        let page = ((t.view_h / ROW_H) as usize).max(2) - 1;
                        let new = match (t.cursor, k) {
                            (None, 3) => n - 1,
                            (None, _) => 0,
                            (Some(c), 0) => c.saturating_sub(1),
                            (Some(c), 1) => (c + 1).min(n - 1),
                            (_, 2) => 0,
                            (_, 3) => n - 1,
                            (Some(c), 4) => c.saturating_sub(page),
                            (Some(c), _) => (c + page).min(n - 1),
                        };
                        if shift {
                            let a = t.anchor.unwrap_or(new).min(n - 1);
                            t.sel = (a.min(new)..=a.max(new))
                                .map(|i| t.entries[t.shown[i]].path.clone())
                                .collect();
                            t.anchor = Some(a);
                        } else {
                            t.sel = [t.entries[t.shown[new]].path.clone()].into_iter().collect();
                            t.anchor = Some(new);
                        }
                        t.cursor = Some(new);
                        t.want = Some(new);
                    }
                }
            }
            Act::NextTab(d) => {
                if let Some(pp) = self.panes.get_mut(&self.active) {
                    let n = pp.tabs.len() as i32;
                    pp.cur = (pp.cur as i32 + d).rem_euclid(n) as usize;
                    pp.err = None;
                }
                self.refresh_shown(ctx, self.active);
            }
            Act::NextPane(d) => {
                let v = self.tree.pane_list();
                if let Some(i) = v.iter().position(|p| *p == self.active) {
                    self.active = v[(i as i32 + d).rem_euclid(v.len() as i32) as usize];
                }
            }
            Act::FavAdd => {
                if let Some(d) = self.cur_dir(self.active) {
                    if !self.favorites.contains(&d) {
                        self.favorites.push(d.clone());
                        self.notice = Some(Notice {
                            text: format!("즐겨찾기에 추가: {}", d.display()),
                            bad: false,
                            retry: None,
                        });
                    }
                }
            }
            Act::FavDel(i) => {
                if i < self.favorites.len() {
                    self.favorites.remove(i);
                }
            }
            Act::IndexRebuild => {
                let c = ctx.clone();
                self.index_start(true, move || c.request_repaint());
            }
            Act::TreeRefresh => {
                // 읽어 둔 것을 버리면, 트리를 그릴 때 펼쳐져 있는 폴더부터 다시 읽는다
                self.tree_kids.clear();
                self.tree_wait.clear();
            }
            Act::FavOrganize => {
                self.fav_edit = Some(FavEdit {
                    list: self.favorites.clone(),
                    orig: self.favorites.clone(),
                    sel: None,
                });
            }
            Act::FavSet(mut list) => {
                // 구성 창이 열려 있는 동안 따로 추가된 즐겨찾기(Ctrl+D 등)는 잃지 않고 끝에 붙임
                if let Some(fe) = &self.fav_edit {
                    for f in &self.favorites {
                        if !fe.orig.contains(f) && !list.contains(f) {
                            list.push(f.clone());
                        }
                    }
                }
                self.favorites = list;
                self.fav_edit = None;
            }
            Act::MoveTab(p, from, to) => {
                if let Some(pp) = self.panes.get_mut(&p) {
                    if from < pp.tabs.len() && to < pp.tabs.len() && from != to {
                        pp.tabs.swap(from, to);
                        if pp.cur == from {
                            pp.cur = to;
                        } else if pp.cur == to {
                            pp.cur = from;
                        }
                    }
                }
            }
            Act::ShortcutAsk => {
                self.shortcut_input = Some(String::new());
            }
            Act::ShortcutMake(name) => {
                let name: String = name.trim().chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
                if !name.is_empty() {
                    // 배치 메뉴의 "저장한 배치" 와 섞이지 않게 따로 둔다 (2.5 와 같게): 거기서 지워 바로가기가 말없이 망가지는 일이 없도록
                    let made = self.write_layout(&data_dir().join("상태"), &name);
                    let text = match made {
                        None => Err("상태를 저장하지 못했습니다".to_string()),
                        Some(_f) => {
                            #[cfg(windows)]
                            {
                                let e = setup::state_shortcut(&name, &_f);
                                if e.is_empty() {
                                    Ok(())
                                } else {
                                    Err(format!("바로가기를 만들지 못했습니다: {e}"))
                                }
                            }
                            #[cfg(not(windows))]
                            Err("바탕 화면 바로가기는 Windows 에서만 만들 수 있습니다 (상태는 저장했습니다)".to_string())
                        }
                    };
                    self.notice = Some(match text {
                        Ok(()) => Notice {
                            text: format!(
                                "바탕 화면에 \"N-dir - {name}\" 바로가기를 만들었습니다. 이 바로가기로 열면 지금의 창 배치와 폴더로 시작합니다"
                            ),
                            bad: false,
                            retry: None,
                        },
                        Err(e) => Notice {
                            text: e,
                            bad: true,
                            retry: None,
                        },
                    });
                }
            }
            Act::ToggleHidden => {
                self.show_hidden = !self.show_hidden;
                let sh = self.vo();
                for pp in self.panes.values_mut() {
                    let f = pp.filter.clone();
                    for t in pp.tabs.iter_mut() {
                        t.refresh(&f, sh);
                    }
                }
            }
            Act::ToggleTree => {
                self.show_tree = !self.show_tree;
            }
            Act::TreeToggle(p) => {
                if !self.tree_open.remove(&p) {
                    self.tree_open.insert(p.clone());
                    self.tree_load(ctx, p);
                }
            }
            Act::FolderSizes => {
                if let Some(pp) = self.panes.get_mut(&self.active) {
                    let t = pp.tab();
                    let (id, dirs): (u64, Vec<PathBuf>) = (
                        t.id,
                        t.entries
                            .iter()
                            .filter(|e| e.dir && !t.dsized.contains(&e.path))
                            .map(|e| e.path.clone())
                            .collect(),
                    );
                    if t.path != Path::new(fsx::PC) && !dirs.is_empty() {
                        self.size_cancel.store(true, Ordering::Relaxed);
                        self.size_cancel = Arc::new(AtomicBool::new(false));
                        let (tx, cancel, c2) = (self.size_tx.clone(), self.size_cancel.clone(), ctx.clone());
                        self.notice = Some(Notice {
                            text: format!("폴더 {}개의 크기를 계산하는 중…", dirs.len()),
                            bad: false,
                            retry: None,
                        });
                        std::thread::spawn(move || {
                            for d in dirs {
                                if cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                let mut sk = 0;
                                let n = extra::dir_size(&d, &mut sk, &cancel);
                                let _ = tx.send((id, d, n, sk));
                                c2.request_repaint();
                            }
                            let _ = tx.send((id, PathBuf::new(), 0, 0));
                            c2.request_repaint();
                        });
                    }
                }
            }
            Act::CopyPath => {
                let v = self.selection(self.active);
                let v = if v.is_empty() {
                    self.cur_dir(self.active).into_iter().collect()
                } else {
                    v
                };
                if !v.is_empty() {
                    ctx.copy_text(
                        v.iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                    self.notice = Some(Notice {
                        text: format!("경로 {}개를 복사함", v.len()),
                        bad: false,
                        retry: None,
                    });
                }
            }
            Act::InvertSel => {
                if let Some(pp) = self.panes.get_mut(&self.active) {
                    let t = pp.tab();
                    t.sel = t
                        .shown
                        .iter()
                        .map(|&i| t.entries[i].path.clone())
                        .filter(|p| !t.sel.contains(p))
                        .collect();
                }
            }
            Act::Zoom(d) => {
                self.zoom = if d == 0 {
                    1.0
                } else {
                    (self.zoom + d as f32 * 0.1).clamp(0.7, 2.0)
                };
                ctx.set_zoom_factor(self.zoom);
            }
            // 찾기 창 열기. FindOpen = 디스크 전체에서, FindIn(폴더) = 그 폴더 아래에서만
            Act::Tool(t) => self.tool_act(ctx, t),
            Act::FindOpen | Act::FindIn(_) => {
                let (root, here) = match a {
                    Act::FindIn(p) => (p, true),
                    _ => (self.cur_dir(self.active).unwrap_or_else(home), false),
                };
                // 색인이 없거나 5분 넘게 묵었으면 뒤에서 다시 만든다 (쓰던 색인은 새것이 올 때까지 그대로 씀)
                if self.index.as_ref().is_none_or(|ix| index::now() - ix.built > 300) {
                    let c = ctx.clone();
                    self.index_start(false, move || c.request_repaint());
                }
                match &mut self.find {
                    Some(f) => {
                        f.open = true;
                        f.focus = true;
                        if !f.running {
                            f.root = root;
                            f.here = here;
                        }
                    }
                    None => {
                        self.find = Some(Find {
                            limit_n: FIND_LIMIT,
                            again: false,
                            query: String::new(),
                            root,
                            here,
                            scope: String::new(),
                            last_key: Default::default(),
                            typed: None,
                            total: 0,
                            results: vec![],
                            skipped: vec![],
                            missed: 0,
                            running: false,
                            limit: false,
                            cancel: Arc::new(AtomicBool::new(false)),
                            rx: None,
                            open: true,
                            focus: true,
                            need_enter: false,
                        })
                    }
                }
            }
            Act::Reveal(p) => {
                if let Some(par) = p.parent().map(Path::to_path_buf) {
                    let a = self.active;
                    if let Some(pp) = self.panes.get_mut(&a) {
                        pp.tab().select_after = Some(p);
                    }
                    self.nav(ctx, a, par, true);
                }
            }
            Act::Focus(k) => {
                self.focus = Some((self.active, k));
            }
            Act::FilterToggle => {
                let a = self.active;
                let has = self.panes.get(&a).map_or(false, |pp| !pp.filter.is_empty());
                if has {
                    if let Some(pp) = self.panes.get_mut(&a) {
                        pp.filter.clear();
                    }
                } else {
                    self.focus = Some((a, 2));
                }
            }
            Act::Help => {
                self.help = !self.help;
            }
            Act::Quit => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Act::Fullscreen => {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            Act::OpenOutside => {
                let v = self.selection(self.active);
                let d = v.iter().find_map(|p| folder_of(p)).or_else(|| self.cur_dir(self.active)); // 폴더 바로가기는 가리키는 폴더로
                if let Some(d) = d.filter(|d| d != Path::new(fsx::PC)) {
                    sys::open(d);
                }
            }
            Act::NewTabAt => {
                let v = self.selection(self.active);
                for d in v.iter().filter_map(|p| folder_of(p)).take(10) {
                    // 폴더 바로가기는 가리키는 폴더로
                    self.next_tab += 1;
                    let id = self.next_tab;
                    if let Some(pp) = self.panes.get_mut(&self.active) {
                        pp.tabs.push(Tab::new(id, d, Sort::default()));
                        pp.cur = pp.tabs.len() - 1;
                    }
                }
            }
            Act::Mail => {
                sys::open(format!("mailto:{CONTACT}?subject=N-dir%20{VERSION}"));
            }
            Act::Split(p, side) => {
                if let Some(path) = self.cur_dir(p) {
                    self.push_undo();
                    let id = self.new_pane(vec![(path, Sort::default())], 0);
                    self.tree.split(p, id, side, false);
                    self.saved_tree = None;
                    self.active = id;
                }
            }
            Act::AddEdge(side) => {
                self.push_undo();
                let id = self.new_pane(vec![(PathBuf::from(fsx::PC), Sort::default())], 0);
                self.tree.add_edge(id, side, false);
                self.saved_tree = None;
                self.active = id;
            }
            Act::DragPane(p) => {
                self.pane_drag = Some(p);
                self.active = p;
            }
            Act::Copy(cut) => {
                let v = self.selection(self.active);
                if !v.is_empty() {
                    self.clip_seq += 1;
                    let n = v.len();
                    #[cfg(windows)]
                    win::clip_set(&v, cut);
                    #[cfg(not(windows))]
                    ctx.copy_text(
                        v.iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ); // 글자로도 올려 두어야 붙여넣기 키가 전달됨
                    self.clip = Some(Clip {
                        paths: v,
                        cut,
                        seq: self.clip_seq,
                    });
                    self.notice = Some(Notice {
                        text: format!(
                            "{n}개 {}",
                            if cut {
                                "잘라냄 — 붙여 넣을 곳에서 Ctrl+V"
                            } else {
                                "복사함"
                            }
                        ),
                        bad: false,
                        retry: None,
                    });
                }
            }
            Act::Paste => {
                if let Some(dest) = self.cur_dir(self.active).filter(|d| d != Path::new(fsx::PC)) {
                    if fsx::split_zip(&dest).is_some() {
                        self.notice = Some(Notice {
                            text: "ZIP 안에는 붙여 넣을 수 없습니다 (읽기 전용)".into(),
                            bad: true,
                            retry: None,
                        });
                        return;
                    }
                    // 탐색기에서 복사한 파일도 받음: 운영체제 클립보드를 먼저 보고, 우리가 올린 것과 같으면 안쪽 기록(번호)을 씀
                    #[cfg(windows)]
                    let os = win::clip_get();
                    #[cfg(not(windows))]
                    let os: Option<(Vec<PathBuf>, bool)> = None;
                    let job = match (&self.clip, os) {
                        (Some(c), Some((p, _))) if c.paths == p => Some((c.paths.clone(), c.cut, Some(c.seq))),
                        (_, Some((p, cut))) => Some((p, cut, None)),
                        (Some(c), None) => Some((c.paths.clone(), c.cut, Some(c.seq))),
                        (None, None) => None,
                    };
                    if let Some((srcs, cut, seq)) = job {
                        self.run_transfer(ctx, srcs, dest, cut, seq);
                    } else {
                        // 파일이 아니면: 클립보드의 그림이나 글을 새 파일로 저장
                        #[cfg(windows)]
                        {
                            let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
                            let made = if let Some((w, h, px)) = win::clip_image() {
                                let f = ops::free_name(&dest, &format!("클립보드 그림_{stamp}.png"), "");
                                image::save_buffer(&f, &px, w, h, image::ExtendedColorType::Rgba8)
                                    .ok()
                                    .map(|_| f)
                            } else if let Some(t) = win::clip_text() {
                                let f = ops::free_name(&dest, &format!("클립보드 글_{stamp}.txt"), "");
                                std::fs::write(&f, t.replace("\r\n", "\n").replace('\n', "\r\n"))
                                    .ok()
                                    .map(|_| f)
                            } else {
                                None
                            };
                            if let Some(f) = made {
                                self.notice = Some(Notice {
                                    text: format!(
                                        "클립보드 내용을 파일로 저장함: {}",
                                        f.file_name().unwrap_or_default().to_string_lossy()
                                    ),
                                    bad: false,
                                    retry: None,
                                });
                                self.reload_dirs(ctx, &[dest.clone()], &[f]);
                            }
                        }
                    }
                }
            }
            Act::Retry => {
                if let Some(Notice {
                    retry: Some((srcs, dest, cut)),
                    ..
                }) = self.shown.take().map(|s| s.0)
                {
                    let seq = self.clip.as_ref().map(|c| c.seq);
                    self.run_transfer(ctx, srcs, dest, cut, seq);
                }
            }
            #[cfg(windows)]
            Act::Delete => {
                let v = self.selection(self.active);
                if !v.is_empty() {
                    self.no_undo("삭제");
                    if !win::shell_delete(&v, true) {
                        self.notice = Some(Notice {
                            text: "삭제를 취소했거나 일부를 지우지 못했습니다 — 남은 항목은 그대로 있습니다".into(),
                            bad: true,
                            retry: None,
                        });
                    }
                    let dirs: Vec<PathBuf> = v
                        .iter()
                        .filter_map(|f| f.parent().map(Path::to_path_buf))
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    self.reload_dirs(ctx, &dirs, &[]);
                }
            }
            #[cfg(not(windows))]
            Act::Delete => {
                let v = self.selection(self.active);
                if !v.is_empty() {
                    let (tx, c2) = (self.op_tx.clone(), ctx.clone());
                    self.running += 1;
                    std::thread::spawn(move || {
                        let out = ops::to_trash(&v);
                        let _ = tx.send(OpDone {
                            cut: None,
                            what: "삭제",
                            dest: None,
                            out,
                        });
                        c2.request_repaint();
                    });
                }
            }
            Act::StartRename => {
                if let Some(p) = self.selection(self.active).first() {
                    let text = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    self.rename = Some(Rename {
                        tab: self.tab_id(),
                        path: p.clone(),
                        text,
                        focus: true,
                    });
                }
            }
            // 같은 화면에서 이미 저장하고 옆 파일로 넘어갔으면 할 일이 없다
            Act::CommitRename(path, _) if self.rename.as_ref().is_none_or(|r| r.path != path) => {}
            Act::CommitRename(path, name) => {
                self.rename = None;
                match ops::rename(&path, &name) {
                    Ok(to) => {
                        self.renamed = None;
                        self.rename_ok();
                        self.renamed_undo(vec![(path.clone(), to.clone())]);
                        // 활성 창이 그사이 바뀌었을 수 있으므로(탭 전환, 다른 창 누르기) 그 파일을 고르고 있던 탭을 찾아 고친다
                        for t in self.panes.values_mut().flat_map(|p| p.tabs.iter_mut()) {
                            if t.sel.remove(&path) {
                                t.sel.insert(to.clone());
                                t.follow = Some(to.clone());
                            }
                        }
                        if let Some(par) = to.parent() {
                            self.reload_dirs(ctx, &[par.to_path_buf()], &[]);
                        }
                    }
                    Err(e) => {
                        self.notice = Some(Notice {
                            text: format!("이름을 바꾸지 못했습니다: {e}"),
                            bad: true,
                            retry: None,
                        })
                    }
                }
            }
            Act::RenameStep(d) => {
                let Some((path, text)) = self.rename.as_ref().map(|r| (r.path.clone(), r.text.clone())) else {
                    return;
                };
                let Some(t) = self.panes.get_mut(&self.active).map(|p| p.tab()) else {
                    return;
                };
                if self.rename.as_ref().is_some_and(|r| r.tab != t.id) {
                    return; // 그사이 탭이 바뀜: 저장하고 끝내는 쪽(frame.rs)에 맡긴다
                }
                let Some(i) = t.shown.iter().position(|&k| t.entries[k].path == path) else {
                    return;
                };
                let Some(j) = i.checked_add_signed(d as isize).filter(|&j| j < t.shown.len()) else {
                    return; // 맨 위·맨 아래: 고치던 이름을 그대로 둔다
                };
                match ops::rename(&path, &text) {
                    Ok(to) => {
                        self.rename_ok();
                        self.renamed_undo(vec![(path.clone(), to.clone())]);
                        let Some(t) = self.panes.get_mut(&self.active).map(|p| p.tab()) else {
                            return;
                        };
                        if to != path {
                            // 차례는 그대로 두고 이 줄만 고친다. 여기서 다시 정렬하면 다음에 갈 파일이 뒤바뀐다
                            t.renamed(t.shown[i], to);
                            self.renamed = Some(t.path.clone());
                        }
                        let e = &t.entries[t.shown[j]];
                        self.rename = Some(Rename {
                            tab: t.id,
                            path: e.path.clone(),
                            text: e.name.clone(),
                            focus: true,
                        });
                        t.sel = [e.path.clone()].into_iter().collect();
                        (t.anchor, t.cursor) = (Some(j), Some(j));
                        ctx.memory_mut(|m| m.interrupt_ime());
                    }
                    // 저장하지 못했으면 옮겨 가지 않고, 고치던 이름을 그대로 두어 다시 고치게 한다
                    Err(e) => {
                        // 다음 파일에 쓰려고 미리 친 글자가 이 파일 이름에 붙지 않게 버린다(뗀 키는 남겨 눌린 채로 굳지 않게)
                        self.held.retain(|e| matches!(e, egui::Event::Key { pressed: false, .. }));
                        self.notice = Some(Notice {
                            text: format!("이름을 바꾸지 못했습니다: {e}"),
                            bad: true,
                            retry: None,
                        })
                    }
                }
            }
            Act::NewFolder => {
                if let Some(dir) = self.cur_dir(self.active).filter(|d| d != Path::new(fsx::PC)) {
                    match ops::new_folder(&dir) {
                        Ok(p) => {
                            self.no_undo("새로 만들기");
                            self.reload_dirs(ctx, &[dir], &[p.clone()]);
                            self.rename = Some(Rename {
                                tab: self.tab_id(),
                                text: p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                                path: p,
                                focus: true,
                            });
                        }
                        Err(e) => {
                            self.notice = Some(Notice {
                                text: format!("폴더를 만들지 못했습니다: {e}"),
                                bad: true,
                                retry: None,
                            })
                        }
                    }
                }
            }
            Act::SelectAll => {
                if let Some(pp) = self.panes.get_mut(&self.active) {
                    let t = pp.tab();
                    t.sel = t.shown.iter().map(|&i| t.entries[i].path.clone()).collect();
                }
            }
            Act::OpenSel => {
                let v = self.selection(self.active);
                if v.len() == 1 && !v[0].is_dir() && (fsx::split_zip(&v[0]).is_some()) {
                    let p = v[0].clone();
                    let isdir = self.panes.get(&self.active).map_or(false, |pp| {
                        pp.tabs[pp.cur.min(pp.tabs.len() - 1)]
                            .entries
                            .iter()
                            .any(|e| e.path == p && e.dir)
                    });
                    if isdir {
                        let a = self.active;
                        self.nav(ctx, a, p, true);
                    } else {
                        self.apply(ctx, Act::Open(p));
                    }
                } else if v.len() == 1 && v[0].is_dir() {
                    let a = self.active;
                    self.nav(ctx, a, v[0].clone(), true);
                } else if let Some(dir) = v.first().filter(|_| v.len() == 1).and_then(|p| link_dir(p)) {
                    // 폴더를 가리키는 바로가기는 이 창에서 그 폴더로 (2.5 와 같게)
                    let a = self.active;
                    self.nav(ctx, a, dir, true);
                } else {
                    if v.len() > 10 {
                        self.notice = Some(Notice {
                            text: format!("한 번에 10개까지만 엽니다. 고른 {}개 가운데 앞의 10개를 열었습니다", v.len()),
                            bad: true,
                            retry: None,
                        });
                    }
                    for p in v.into_iter().take(10) {
                        open_file(p);
                    }
                }
            }
            Act::Activate(p) => self.active = p,
            Act::Nav(p, path) => {
                self.active = p;
                let old = self.cur_dir(p);
                let new = fsx::clean(&path);
                self.nav(ctx, p, path, true);
                if let Some(o) = old {
                    self.sync_others(ctx, p, &o, &new);
                }
            }
            Act::Reload(p) => {
                self.icons.forget_own();
                if let Some(pp) = self.panes.get_mut(&p) {
                    let path = pp.tab().path.clone();
                    self.nav(ctx, p, path, false);
                }
            }
            Act::Up(p) => {
                if let Some(pp) = self.panes.get_mut(&p) {
                    let cur = pp.tab().path.clone();
                    if cur != Path::new(fsx::PC) {
                        let up = cur
                            .parent()
                            .filter(|u| !u.as_os_str().is_empty())
                            .map(Path::to_path_buf)
                            .unwrap_or_else(|| PathBuf::from(fsx::PC));
                        self.nav(ctx, p, up.clone(), true);
                        self.sync_others(ctx, p, &cur, &up);
                    }
                }
            }
            Act::Back(p) | Act::Fwd(p) => {
                let back = matches!(a, Act::Back(_));
                if let Some(pp) = self.panes.get_mut(&p) {
                    let t = pp.tab();
                    let to = if back {
                        t.hpos.checked_sub(1)
                    } else if t.hpos + 1 < t.hist.len() {
                        Some(t.hpos + 1)
                    } else {
                        None
                    };
                    if let Some(i) = to {
                        t.hpos = i;
                        let path = t.hist[i].clone();
                        self.nav(ctx, p, path, false);
                    }
                }
            }
            Act::NewTab(p) => {
                self.next_tab += 1;
                let id = self.next_tab;
                if let Some(pp) = self.panes.get_mut(&p) {
                    let (path, sort) = {
                        let t = pp.tab();
                        (t.path.clone(), t.sort)
                    };
                    let at = pp.cur + 1;
                    pp.tabs.insert(at, Tab::new(id, path, sort));
                    pp.cur = at;
                }
            }
            Act::SelTab(p, i) => {
                self.active = p;
                if let Some(pp) = self.panes.get_mut(&p) {
                    if i < pp.tabs.len() {
                        pp.cur = i;
                        pp.err = None;
                    }
                }
                self.refresh_shown(ctx, p);
            }
            Act::CloseTab(p, i) => {
                let i = if i == usize::MAX {
                    self.panes.get(&p).map_or(0, |pp| pp.cur)
                } else {
                    i
                };
                if self.panes.get(&p).map_or(false, |pp| pp.tabs.len() == 1) {
                    self.apply(ctx, Act::ClosePane(p));
                } else if let Some(pp) = self.panes.get_mut(&p) {
                    if pp.tabs.len() > 1 && i < pp.tabs.len() {
                        let t = pp.tabs.remove(i);
                        pp.closed.push((t.path, t.sort));
                        if pp.cur > i || pp.cur >= pp.tabs.len() {
                            pp.cur = pp.cur.saturating_sub(1);
                        }
                        pp.err = None;
                    }
                }
            }
            Act::ReopenTab(p) => {
                self.next_tab += 1;
                let id = self.next_tab;
                if let Some(pp) = self.panes.get_mut(&p) {
                    if let Some((path, sort)) = pp.closed.pop() {
                        pp.tabs.push(Tab::new(id, path, sort));
                        pp.cur = pp.tabs.len() - 1;
                    }
                }
            }
            Act::ClosePane(p) => {
                if self.tree.pane_list().len() > 1 {
                    self.push_undo();
                    self.tree.remove(p);
                    self.saved_tree = None;
                    if self.active == p {
                        self.active = self.tree.pane_list()[0];
                    }
                }
            }
            Act::Open(path) => {
                // 폴더를 가리키는 바로가기는 이 창에서 그 폴더로 (2.5 와 같게)
                if let Some(dir) = link_dir(&path) {
                    let a = self.active;
                    self.nav(ctx, a, dir, true);
                } else if path
                    .extension()
                    .map_or(false, |x| x.to_string_lossy().to_lowercase() == "zip")
                    && path.is_file()
                {
                    let a = self.active;
                    self.nav(ctx, a, path, true);
                }
                // ZIP 은 폴더처럼 들어감
                else if !path.exists() && fsx::split_zip(&path).is_some() {
                    // 큰 파일은 푸는 데 오래 걸리므로 다른 스레드에서 풀어 연다
                    let (tx, c2) = (self.op_tx.clone(), ctx.clone());
                    self.running += 1;
                    let ctl = Arc::new(ops::Ctl::default());
                    ctl.uncounted.store(true, Ordering::Relaxed);
                    self.ctl = Some(ctl.clone());
                    self.ctls.push(ctl.clone());
                    std::thread::spawn(move || {
                        let mut out = ops::Outcome::default();
                        match fsx::zip_extract_one(&path, &ctl) {
                            Ok(tmp) => open_file(tmp),
                            Err(_) if ctl.cancel.load(Ordering::Relaxed) => out.cancelled = true,
                            Err(e) => out.failed.push((path, e)),
                        }
                        let _ = tx.send(OpDone {
                            cut: None,
                            what: OPEN_ZIPPED,
                            dest: None,
                            out,
                        });
                        c2.request_repaint();
                    });
                } else {
                    open_file(path);
                }
            }
            Act::SortBy(p, col) => {
                let sh = self.vo();
                if let Some(pp) = self.panes.get_mut(&p) {
                    let f = pp.filter.clone();
                    let t = pp.tab();
                    t.sort = t.sort.click(col);
                    t.refresh(&f, sh);
                }
            }
            Act::Refilter(p) => {
                let sh = self.vo();
                if let Some(pp) = self.panes.get_mut(&p) {
                    let f = pp.filter.clone();
                    pp.tab().refresh(&f, sh);
                }
            } // 선택은 경로로 기억하므로 그대로 남음
            Act::ClearErr(p) => {
                if let Some(pp) = self.panes.get_mut(&p) {
                    pp.err = None;
                }
            }
            Act::Preset(k) => self.preset(k),
            Act::UndoFiles => {
                let at = self.undo.iter().rposition(|u| matches!(u, Undo::Files(_)));
                if let Some(u) = at.map(|i| self.undo.remove(i)) {
                    self.undo.push(u);
                    self.undo_files(ctx);
                }
            }
            Act::Undo => {
                while self.undo.pop_if(|u| matches!(u, Undo::Files(f) if f.tried)).is_some() {
                    self.undo_show = None;
                }
                if matches!(self.undo.last(), Some(Undo::Files(_))) {
                    self.undo_files(ctx);
                    return;
                }
                let text = if let Some(Undo::Layout(t, h, a)) = self.undo.pop() {
                    self.tree = t;
                    self.hidden = h;
                    self.active = a;
                    "창 배치를 되돌렸습니다"
                } else {
                    "되돌릴 것이 없습니다"
                };
                self.notice = Some(Notice {
                    text: text.into(),
                    bad: false,
                    retry: None,
                });
            }
        }
    }
}
