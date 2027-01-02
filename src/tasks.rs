//! 뒤에서 도는 일: 폴더 읽기 결과 받기, 복사·이동 실행과 마무리, 자동 새로 고침, 폴더 크기·찾기
use super::*;

impl App {
    /// 폴더 읽기를 다른 스레드에 맡김. 결과는 세대 번호가 맞을 때만 반영됨
    pub(crate) fn nav(&mut self, ctx: &egui::Context, pid: PaneId, path: PathBuf, record: bool) {
        let path = fsx::clean(&path);
        self.tools.typed.clear();
        let Some(p) = self.panes.get_mut(&pid) else { return };
        p.err = None;
        let t = p.tab();
        t.seq += 1;
        t.pending = Some((path.clone(), record));
        let (tx, tab, seq, ctx) = (self.tx.clone(), t.id, t.seq, ctx.clone());
        std::thread::spawn(move || {
            let (res, unread) = match fsx::scan_counted(&path) {
                Ok((v, n)) => (Ok(v), n),
                Err(e) => (Err(e), 0),
            };
            let real = res.is_ok() && path != Path::new(fsx::PC) && path.is_dir();
            let _ = tx.send(ScanMsg {
                tab,
                seq,
                path,
                record,
                res,
                unread,
                real,
            });
            ctx.request_repaint();
        });
    }
    pub(crate) fn receive(&mut self) {
        while let Ok(m) = self.rx.try_recv() {
            let show_hidden = self.vo();
            for p in self.panes.values_mut() {
                let filter = p.filter.clone();
                let Some(t) = p.tabs.iter_mut().find(|t| t.id == m.tab) else {
                    continue;
                };
                if t.seq != m.seq {
                    break;
                } // 늦게 도착한 옛 결과는 버림
                t.pending = None;
                match m.res {
                    Ok(v) => {
                        if m.record && t.path != m.path {
                            t.hist.truncate(t.hpos + 1);
                            t.hist.push(m.path.clone());
                            t.hpos = t.hist.len() - 1;
                        }
                        if t.path != m.path {
                            t.sel.clear();
                            t.anchor = None;
                            t.cursor = None;
                            t.want = None;
                            t.to_top = true;
                        }
                        t.path = m.path.clone();
                        t.entries = v;
                        t.loaded = true;
                        t.unread = m.unread;
                        t.real = m.real;
                        t.refresh(&filter, show_hidden);
                        let live: BTreeSet<&PathBuf> = t.entries.iter().map(|e| &e.path).collect();
                        t.sel = t.sel.iter().filter(|s| live.contains(s)).cloned().collect();
                        t.dsized.clear();
                        if let Some(f) = t.follow.take().filter(|f| t.sel.contains(f)) {
                            if let Some(i) = t.shown.iter().position(|&k| t.entries[k].path == f) {
                                (t.anchor, t.cursor, t.want) = (Some(i), Some(i), Some(i));
                            }
                        }
                        if let Some(want) = t.select_after.take() {
                            if let Some(i) = t.shown.iter().position(|&k| t.entries[k].path == want) {
                                t.sel = [want].into_iter().collect();
                                t.anchor = Some(i);
                                t.cursor = Some(i);
                                t.want = Some(i);
                            }
                        }
                    }
                    Err(e) => {
                        t.loaded = true;
                        p.err = Some((m.path.clone(), e));
                    } // 원래 위치는 그대로 둠
                }
                break;
            }
        }
    }

    /// 이름을 바꿀 항목이 목록에 보이지 않으면(필터에 가려진 새 폴더 등) 이름 바꾸기를 끝낸다.
    /// 남겨 두면 입력 칸은 없는데 방향키와 자동 새로 고침이 막힌다. 폴더를 읽는 중에는 아직 모르므로 기다린다
    pub(crate) fn drop_hidden_rename(&mut self) {
        // 입력 칸이 이미 떴던 것은 여기서 버리지 않는다: 탭을 바꾸는 등으로 사라지면 고친 이름을 저장하고 닫아야 한다(frame.rs)
        let Some(r) = self.rename.as_ref().filter(|r| r.focus) else {
            return;
        };
        let Some(pp) = self.panes.get(&self.active) else { return };
        let t = &pp.tabs[pp.cur.min(pp.tabs.len() - 1)];
        if t.pending.is_some() || t.shown.iter().any(|&i| t.entries[i].path == r.path) {
            return;
        }
        if t.entries.iter().any(|e| e.path == r.path) {
            let name = r.path.file_name().unwrap_or_default().to_string_lossy();
            self.notice = Some(Notice {
                text: format!("'{name}'은(는) 필터에 가려 보이지 않습니다. 필터를 지우면 나타납니다"),
                bad: true,
                retry: None,
            });
        }
        self.rename = None;
    }
    /// 이름 바꾸기가 됐으면 앞서 뜬 이름 바꾸기 실패 안내를 지운다
    pub(crate) fn rename_ok(&mut self) {
        let old = |n: &Notice| n.text.starts_with("이름을 바꾸지 못했습니다");
        self.notice.take_if(|n| old(n));
        self.shown.take_if(|s| old(&s.0));
    }
    /// 지금 쓰는 창의 보이는 탭 번호
    pub(crate) fn tab_id(&self) -> u64 {
        self.panes
            .get(&self.active)
            .map_or(0, |pp| pp.tabs[pp.cur.min(pp.tabs.len() - 1)].id)
    }
    pub(crate) fn cur_dir(&self, p: PaneId) -> Option<PathBuf> {
        self.panes
            .get(&p)
            .map(|pp| pp.tabs[pp.cur.min(pp.tabs.len() - 1)].path.clone())
    }
    pub(crate) fn selection(&self, p: PaneId) -> Vec<PathBuf> {
        self.panes
            .get(&p)
            .map(|pp| {
                let t = &pp.tabs[pp.cur.min(pp.tabs.len() - 1)];
                t.shown
                    .iter()
                    .map(|&i| &t.entries[i].path)
                    .filter(|q| t.sel.contains(*q))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
    /// 바꾼 이름을 되돌릴 수 있게 적는다 (그대로인 것은 뺀다)
    pub(crate) fn renamed_undo(&mut self, mut pairs: Vec<(PathBuf, PathBuf)>) {
        pairs.retain(|p| p.0 != p.1);
        if !pairs.is_empty() {
            self.push_files_undo(FileUndo {
                what: "이름 바꾸기",
                pairs,
                rename: true,
                skipped: 0,
                tried: false,
            });
        }
    }
    /// 맨 위에 있는 파일 작업을 되돌린다
    pub(crate) fn undo_files(&mut self, ctx: &egui::Context) {
        let note = |text: String, bad| Some(Notice { text, bad, retry: None });
        if self.running > 0 {
            self.notice = note("하던 작업이 끝난 뒤에 되돌릴 수 있습니다".into(), true);
            return;
        }
        let Some(Undo::Files(mut u)) = self.undo.pop_if(|u| matches!(u, Undo::Files(_))) else {
            return;
        };
        self.undo_show = None;
        if u.pairs.is_empty() {
            let why = if u.skipped > 0 {
                "기존 파일을 바꾸거나 폴더가 합쳐져 되돌릴 수 없습니다"
            } else {
                "되돌릴 수 없는 작업입니다"
            };
            let more = self.undo_more();
            self.notice = note(format!("{}: {why}{more}", u.what), true);
            return;
        }
        if !u.rename {
            let (tx, ctx) = (self.op_tx.clone(), ctx.clone());
            self.running += 1;
            drives::set_busy(true);
            let ctl = Arc::new(ops::Ctl::default());
            self.ctl = Some(ctl.clone());
            self.ctls.push(ctl.clone());
            let pairs = u.pairs.clone();
            self.undoing = Some(u);
            std::thread::spawn(move || {
                let out = ops::move_back(&pairs, &ctl);
                let _ = tx.send(OpDone {
                    cut: None,
                    what: UNDO_MOVE,
                    dest: None,
                    out,
                });
                ctx.request_repaint();
            });
            return;
        }
        let jobs: Vec<(PathBuf, String)> = u
            .pairs
            .iter()
            .map(|(old, now)| {
                (
                    now.clone(),
                    old.file_name().unwrap_or_default().to_string_lossy().into_owned(),
                )
            })
            .collect();
        let (made, bad) = ops::rename_back(&jobs);
        let mut dirs: Vec<PathBuf> = jobs.iter().filter_map(|j| j.0.parent().map(Path::to_path_buf)).collect();
        dirs.sort();
        dirs.dedup();
        self.reload_dirs(ctx, &dirs, &made);
        self.notice = match bad.first() {
            None => note(format!("{}개의 이름을 되돌렸습니다", made.len()), false),
            Some((i, e)) => note(
                format!(
                    "{} — {}: {e}{}",
                    not_undone(made.len(), bad.len()),
                    jobs[*i].0.file_name().unwrap_or_default().to_string_lossy(),
                    self.undo_more()
                ),
                true,
            ),
        };
        if !bad.is_empty() {
            u.pairs = bad.iter().map(|b| u.pairs[b.0].clone()).collect();
            self.keep_undo(u, true);
        }
    }
    /// 파일 작업은 다른 스레드에서. 끝나면 항목별 결과가 돌아온다
    pub(crate) fn run_transfer(
        &mut self,
        ctx: &egui::Context,
        srcs: Vec<PathBuf>,
        dest: PathBuf,
        cut: bool,
        clip_seq: Option<u64>,
    ) {
        let (tx, ctx) = (self.op_tx.clone(), ctx.clone());
        self.running += 1;
        drives::set_busy(true);
        let ctl = Arc::new(ops::Ctl::default());
        self.ctl = Some(ctl.clone());
        self.ctls.push(ctl.clone());
        self.dests.push(dest.clone());
        std::thread::spawn(move || {
            let job = lag::Job::start(if cut { "이동" } else { "복사" }, &srcs, &dest);
            let out = transfer_os(&srcs, &dest, cut, &ctl);
            job.finish(match () {
                _ if out.cancelled => "취소",
                _ if !out.failed.is_empty() => "일부 실패",
                _ => "완료",
            });
            #[cfg(windows)]
            if cut && clip_seq.is_none() && out.failed.is_empty() && !out.cancelled {
                win::clip_clear();
            }
            let _ = tx.send(OpDone {
                cut: if cut { clip_seq.or(Some(0)) } else { None },
                what: if cut { "이동" } else { "복사" },
                dest: Some(dest),
                out,
            });
            ctx.request_repaint();
        });
    }
    pub(crate) fn ops_done(&mut self, ctx: &egui::Context) {
        while let Ok(mut d) = self.op_rx.try_recv() {
            self.running = self.running.saturating_sub(1);
            drives::set_busy(self.running > 0);
            ctx.request_repaint(); // 작업 중이라 미뤄 둔 아이콘과 여유 공간을 읽게
            if let Some(i) = self.dests.iter().position(|x| d.dest.as_ref() == Some(x)) {
                self.dests.swap_remove(i);
            }
            if d.what == OPEN_ZIPPED {
                if self.running == 0 {
                    self.ctl = None;
                    self.ctls.clear();
                }
                let why = match d.out.failed.first() {
                    Some((_, e)) => format!("ZIP 안의 파일을 열지 못했습니다: {e}"),
                    None if d.out.cancelled => "ZIP 안의 파일 열기를 취소했습니다".into(),
                    None => continue,
                };
                self.notice = Some(Notice {
                    text: why,
                    bad: true,
                    retry: None,
                });
                continue;
            }
            // 다 끝난 것이 없어도 폴더 안의 일부는 옮겨졌을 수 있다
            let stuck = !d.out.failed.is_empty() || !d.out.left.is_empty();
            if d.what == UNDO_MOVE {
                // 되돌리지 못하고 남은 것은 다시 해 볼 수 있게 둔다
                if let Some(mut u) = self.undoing.take() {
                    u.pairs.retain(|p| !d.out.done.contains(&p.1));
                    self.keep_undo(u, !d.out.cancelled);
                }
            } else if d.what == "이동" && d.cut != Some(u64::MAX) {
                let real = d.out.done.iter().filter(|p| p.parent() != d.dest.as_deref()).count();
                if real > 0 {
                    self.push_files_undo(FileUndo {
                        what: d.what,
                        skipped: real.saturating_sub(d.out.moved.len()),
                        pairs: std::mem::take(&mut d.out.moved),
                        rename: false,
                        tried: false,
                    });
                } else if stuck {
                    self.no_undo(d.what);
                }
            } else if stuck || !d.out.done.is_empty() {
                self.no_undo(if d.what == "이동" { "끌어 넣기" } else { d.what });
            }
            // 잘라낸 목록은 "실제로 옮겨진 것"만 뺀다. 그 사이 사용자가 새로 복사했으면(번호가 다르면) 건드리지 않는다
            if let (Some(seq), Some(c)) = (d.cut, &mut self.clip) {
                if c.cut && c.seq == seq {
                    c.paths.retain(|p| !d.out.done.contains(p));
                    if c.paths.is_empty() {
                        self.clip = None;
                        #[cfg(windows)]
                        win::clip_clear();
                    } else {
                        #[cfg(windows)]
                        win::clip_set(&c.paths, true);
                    }
                }
            }
            let mut dirs: Vec<PathBuf> = d.dest.iter().cloned().collect();
            let back = d.out.made.iter().filter(|_| d.what == UNDO_MOVE);
            for p in d.out.done.iter().chain(d.out.failed.iter().map(|f| &f.0)).chain(back) {
                if let Some(par) = p.parent() {
                    if !dirs.contains(&par.to_path_buf()) {
                        dirs.push(par.to_path_buf());
                    }
                }
            }
            // 지금 읽으므로, 복사하는 동안 쌓인 '바뀜' 표시로 또 읽지 않는다
            self.dirty.retain(|p, _| !dirs.contains(p));
            self.reload_dirs(ctx, &dirs, &d.out.made);
            let (ok, ng, left) = (d.out.done.len(), d.out.failed.len(), d.out.left.len());
            if self.running == 0 {
                self.ctl = None;
                self.ctls.clear();
            }
            let again = |d: &OpDone| {
                d.dest.clone().filter(|_| d.what == "복사" || d.what == "이동").map(|dest| {
                    (
                        d.out
                            .failed
                            .iter()
                            .map(|f| f.0.clone())
                            .chain(d.out.left.iter().cloned())
                            .collect::<Vec<_>>(),
                        dest,
                        d.cut.is_some(),
                    )
                })
            };
            self.notice = Some(if d.out.cancelled {
                Notice {
                    text: format!("{} 취소됨 — {ok}개 완료, {}개는 그대로 남아 있습니다", d.what, left + ng),
                    bad: true,
                    retry: again(&d),
                }
            } else if ng == 0 && !d.out.notes.is_empty() {
                Notice {
                    text: format!(
                        "{ok}개 {} 완료 — 알림: {}{}",
                        d.what,
                        d.out.notes[0],
                        if d.out.notes.len() > 1 {
                            format!(" 외 {}건", d.out.notes.len() - 1)
                        } else {
                            String::new()
                        }
                    ),
                    bad: true,
                    retry: None,
                }
            } else if ng == 0 {
                Notice {
                    text: if d.what == UNDO_MOVE {
                        format!("{ok}개를 원래 자리로 되돌렸습니다")
                    } else {
                        format!("{ok}개 {} 완료", d.what)
                    },
                    bad: false,
                    retry: None,
                }
            } else {
                let why = &d.out.failed[0];
                let name = why.0.file_name().unwrap_or_default().to_string_lossy();
                Notice {
                    text: if d.what == UNDO_MOVE {
                        format!("{} — {name}: {}{}", not_undone(ok, ng), why.1, self.undo_more())
                    } else {
                        format!(
                            "{} {ok}개 완료, {ng}개 실패 — {name}: {}{}",
                            d.what,
                            why.1,
                            if ng > 1 { " 외" } else { "" }
                        )
                    },
                    bad: true,
                    retry: again(&d),
                }
            });
        }
    }
    /// 바뀐 폴더를 보고 있는 탭만 다시 읽음. select 가 있으면 새로 생긴 항목을 선택
    /// 자동 새로 고침: 각 창에 지금 열려 있는 폴더를 감시하다가, 안에서 무언가 생기거나 바뀌면 그 폴더를 다시 읽는다.
    /// 알림이 몰려올 때(큰 복사 등)는 잠잠해질 때까지 0.4초 기다리되 2초를 넘기지는 않는다.
    pub(crate) fn auto_refresh(&mut self, ctx: &egui::Context) {
        use notify::Watcher;
        if self.watcher.is_none() && self.watch_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel::<PathBuf>();
            let c2 = ctx.clone();
            let c3 = ctx.clone();
            drives::poll_dirs(self.polled.clone(), tx.clone(), move || {
                c3.request_repaint_after(std::time::Duration::from_millis(420))
            });
            self.watch_rx = Some(rx); // 감시기를 못 만들어도 다시 시도하지 않도록 먼저 채워 둠
            self.watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(ev) = res {
                    if !ev.kind.is_access() {
                        for p in ev.paths {
                            let _ = tx.send(p);
                        }
                        c2.request_repaint_after(std::time::Duration::from_millis(420));
                    }
                }
            })
            .ok();
        }
        let Some(w) = self.watcher.as_mut() else { return };
        let want: std::collections::HashSet<PathBuf> = self
            .tree
            .pane_list()
            .iter()
            .filter_map(|p| self.panes.get(p))
            .map(|pp| &pp.tabs[pp.cur.min(pp.tabs.len() - 1)])
            .filter(|t| t.real) // 읽을 때 확인해 둔 값 (여기서 디스크에 다시 묻지 않음)
            .map(|t| t.path.clone())
            .collect();
        for d in self.watched.difference(&want).cloned().collect::<Vec<_>>() {
            if !self.polled.lock().is_ok_and(|mut v| v.remove(&d)) {
                let _ = w.unwatch(&d);
            }
            self.watched.remove(&d);
            self.dirty.remove(&d);
        }
        for d in want.difference(&self.watched).cloned().collect::<Vec<_>>() {
            if drives::polled(&d) {
                if let Ok(mut v) = self.polled.lock() {
                    v.insert(d.clone());
                }
            } else {
                let _ = w.watch(&d, notify::RecursiveMode::NonRecursive);
            }
            self.watched.insert(d);
        } // 감시할 수 없는 곳(일부 네트워크 폴더)은 그냥 넘어감
        let now = ctx.input(|i| i.time);
        if let Some(rx) = &self.watch_rx {
            while let Ok(p) = rx.try_recv() {
                let dir = if self.watched.contains(&p) {
                    Some(p)
                } else {
                    p.parent().map(Path::to_path_buf).filter(|d| self.watched.contains(d))
                };
                if let Some(d) = dir {
                    self.dirty.entry(d).and_modify(|t| t.1 = now).or_insert((now, now));
                }
            }
        }
        // 복사해 넣는 중인 폴더는 끝난 뒤에 한 번만 읽는다. 쓰는 동안 거듭 읽으면 느린 디스크가 더 느려진다
        let held = |d: &Path| self.dests.iter().any(|x| d.starts_with(x));
        if self.dirty.keys().all(|d| held(d)) || self.rename.is_some() {
            return;
        } // 이름을 고치는 중에는 목록을 건드리지 않음
        let due: Vec<PathBuf> = self
            .dirty
            .iter()
            .filter(|(_, t)| now - t.1 >= 0.4 || now - t.0 >= 2.0)
            .filter(|(d, _)| !held(d))
            .map(|(d, _)| d.clone())
            .collect();
        for d in &due {
            self.dirty.remove(d);
        }
        if !due.is_empty() {
            self.reload_dirs(ctx, &due, &[]);
        }
        if !self.dirty.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
    /// 뒤에 있던 탭을 앞으로 꺼냈을 때: 감시는 보이는 탭만 하므로, 그사이 바뀐 것이 있을 수 있어 한 번 다시 읽는다
    pub(crate) fn refresh_shown(&mut self, ctx: &egui::Context, pid: PaneId) {
        let d = self
            .panes
            .get(&pid)
            .map(|pp| &pp.tabs[pp.cur.min(pp.tabs.len() - 1)])
            // 빈 목록은 드라이브가 빠져 비운 것일 수 있으므로 다시 읽어 본다
            .filter(|t| t.loaded && (t.real || t.entries.is_empty()))
            .map(|t| t.path.clone());
        if let Some(d) = d {
            self.reload_dirs(ctx, &[d], &[]);
        }
    }
    pub(crate) fn reload_dirs(&mut self, ctx: &egui::Context, dirs: &[PathBuf], select: &[PathBuf]) {
        let ids: Vec<PaneId> = self.panes.keys().copied().collect();
        for id in ids {
            let (mut go, active) = (None, id == self.active);
            if let Some(pp) = self.panes.get_mut(&id) {
                let cur = pp.cur.min(pp.tabs.len() - 1);
                for (i, t) in pp.tabs.iter_mut().enumerate() {
                    if !dirs.contains(&t.path) {
                        continue;
                    }
                    if i == cur {
                        // 다른 폴더를 여는 중이면 다시 읽지 않는다: 읽으면 그 이동이 취소된다
                        if t.pending.as_ref().is_none_or(|x| x.0 == t.path) {
                            go = Some(t.path.clone());
                        } else if self.watched.contains(&t.path) {
                            // 그 이동이 실패해 여기 남으면 자동 새로 고침이 다시 읽는다 (옮겨 가면 감시가 풀리며 지워진다)
                            self.dirty.insert(t.path.clone(), (0.0, 0.0));
                        }
                        if active && !select.is_empty() {
                            t.sel = select.iter().cloned().collect();
                        }
                    } else {
                        t.loaded = false;
                    }
                }
            }
            if let Some(path) = go {
                // 다른 폴더를 열지 못했다는 안내는 새로 고침으로 지우지 않는다
                let err = self.panes.get_mut(&id).and_then(|p| p.err.take()).filter(|e| e.0 != path);
                self.nav(ctx, id, path, false);
                if let (Some(e), Some(p)) = (err, self.panes.get_mut(&id)) {
                    p.err = Some(e);
                }
            }
        }
    }

    /// 파일 색인을 뒤에서 만든다. force 면 네트워크·Google Drive 도 바로 다시 훑는다(아니면 30분에 한 번). 이미 만드는 중이면 아무 일도 하지 않음
    pub(crate) fn index_start(&mut self, force: bool, wake: impl Fn() + Send + Sync + 'static) {
        index::spawn_build(
            search_drives,
            data_dir().join("index.bin"),
            self.index.clone(),
            force,
            self.index_count.clone(),
            self.index_busy.clone(),
            self.index_slow_count.clone(),
            self.index_slow_busy.clone(),
            self.index_tx.clone(),
            wake,
        );
    }

    pub(crate) fn tree_load(&mut self, ctx: &egui::Context, p: PathBuf) {
        if self.tree_kids.contains_key(&p) || !self.tree_wait.insert(p.clone()) {
            return;
        }
        self.tree_read(ctx, p);
    }
    /// 트리의 한 폴더를 다시 읽는다. 읽는 동안에는 전에 읽어 둔 것이 그대로 보인다
    pub(crate) fn tree_read(&self, ctx: &egui::Context, p: PathBuf) {
        let (tx, c2) = (self.tree_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut v: Vec<(String, PathBuf)> = fsx::scan(&p)
                .unwrap_or_default()
                .into_iter()
                .filter(|e| e.dir && !e.hidden)
                .map(|e| (e.name, e.path))
                .collect();
            if p != Path::new(fsx::PC) {
                v.sort_by(|a, b| fsx::natural(&a.0, &b.0));
            }
            let _ = tx.send((p, v));
            c2.request_repaint();
        });
    }
    /// 다른 스레드가 보낸 결과(트리, 폴더 크기, 찾기)를 받아 반영
    pub(crate) fn background(&mut self) {
        while let Ok((p, r)) = self.pv_rx.try_recv() {
            if let Some(pv) = &mut self.pv {
                if pv.path == p {
                    pv.body = match r {
                        Ok(_) => {
                            self.pv_ready = Some(r);
                            PvBody::Loading
                        }
                        Err(e) => PvBody::Error(e),
                    }
                }
            }
        }
        while let Ok((p, v)) = self.tree_rx.try_recv() {
            self.tree_wait.remove(&p);
            self.tree_kids.insert(p, v);
        }
        let mut skipped = 0;
        let mut done = false;
        while let Ok((id, path, size, sk)) = self.size_rx.try_recv() {
            if path.as_os_str().is_empty() {
                done = true;
                continue;
            }
            skipped += sk;
            for pp in self.panes.values_mut() {
                if let Some(t) = pp.tabs.iter_mut().find(|t| t.id == id) {
                    if let Some(e) = t.entries.iter_mut().find(|e| e.path == path) {
                        e.size = size;
                        t.dsized.insert(path.clone());
                    }
                }
            }
        }
        if done || skipped > 0 {
            let sh = self.vo();
            for pp in self.panes.values_mut() {
                let f = pp.filter.clone();
                for t in pp.tabs.iter_mut() {
                    if t.sort.col == 1 && !t.dsized.is_empty() {
                        t.refresh(&f, sh);
                    }
                }
            }
            self.notice = Some(if skipped > 0 {
                Notice {
                    text: format!("폴더 크기 계산: 읽지 못한 하위 폴더 {skipped}개는 빠져 있습니다"),
                    bad: true,
                    retry: None,
                }
            } else {
                Notice {
                    text: "폴더 크기 계산 완료".into(),
                    bad: false,
                    retry: None,
                }
            });
        }
        let mut got_ix = false;
        while let Ok(ix) = self.index_rx.try_recv() {
            self.index = Some(ix);
            got_ix = true;
        }
        // 색인이 새로 오면, 찾기 창에 쳐 둔 검색어로 다시 찾는다 (색인을 만드는 동안 친 검색어도 끝나면 바로 찾아짐)
        if got_ix {
            if let Some(f) = &mut self.find {
                if f.open && !f.query.trim().is_empty() {
                    f.typed = Some(std::time::Instant::now());
                }
            }
        }
        if let Some(f) = &mut self.find {
            if let Some(rx) = &f.rx {
                let mut got = false;
                for m in rx.try_iter() {
                    match m {
                        extra::FindMsg::Hits(v) => {
                            f.results.extend(v);
                            got = true;
                        }
                        extra::FindMsg::Skip(p) => {
                            if f.skipped.len() < 300 {
                                f.skipped.push(p)
                            }
                        }
                        extra::FindMsg::Missed(n) => f.missed += n,
                        extra::FindMsg::Total(n) => {
                            f.total = n;
                            f.limit = n > f.limit_n;
                        }
                        extra::FindMsg::Gone(v) => {
                            let gone: std::collections::HashSet<PathBuf> = v.into_iter().collect();
                            let n0 = f.results.len();
                            f.results.retain(|(p, _)| !gone.contains(p));
                            f.total = f.total.saturating_sub(n0 - f.results.len());
                        }
                        extra::FindMsg::Done => f.running = false,
                    }
                }
                // 최신 파일부터. 많으면 최신 limit_n 개만 남긴다 (디스크 전체를 찾으면 수십만 개가 걸릴 수 있다)
                if got {
                    f.results.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                    if f.results.len() > f.limit_n {
                        f.results.truncate(f.limit_n);
                        f.limit = true;
                    }
                }
            }
        }
    }
}

/// 찾기·색인 대상 드라이브: (빠른 것, 느린 것). 느린 것 = 네트워크 드라이브와 Google Drive(파일이 클라우드에 있어 훑기가 느림).
/// 색인은 빠른 것을 먼저 훑어 쓰게 하고, 느린 것은 그 뒤에 훑어 붙인다
pub(crate) fn search_drives() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut fast, mut slow) = (vec![], vec![]);
    for p in fsx::scan(Path::new(fsx::PC)).unwrap_or_default().into_iter().map(|e| e.path) {
        #[cfg(windows)]
        if win::is_remote(&p) || win::volume_label(&p).to_lowercase().contains("google drive") {
            slow.push(p);
            continue;
        }
        fast.push(p);
    }
    // 시험용: 느린 드라이브 흉내 (스크립트로 돌릴 때만)
    if std::env::var_os("NDIR_SCRIPT").is_some() {
        if let Some(p) = std::env::var_os("NDIR_SLOW") {
            slow.push(PathBuf::from(p));
        }
    }
    (fast, slow)
}
/// 디스크 전체를 직접 훑을 때의 대상: 빠른 드라이브 먼저, 느린 드라이브는 뒤에
pub(crate) fn all_drives() -> Vec<PathBuf> {
    let (mut fast, slow) = search_drives();
    fast.extend(slow);
    fast
}
/// 되돌리지 못한 것이 있을 때의 말
fn not_undone(ok: usize, ng: usize) -> String {
    match (ok, ng) {
        (0, 1) => "되돌리지 못했습니다".into(),
        (0, _) => format!("{ng}개를 되돌리지 못했습니다"),
        _ => format!("{ok}개는 되돌리고 {ng}개는 되돌리지 못했습니다"),
    }
}
