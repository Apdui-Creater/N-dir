//! 옆·아래 칸: 폴더 트리, 미리보기, 맨 아래 상태 표시줄
use super::*;

impl App {
    /// 왼쪽 폴더 트리: 즐겨찾기 + 내 PC 아래 폴더. 하위 폴더는 펼칠 때 다른 스레드에서 읽음
    pub(crate) fn tree_ui(&mut self, ui: &mut egui::Ui, rect: Rect, acts: &mut Vec<Act>, own: Option<PaneId>) {
        let target = own.unwrap_or(self.active); // own 이 있으면 그 창에 딸린 트리
        ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
        ui.painter()
            .rect_stroke(rect, 0.0, Stroke::new(1.0, LINE), StrokeKind::Inside);
        let pc = PathBuf::from(fsx::PC);
        self.tree_load(ui.ctx(), pc.clone());
        let cur = self.cur_dir(target);
        // 활성 창이 바뀌거나 그 창의 폴더가 바뀌면 트리가 그 폴더를 따라간다 (펼쳐서 보여 줌)
        if own.is_none() && cur != self.tree_seen {
            self.tree_seen = cur.clone();
            if let Some(c) = cur.as_ref().filter(|c| c.as_path() != Path::new(fsx::PC)) {
                self.tree_goal = Some((c.clone(), std::time::Instant::now()));
                self.tree_sel = Some(c.clone());
            }
        }
        // 보여 주려는 폴더까지: 위쪽 폴더들을 차례로 펼치고 읽는다 (읽기는 다른 스레드라 몇 화면에 걸쳐 진행). 몇 초 안에 못 찾으면 그만둠
        if let Some((goal, since)) = self.tree_goal.clone() {
            let mut chain: Vec<PathBuf> = goal.ancestors().skip(1).map(Path::to_path_buf).collect();
            chain.reverse();
            for a in chain {
                self.tree_open.insert(a.clone());
                self.tree_load(ui.ctx(), a);
            }
            if since.elapsed().as_secs_f32() > 4.0 {
                self.tree_goal = None;
            }
        }
        // 펼쳐져 있는데 아직 읽지 않은 폴더(새로 고침 직후 등)는 다시 읽는다
        for o in self.tree_open.clone() {
            self.tree_load(ui.ctx(), o);
        }
        let mut rows: Vec<(usize, String, PathBuf, bool)> = self
            .favorites
            .iter()
            .map(|f| {
                (
                    0,
                    format!(
                        "★ {}",
                        f.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| f.to_string_lossy().into_owned())
                    ),
                    f.clone(),
                    false,
                )
            })
            .collect();
        fn walk(a: &App, p: &PathBuf, depth: usize, out: &mut Vec<(usize, String, PathBuf, bool)>) {
            if let Some(kids) = a.tree_kids.get(p) {
                for (n, k) in kids {
                    out.push((depth, n.clone(), k.clone(), true));
                    if a.tree_open.contains(k) {
                        walk(a, k, depth + 1, out);
                    }
                }
            }
        }
        rows.push((0, fsx::PC.to_string(), pc.clone(), false));
        walk(self, &pc, 1, &mut rows);
        // 머리줄: 제목과 닫기 단추
        let head = Rect::from_min_size(rect.min + vec2(1.0, 1.0), vec2(rect.width() - 2.0, 22.0));
        ui.painter().rect_filled(head, 0.0, HEAD);
        let mut hu = ui.new_child(
            UiBuilder::new()
                .max_rect(head.shrink2(vec2(3.0, 1.0)))
                .layout(Layout::right_to_left(Align::Center))
                .id_salt(("treehead", own)),
        );
        if icon(
            &mut hu,
            Ic::Close,
            if own.is_some() {
                "이 창의 폴더 트리 닫기"
            } else {
                "폴더 트리 닫기 (Ctrl+E)"
            },
            Sense::click(),
        )
        .clicked()
        {
            acts.push(match own {
                Some(p) => Act::PaneTree(p),
                None => Act::ToggleTree,
            });
        }
        if own.is_none() {
            // 트리에서 고른 폴더(없으면 활성 창의 폴더) 아래에서만 찾기
            let spot = self
                .tree_sel
                .clone()
                .or_else(|| cur.clone())
                .filter(|d| d.as_path() != Path::new(fsx::PC));
            let tip = match &spot {
                Some(d) => format!("고른 폴더에서 파일 찾기\n{}", d.display()),
                None => "고른 폴더에서 파일 찾기 (먼저 트리에서 폴더를 고르세요)".to_string(),
            };
            if icon(&mut hu, Ic::FindIn, &tip, Sense::click()).clicked() {
                if let Some(d) = spot {
                    acts.push(Act::FindIn(d));
                }
            }
            if icon(&mut hu, Ic::Refresh, "폴더 트리 새로 고침", Sense::click()).clicked() {
                acts.push(Act::TreeRefresh);
            }
            // 창 단추 하나: 누를 때마다 다음 창으로 넘어가며 트리를 그 창의 폴더 위치로 옮긴다.
            // 단추에는 지금 가리키는 창 번호를 쓰고, 오른쪽 클릭은 트리에서 고른 폴더를 그 창에서 연다
            let panes: Vec<PaneId> = self.pane_at.iter().map(|x| x.1).collect();
            if !panes.is_empty() && hu.available_width() > 22.0 {
                let act_k = panes.iter().position(|p| *p == self.active).unwrap_or(0);
                let k = self.tree_pane.filter(|k| *k < panes.len()).unwrap_or(act_k);
                let (r, resp) = hu.allocate_exact_size(vec2(17.0, 17.0), Sense::click());
                let next = (k + 1) % panes.len();
                let resp = resp.on_hover_text(format!(
                    "창 선택 (지금 {}번 창)\n왼쪽 클릭: 다음 창({}번)으로 넘어가며 트리를 그 창의 폴더 위치로\n오른쪽 클릭: 트리에서 고른 폴더를 {}번 창에서 열기",
                    k + 1,
                    if self.tree_pane.is_none() { k + 1 } else { next + 1 },
                    k + 1
                ));
                let on = self.tree_pane.is_some();
                hu.painter().rect_filled(
                    r.shrink(1.0),
                    3.0,
                    if resp.hovered() {
                        Color32::from_rgb(204, 228, 247)
                    } else if on {
                        ORANGE
                    } else {
                        Color32::WHITE
                    },
                );
                hu.painter().rect_stroke(
                    r.shrink(1.0),
                    3.0,
                    Stroke::new(1.0, Color32::from_rgb(150, 160, 170)),
                    StrokeKind::Inside,
                );
                hu.painter().text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    (k + 1).to_string(),
                    FontId::proportional(10.5),
                    if on && !resp.hovered() {
                        Color32::WHITE
                    } else {
                        Color32::from_rgb(40, 40, 40)
                    },
                );
                if resp.clicked() {
                    // 처음 누르면 활성 창부터, 그다음부터는 다음 창으로
                    let to = if self.tree_pane.is_none() { k } else { next };
                    self.tree_pane = Some(to);
                    if let Some(d) = self.cur_dir(panes[to]).filter(|d| d.as_path() != Path::new(fsx::PC)) {
                        self.tree_goal = Some((d.clone(), std::time::Instant::now()));
                        self.tree_sel = Some(d);
                    }
                }
                if resp.secondary_clicked() {
                    if let Some(s) = self.tree_sel.clone() {
                        acts.push(Act::Nav(panes[k], s));
                    }
                }
            }
        }
        // 단추가 많아 자리가 없으면 "폴더" 글자는 생략
        if hu.available_width() > 30.0 {
            hu.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.label(egui::RichText::new("폴더").size(12.0));
            });
        }
        // 트리에서 고른 폴더(없으면 활성 창의 폴더)를 강조. 보여 주려는 폴더가 목록에 나타났으면 그 줄이 보이게 스크롤
        let marked = self.tree_sel.clone().or_else(|| cur.clone());
        let mut jump: Option<f32> = None;
        if let Some((goal, _)) = &self.tree_goal {
            if let Some(i) = rows.iter().position(|r| r.3 && &r.2 == goal) {
                let (off, h) = self.tree_view;
                let y = i as f32 * ROW_H;
                if h > 0.0 && (y < off || y + ROW_H > off + h) {
                    jump = Some((y - h / 2.0 + ROW_H / 2.0).max(0.0));
                }
                self.tree_goal = None;
            }
        }
        let rect = Rect::from_min_max(Pos2::new(rect.min.x, head.max.y), rect.max);
        let mut tu = ui.new_child(UiBuilder::new().max_rect(rect.shrink(2.0)).id_salt(("tree", own)));
        tu.spacing_mut().item_spacing = vec2(0.0, 0.0);
        tu.set_clip_rect(rect.shrink(1.0));
        let mut sa = egui::ScrollArea::vertical()
            .id_salt(("tree", own))
            .auto_shrink([false, false]);
        if let Some(y) = jump {
            sa = sa.vertical_scroll_offset(y);
        }
        let out = sa.show_rows(&mut tu, ROW_H, rows.len(), |ui, range| {
            for i in range {
                let (depth, name, path, node) = &rows[i];
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                if marked.as_ref() == Some(path) {
                    ui.painter().rect_filled(r, 0.0, SEL);
                } else if resp.hovered() {
                    ui.painter().rect_filled(r, 0.0, Color32::from_rgb(240, 247, 255));
                }
                let x = r.min.x + 4.0 + *depth as f32 * 12.0;
                if *node {
                    let ar = Rect::from_min_size(Pos2::new(x, r.min.y), vec2(14.0, ROW_H));
                    let aresp = ui.interact(ar, ui.scope_id().with(("tw", own, i)), Sense::click());
                    let c = ar.center();
                    let open = self.tree_open.contains(path);
                    let pts = if open {
                        vec![c + vec2(-4.0, -2.0), c + vec2(4.0, -2.0), c + vec2(0.0, 3.0)]
                    } else {
                        vec![c + vec2(-2.0, -4.0), c + vec2(3.0, 0.0), c + vec2(-2.0, 4.0)]
                    };
                    ui.painter().add(egui::Shape::convex_polygon(
                        pts,
                        Color32::from_rgb(110, 118, 128),
                        Stroke::NONE,
                    ));
                    if aresp.clicked() {
                        acts.push(Act::TreeToggle(path.clone()));
                    }
                    ui.painter().rect_filled(
                        Rect::from_min_size(Pos2::new(x + 15.0, r.min.y + 4.0), vec2(13.0, 10.0)),
                        2.0,
                        Color32::from_rgb(245, 196, 81),
                    );
                }
                let tx = if *node { x + 32.0 } else { x + 2.0 };
                text(
                    ui,
                    r,
                    Pos2::new(tx, r.center().y),
                    Align2::LEFT_CENTER,
                    name,
                    Color32::from_rgb(20, 20, 20),
                );
                let resp = resp.on_hover_text(path.to_string_lossy());
                if resp.clicked() {
                    self.tree_sel = Some(path.clone());
                    acts.push(Act::Nav(target, path.clone()));
                }
                if resp.double_clicked() && *node {
                    acts.push(Act::TreeToggle(path.clone()));
                }
            }
        });
        if own.is_none() {
            self.tree_view = (out.state.clamped_offset().y, out.inner_rect.height());
        }
    }

    /// 맨 아래 줄: 고른 항목의 정보(없으면 지금 폴더 경로), 드라이브 여유 공간, 사용자 이름
    pub(crate) fn status_ui(&mut self, ui: &mut egui::Ui, rect: Rect) {
        ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(240, 240, 240));
        ui.painter().hline(rect.x_range(), rect.min.y, Stroke::new(1.0, LINE));
        let dir = self.cur_dir(self.active).unwrap_or_default();
        let sel = self.selection(self.active);
        if let Some(n) = &self.notice {
            if self.notice_seen.0 != n.text {
                self.notice_seen = (n.text.clone(), std::time::Instant::now());
            }
        }
        let note = self
            .notice
            .as_ref()
            .filter(|_| self.notice_seen.1.elapsed().as_secs() < 12)
            .map(|n| (n.text.clone(), n.bad));
        if note.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
        }
        let left = match sel.len() {
            0 => dir.to_string_lossy().into_owned(),
            1 => {
                let e = self.panes.get(&self.active).and_then(|pp| {
                    pp.tabs[pp.cur.min(pp.tabs.len() - 1)]
                        .entries
                        .iter()
                        .find(|e| e.path == sel[0])
                        .cloned()
                });
                match e {
                    Some(e) if e.dir => format!("항목 유형: 파일 폴더  ·  {}", e.name),
                    Some(e) => {
                        let n = e.size.to_string();
                        let mut b = String::new();
                        for (i, ch) in n.chars().enumerate() {
                            if i > 0 && (n.len() - i) % 3 == 0 {
                                b.push(',');
                            }
                            b.push(ch);
                        }
                        format!("항목 유형: {}  ·  {}  ·  {b}바이트", fsx::kind_name(false, &e.ext), e.name)
                    }
                    None => sel[0].to_string_lossy().into_owned(),
                }
            }
            n => {
                let total: u64 = self
                    .panes
                    .get(&self.active)
                    .map(|pp| {
                        let t = &pp.tabs[pp.cur.min(pp.tabs.len() - 1)];
                        t.entries.iter().filter(|e| t.sel.contains(&e.path)).map(|e| e.size).sum()
                    })
                    .unwrap_or(0);
                format!("{n}개 선택  ·  {}", fsx::human(total))
            }
        };
        let root: PathBuf = dir
            .components()
            .next()
            .map(|c| {
                let mut r = PathBuf::from(c.as_os_str());
                if cfg!(windows) {
                    r.push("\\");
                }
                r
            })
            .unwrap_or_default();
        if dir != Path::new(fsx::PC)
            && self
                .disk
                .as_ref()
                .map_or(true, |d| d.0 != root || (d.1.elapsed().as_secs() > 5 && !drives::busy()))
        {
            // 느리거나 끊긴 네트워크 드라이브에서 화면이 멈추지 않도록 다른 스레드에서 묻고, 답이 오면 아래에서 받아 적음
            let keep = self.disk.as_ref().filter(|d| d.0 == root).and_then(|d| d.2);
            self.disk = Some((root.clone(), std::time::Instant::now(), keep));
            #[cfg(windows)]
            if !self.disk_busy.swap(true, Ordering::Relaxed) {
                // 앞서 물은 것의 답이 아직 안 왔으면(끊긴 네트워크 드라이브 등) 새로 묻지 않음 — 기다리는 스레드가 쌓이지 않게
                let (slot, r2, c2, busy) = (self.disk_in.clone(), root.clone(), ui.ctx().clone(), self.disk_busy.clone());
                std::thread::spawn(move || {
                    let v = win::disk_free(&r2);
                    busy.store(false, Ordering::Relaxed);
                    if let Ok(mut s) = slot.lock() {
                        *s = Some((r2, v));
                    }
                    c2.request_repaint();
                });
            }
        }
        if let Some((r, v)) = self.disk_in.lock().ok().and_then(|mut s| s.take()) {
            if let Some(d) = self.disk.as_mut().filter(|d| d.0 == r) {
                d.2 = v;
            }
        }
        let user = std::env::var("USERNAME")
            .or_else(|_| std::env::var("USER"))
            .unwrap_or_default();
        let gb = |n: u64| format!("{}GB", n / (1 << 30));
        let right = match self
            .disk
            .as_ref()
            .filter(|d| d.0 == root && dir != Path::new(fsx::PC))
            .and_then(|d| d.2)
        {
            Some((f, t)) => format!(
                "{}  여유: {} / {}      {user}",
                root.to_string_lossy().trim_end_matches('\\'),
                gb(f),
                gb(t)
            ),
            None => user,
        };
        // 맨 오른쪽 칸: 지금 쓰는 버전. 누르면 정보 창
        let ver = ui.painter().layout_no_wrap(
            format!("N-dir {VERSION}"),
            FontId::proportional(11.5),
            Color32::from_rgb(50, 50, 50),
        );
        let vr = Rect::from_min_max(Pos2::new(rect.max.x - ver.size().x - 16.0, rect.min.y + 1.0), rect.max);
        let vresp = ui
            .interact(vr, ui.scope_id().with("version"), Sense::click())
            .on_hover_text(match self.update.newer() {
                Some(v) => format!("새 버전 {v} 이(가) 나왔습니다 (누르면 내려받기)"),
                None => "설치된 버전 (누르면 N-dir 정보)".to_string(),
            });
        if vresp.hovered() {
            ui.painter().rect_filled(vr, 0.0, Color32::from_rgb(225, 236, 247));
        }
        if self.update.newer().is_some() {
            ui.painter().circle_filled(vr.right_top() + vec2(-4.0, 5.0), 2.5, ORANGE);
        }
        if vresp.clicked() {
            self.about = true;
        }
        ui.painter()
            .vline(vr.min.x, rect.y_range(), Stroke::new(1.0, Color32::from_rgb(210, 210, 210)));
        ui.painter().galley(
            Pos2::new(vr.min.x + 8.0, rect.center().y - ver.size().y / 2.0),
            ver,
            Color32::from_rgb(50, 50, 50),
        );
        let rect = Rect::from_min_max(rect.min, Pos2::new(vr.min.x, rect.max.y));
        let g = ui
            .painter()
            .layout_no_wrap(right, FontId::proportional(11.5), Color32::from_rgb(50, 50, 50));
        let rw = g.size().x + 16.0;
        ui.painter().vline(
            rect.max.x - rw,
            rect.y_range(),
            Stroke::new(1.0, Color32::from_rgb(210, 210, 210)),
        );
        ui.painter().galley(
            Pos2::new(rect.max.x - rw + 8.0, rect.center().y - g.size().y / 2.0),
            g,
            Color32::from_rgb(50, 50, 50),
        );
        let lr = Rect::from_min_max(rect.min, Pos2::new(rect.max.x - rw - 6.0, rect.max.y));
        let (left, ink) = match note {
            Some((t, bad)) => (
                t,
                if bad {
                    Color32::from_rgb(170, 50, 0)
                } else {
                    Color32::from_rgb(0, 110, 90)
                },
            ),
            None => (left, Color32::from_rgb(50, 50, 50)),
        };
        ui.painter().with_clip_rect(lr).text(
            Pos2::new(lr.min.x + 8.0, lr.center().y),
            Align2::LEFT_CENTER,
            left,
            FontId::proportional(11.5),
            ink,
        );
    }

    /// 오른쪽 미리보기 창: 활성 창에서 고른 항목 하나를 보여 줌
    pub(crate) fn preview_ui(&mut self, ui: &mut egui::Ui, rect: Rect) {
        ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
        ui.painter()
            .rect_stroke(rect, 0.0, Stroke::new(1.0, LINE), StrokeKind::Inside);
        let sel = self.selection(self.active);
        let target = if sel.len() == 1 { Some(sel[0].clone()) } else { None };
        let entry = target.as_ref().and_then(|p| {
            self.panes.get(&self.active).and_then(|pp| {
                pp.tabs[pp.cur.min(pp.tabs.len() - 1)]
                    .entries
                    .iter()
                    .find(|e| &e.path == p)
                    .cloned()
            })
        });
        match &entry {
            None => {
                self.pv = None;
            }
            Some(e) => {
                // 쓰느라 바쁜 USB 에는 묻지 않는다. 한참 뒤에야 답할 수 있고 복사도 느려진다
                let wait = drives::busy() && drives::polled(&e.path);
                if self
                    .pv
                    .as_ref()
                    .is_none_or(|v| v.path != e.path || v.mtime != e.mtime || (!wait && matches!(v.body, PvBody::Later)))
                {
                    let kind = !e.dir
                        && (e.ext == "pdf" || PV_IMG.contains(&e.ext.as_str()) || PV_TXT.contains(&e.ext.as_str()))
                        && (e.size <= 60 * 1024 * 1024 || e.ext == "pdf");
                    self.pv = Some(Preview {
                        path: e.path.clone(),
                        size: e.size,
                        mtime: e.mtime,
                        body: match kind {
                            true if wait => PvBody::Later,
                            true => PvBody::Loading,
                            false => PvBody::Info,
                        },
                    });
                    self.pv_ready = None;
                    if kind && !wait {
                        let (tx, p, ext, c2) = (self.pv_tx.clone(), e.path.clone(), e.ext.clone(), ui.ctx().clone());
                        std::thread::spawn(move || {
                            // 디스크에 묻는 일은 여기서: 화면을 그리면서 물으면 느린 디스크가 답할 때까지 창이 멈춘다
                            let r = if p.exists() {
                                load_preview(&p, &ext)
                            } else {
                                Ok(Loaded::Gone)
                            };
                            let _ = tx.send((p, r));
                            c2.request_repaint();
                        });
                    }
                }
            }
        }
        if let (Some(pv), Some(r)) = (&mut self.pv, self.pv_ready.take()) {
            pv.body = match r {
                Ok(Loaded::Image(w, h, px)) => PvBody::Image(ui.ctx().load_texture(
                    "preview",
                    egui::ColorImage::from_rgba_unmultiplied([w, h], &px),
                    egui::TextureOptions::LINEAR,
                )),
                Ok(Loaded::Text(t, more)) => PvBody::Text(t, more),
                Ok(Loaded::Gone) => PvBody::Info,
                Err(e) => PvBody::Error(e),
            };
        }
        let mut pu = ui.new_child(UiBuilder::new().max_rect(rect.shrink(6.0)).id_salt("preview"));
        pu.set_clip_rect(rect.shrink(1.0));
        let Some(pv) = &self.pv else {
            let mut close = false;
            pu.allocate_ui_with_layout(vec2(pu.available_width(), 22.0), Layout::right_to_left(Align::Center), |ui| {
                if icon(ui, Ic::Close, "미리보기 창 닫기 (Alt+P)", Sense::click()).clicked() {
                    close = true;
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(if sel.len() > 1 {
                                format!("{}개 선택됨", sel.len())
                            } else {
                                "파일을 하나 고르면 여기에 보입니다".into()
                            })
                            .color(Color32::GRAY),
                        )
                        .truncate(),
                    );
                });
            });
            if close {
                self.preview = false;
            }
            return;
        };
        let mut close = false;
        pu.allocate_ui_with_layout(vec2(pu.available_width(), 22.0), Layout::right_to_left(Align::Center), |ui| {
            if icon(ui, Ic::Close, "미리보기 창 닫기 (Alt+P)", Sense::click()).clicked() {
                close = true;
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    egui::Label::new(egui::RichText::new(pv.path.file_name().unwrap_or_default().to_string_lossy()).strong())
                        .truncate(),
                );
            });
        });
        if close {
            self.preview = false;
            return;
        }
        let when = pv
            .mtime
            .map(|m| {
                chrono::DateTime::<chrono::Local>::from(m)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        pu.label(
            egui::RichText::new(format!("{} · {when}", fsx::human(pv.size)))
                .size(11.0)
                .color(Color32::GRAY),
        );
        pu.separator();
        match &pv.body {
            PvBody::Loading => {
                pu.label("읽는 중…");
            }
            PvBody::Later => {
                pu.label("작업이 끝나면 보여 줍니다.");
            }
            PvBody::Error(e) => {
                pu.colored_label(Color32::from_rgb(170, 50, 0), format!("미리 볼 수 없습니다: {e}"));
            }
            PvBody::Info => {
                pu.label(
                    egui::RichText::new("그림(PNG·JPG·GIF·BMP), PDF 첫 페이지, 글자 파일을 미리 볼 수 있습니다.")
                        .size(11.0)
                        .color(Color32::GRAY),
                );
            }
            PvBody::Image(t) => {
                let s = t.resolution_vec2();
                let avail = pu.available_size();
                let k = (avail.x / s.x).min(avail.y / s.y).min(1.0);
                pu.image((t.id(), s * k));
                pu.label(
                    egui::RichText::new(format!("{} × {}", s.x as u32, s.y as u32))
                        .size(11.0)
                        .color(Color32::GRAY),
                );
            }
            PvBody::Text(t, more) => {
                egui::ScrollArea::both()
                    .id_salt("pvtext")
                    .auto_shrink([false, false])
                    .show(&mut pu, |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(t.as_str()).monospace().size(11.5)).extend());
                        if *more {
                            ui.label(egui::RichText::new("… (앞부분만 보임)").color(Color32::GRAY));
                        }
                    });
            }
        }
    }
}
