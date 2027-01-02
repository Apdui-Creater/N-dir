//! 화면 한 장 그리기: 위쪽 메뉴, 배치 단추, 창 배치와 구분선, 창 끌어 옮기기, 시험용 명령
use super::*;

impl eframe::App for App {
    fn on_exit(&mut self) {
        self.save_state();
    }
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        raw.events.append(&mut self.inject);
        // 시험용: 창 관리자가 없는 가상 화면에서는 창이 활성으로 잡히지 않아, 초점에 기대는 동작(메뉴의 하위 메뉴 열기 등)을 시험할 수 없다
        // 시험 명령(NDIR_SCRIPT)으로 돌릴 때만 듣는다 — 평소 실행에서는 이 값이 설정돼 있어도 아무 영향이 없다
        if std::env::var_os("NDIR_SCRIPT").is_some() && std::env::var_os("NDIR_FAKE_FOCUS").is_some() {
            raw.focused = true;
        }
        if raw.viewport_id == egui::ViewportId::ROOT {
            let mut all = std::mem::take(&mut self.held);
            all.append(&mut raw.events);
            (raw.events, self.held) = match &self.rename {
                Some(r) => keys::split_rename_keys(all, r.focus),
                // F2 바로 뒤에 친 글자도 입력 칸이 뜬 뒤에 준다
                None => match all.iter().position(|e| {
                    matches!(
                        e,
                        egui::Event::Key {
                            key: Key::F2,
                            pressed: true,
                            ..
                        }
                    )
                }) {
                    Some(i) => {
                        let rest = all.split_off(i + 1);
                        let (now, later) = keys::split_rename_keys(rest, true);
                        all.extend(now);
                        (all, later)
                    }
                    None => (all, vec![]),
                },
            };
            if !self.held.is_empty() {
                ctx.request_repaint();
            }
            let tabs = &mut self.tabs_in;
            // 이름을 바꾸는 중의 위·아래는 먼저 가로챈다 (egui 가 받으면 초점을 옆 단추 등으로 옮길 수 있다)
            let (renaming, steps) = (self.rename.is_some(), &mut self.steps_in);
            raw.events.retain(|e| match e {
                egui::Event::Key {
                    key: k @ (Key::ArrowUp | Key::ArrowDown),
                    pressed,
                    modifiers,
                    ..
                } if renaming && !modifiers.any() => {
                    if *pressed {
                        steps.push(if *k == Key::ArrowUp { -1 } else { 1 });
                    }
                    false
                }
                egui::Event::Key {
                    key: Key::Tab,
                    pressed,
                    modifiers,
                    ..
                } if !modifiers.alt => {
                    if *pressed {
                        tabs.push((modifiers.shift, modifiers.command || modifiers.ctrl));
                    }
                    false
                }
                _ => true,
            });
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _f: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let _lag = lag::frame();
        self.receive();
        self.drop_hidden_rename();
        self.icons.budget = 8;
        self.ops_done(&ctx);
        self.background();
        self.update.auto(&ctx);
        let newer = self.update.newer();
        drives::set_busy(self.running > 0);
        lag::at("자동 새로 고침");
        self.drives_changed(&ctx);
        self.auto_refresh(&ctx);
        let mut acts: Vec<Act> = vec![];
        self.keys(&ctx, &mut acts);

        lag::at("메뉴와 상태줄");
        // 맨 위 줄: 배치 단추
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 0.0, Color32::from_rgb(205, 210, 216));
        if let Some(n) = self.notice.take() {
            self.shown = Some((n, std::time::Instant::now()));
        }
        // 진행 표시·[취소]·[다시 시도]의 너비. 메뉴 옆에 다 들어가지 않으면 그 아래에 한 줄을 더 둔다
        let retry = self.shown.as_ref().is_some_and(|s| s.0.retry.is_some());
        let left = self
            .undo_show
            .and_then(|t| std::time::Duration::from_secs(UNDO_SHOW).checked_sub(t.elapsed()));
        let undo = self.undo.iter().rev().find_map(|u| match u {
            Undo::Files(f) => Some(f),
            _ => None,
        });
        let undo = undo.filter(|u| left.is_some() && self.running == 0 && !u.pairs.is_empty()).map(|u| {
            let n = u.pairs.len();
            let key = if u.tried { "" } else { " (Ctrl+Z)" };
            let mut t = if u.rename {
                format!("방금 바꾼 이름 {n}개를 원래대로 되돌립니다{key}")
            } else {
                format!("방금 옮긴 {n}개를 원래 자리로 되돌립니다{key}")
            };
            if u.skipped > 0 {
                t += &format!("\n기존 파일을 바꾸거나 합쳐진 {}개는 되돌리지 않습니다", u.skipped);
            }
            (if u.rename { "이름 되돌리기" } else { "이동 되돌리기" }, t)
        });
        if let Some(d) = left.filter(|_| undo.is_some()) {
            ctx.request_repaint_after(d + std::time::Duration::from_millis(50));
        }
        let ops_w = if retry { 135.0 } else { 0.0 } + if undo.is_some() { 102.0 } else { 0.0 } + if self.running > 0 { 200.0 } else { 0.0 };
        let menu_end = egui::Id::new("menu-end");
        let end: f32 = ctx.data(|d| d.get_temp(menu_end)).unwrap_or(0.0);
        let second = ops_w > 0.0 && end + ops_w + 8.0 > full.max.x;
        let mut top = Rect::from_min_size(full.min, vec2(full.width(), 30.0));
        let ops_row = second.then(|| top.translate(vec2(0.0, 26.0)));
        if let Some(r) = ops_row {
            ui.painter().rect_filled(r, 0.0, Color32::from_rgb(243, 243, 243));
        }
        ui.painter().rect_filled(top, 0.0, Color32::from_rgb(243, 243, 243));
        let mut bar = ui.new_child(
            UiBuilder::new()
                .max_rect(top.shrink2(vec2(6.0, 1.0)))
                .layout(Layout::right_to_left(Align::Center))
                .id_salt("top"),
        );
        bar.spacing_mut().item_spacing.x = 2.0;
        // 창이 좁아 메뉴와 겹치면 배치 단추를 숨긴다 (배치 메뉴에 같은 것이 있다). 메뉴 끝은 바로 전에 그린 자리로 안다
        let roomy = end + 170.0 + if second { 0.0 } else { ops_w } < top.max.x;
        for kind in (0..6usize).rev().filter(|_| roomy) {
            if preset_icon(&mut bar, kind).clicked() {
                acts.push(Act::Preset(kind));
            }
        }
        let mut left = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    top.min + vec2(4.0, 3.0),
                    Pos2::new(top.max.x - if roomy { 170.0 } else { 4.0 }, top.max.y - 2.0),
                ))
                .layout(Layout::left_to_right(Align::Center))
                .id_salt("menu"),
        );
        {
            let ui = &mut left;
            let mi = menu_item;
            // 위쪽 메뉴들 (글자, 그 메뉴의 이름표) — 키보드 ←→ 로 옆 메뉴로 넘어가는 데 씀
            let mut bar: Vec<(char, egui::Id)> = vec![];
            egui::MenuBar::new().ui(ui, |ui| {
                let a = self.active;
                let mr = ui
                    .menu_button("파일(F)", |ui| {
                        if mi(ui, "창 복제 (N-dir 를 하나 더 열기)", "") {
                            acts.push(Act::Run(0));
                        }
                        submenu(ui, "저장한 배치 불러오기 (*.ndir)", |ui| {
                            if self.layouts.is_empty() {
                                menu_note(ui, "저장한 배치가 없습니다");
                            }
                            for f in &self.layouts {
                                if mi(ui, &f.file_stem().unwrap_or_default().to_string_lossy(), "") {
                                    acts.push(Act::LayoutLoad(f.clone()));
                                }
                            }
                            if mi(ui, "배치 파일 폴더 열기 (다른 PC 로 옮길 때)", "") {
                                acts.push(Act::LayoutFolder);
                            }
                        });
                        if mi(ui, "현재 배치 저장… (*.ndir)", "") {
                            acts.push(Act::LayoutAsk);
                        }
                        if cfg!(windows) && mi(ui, "바탕 화면에 현재 배치 바로가기 만들기…", "") {
                            acts.push(Act::ShortcutAsk);
                        }
                        ui.separator();
                        if cfg!(windows) {
                            if mi(ui, "명령 프롬프트 (지금 폴더에서)", "") {
                                acts.push(Act::Run(1));
                            }
                            if mi(ui, "PowerShell (지금 폴더에서)", "") {
                                acts.push(Act::Run(2));
                            }
                            if mi(ui, "실행…", "") {
                                acts.push(Act::Run(3));
                            }
                        } else if mi(ui, "터미널 (지금 폴더에서)", "") {
                            acts.push(Act::Run(1));
                        }
                        if mi(ui, "찾기…", "F3") {
                            acts.push(Act::FindOpen);
                        }
                        ui.separator();
                        if mi(
                            ui,
                            if cfg!(target_os = "macos") {
                                "Finder 로 지금 폴더 열기"
                            } else {
                                "윈도우 탐색기로 지금 폴더 열기"
                            },
                            "Ctrl+Enter",
                        ) {
                            acts.push(Act::OpenOutside);
                        }
                        submenu(ui, "목록 내보내기", |ui| {
                            for (k, l) in [(1u8, "CSV (엑셀용)"), (2, "HTML (인쇄용)"), (0, "TXT")] {
                                if mi(ui, l, "") {
                                    acts.push(Act::ExportList(k));
                                }
                            }
                        });
                        if mi(ui, "이름 일괄 바꾸기…", "") {
                            acts.push(Act::BatchOpen);
                        }
                        if mi(ui, "ZIP 으로 묶기", "") {
                            acts.push(Act::Zip);
                        }
                        if mi(ui, "ZIP 풀기 (새 폴더에)", "") {
                            acts.push(Act::Unzip);
                        }
                        ui.separator();
                        if mi(ui, "다시 시작", "Alt+F11") {
                            acts.push(Act::Run(4));
                        }
                        if cfg!(windows) && mi(ui, "관리자로 다시 시작", "") {
                            acts.push(Act::Run(5));
                        }
                        if mi(ui, "종료", "Alt+F4") {
                            acts.push(Act::Quit);
                        }
                    })
                    .response;
                self.menu_slot(ui, &mr, 'F', &mut bar);
                let mr = ui
                    .menu_button("편집(E)", |ui| {
                        if mi(ui, "되돌리기 (파일 이동·이름·창 배치)", "Ctrl+Z") {
                            acts.push(Act::Undo);
                        }
                        ui.separator();
                        if mi(ui, "모두 선택", "Ctrl+A") {
                            acts.push(Act::SelectAll);
                        }
                        if mi(ui, "선택 반전", "Ctrl+Shift+A") {
                            acts.push(Act::InvertSel);
                        }
                        if mi(ui, "조건으로 선택…", "") {
                            acts.push(Act::Tool(ToolAct::PickOpen));
                        }
                        ui.separator();
                        if mi(ui, "잘라내기", "Ctrl+X") {
                            acts.push(Act::Copy(true));
                        }
                        if mi(ui, "복사", "Ctrl+C") {
                            acts.push(Act::Copy(false));
                        }
                        if mi(ui, "붙여넣기", "Ctrl+V") {
                            acts.push(Act::Paste);
                        }
                        if mi(ui, "이름 바꾸기", "F2") {
                            acts.push(Act::StartRename);
                        }
                        if mi(ui, "삭제 (휴지통)", "Del") {
                            acts.push(Act::Delete);
                        }
                        ui.separator();
                        if mi(ui, "새 탭", "Ctrl+T") {
                            acts.push(Act::NewTab(a));
                        }
                        if mi(ui, "탭 복제", "Ctrl+K") {
                            acts.push(Act::DupTab(a, usize::MAX));
                        }
                        if mi(ui, "고른 폴더를 새 탭에서 열기", "Shift+Enter") {
                            acts.push(Act::NewTabAt);
                        }
                        if mi(ui, "탭 닫기", "Ctrl+W") {
                            acts.push(Act::CloseTab(a, usize::MAX));
                        }
                        if mi(ui, "닫은 탭 다시 열기", "") {
                            acts.push(Act::ReopenTab(a));
                        }
                        ui.separator();
                        if mi(ui, "폴더로 복사…", "Alt+K") {
                            acts.push(Act::SendTo(false));
                        }
                        if mi(ui, "폴더로 이동…", "Alt+M") {
                            acts.push(Act::SendTo(true));
                        }
                        if mi(ui, "경로 복사", "Ctrl+Shift+C") {
                            acts.push(Act::CopyPath);
                        }
                    })
                    .response;
                self.menu_slot(ui, &mr, 'E', &mut bar);
                let mr = ui
                    .menu_button("배치(L)", |ui| {
                        for (kind, key) in [
                            (0usize, "Ctrl+1"),
                            (1, "Ctrl+2"),
                            (2, ""),
                            (3, "Ctrl+3"),
                            (4, ""),
                            (5, "Ctrl+4"),
                        ] {
                            if mi(ui, PRESET_NAMES[kind], key) {
                                acts.push(Act::Preset(kind));
                            }
                        }
                        ui.separator();
                        if mi(ui, "창 추가하기… (붙일 자리 고르기)", "Ctrl+B") {
                            acts.push(Act::Focus(5));
                        }
                        if mi(ui, "창 추가하기 — 전체 오른쪽에 한 줄", "") {
                            acts.push(Act::AddEdge(true));
                        }
                        if mi(ui, "창 추가하기 — 전체 아래에 한 줄", "") {
                            acts.push(Act::AddEdge(false));
                        }
                        if mi(ui, "활성 창 오른쪽에 붙이기", "Ctrl+Shift+→") {
                            acts.push(Act::Split(a, true));
                        }
                        if mi(ui, "활성 창 아래에 붙이기", "Ctrl+Shift+↓") {
                            acts.push(Act::Split(a, false));
                        }
                        if mi(ui, "활성 창 닫기", "Ctrl+Shift+W") {
                            acts.push(Act::ClosePane(a));
                        }
                        if mi(ui, "창 크기 고르게", "") {
                            acts.push(Act::Equalize);
                        }
                        ui.separator();
                        if mi(ui, "현재 배치 저장…", "") {
                            acts.push(Act::LayoutAsk);
                        }
                        submenu(ui, "저장한 배치 불러오기", |ui| {
                            if self.layouts.is_empty() {
                                menu_note(ui, "저장한 배치가 없습니다");
                            }
                            for f in &self.layouts {
                                if mi(ui, &f.file_stem().unwrap_or_default().to_string_lossy(), "") {
                                    acts.push(Act::LayoutLoad(f.clone()));
                                }
                            }
                        });
                        submenu(ui, "저장한 배치 삭제", |ui| {
                            if self.layouts.is_empty() {
                                menu_note(ui, "저장한 배치가 없습니다");
                            }
                            for f in &self.layouts {
                                if mi(ui, &f.file_stem().unwrap_or_default().to_string_lossy(), "") {
                                    acts.push(Act::LayoutDel(f.clone()));
                                }
                            }
                        });
                    })
                    .response;
                self.menu_slot(ui, &mr, 'L', &mut bar);
                let mr = ui
                    .menu_button("즐겨찾기(A)", |ui| {
                        if mi(ui, "지금 폴더를 즐겨찾기에 추가", "Ctrl+D") {
                            acts.push(Act::FavAdd);
                        }
                        ui.add_enabled_ui(!self.favorites.is_empty(), |ui| {
                            submenu(ui, "즐겨찾기에서 빼기", |ui| {
                                for (i, f) in self.favorites.iter().enumerate() {
                                    if mi(ui, &f.to_string_lossy(), "") {
                                        acts.push(Act::FavDel(i));
                                    }
                                }
                            });
                            if mi(ui, "즐겨찾기 구성… (순서 바꾸기)", "") {
                                acts.push(Act::FavOrganize);
                            }
                        });
                        ui.separator();
                        for f in &self.favorites {
                            let name = f
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| f.to_string_lossy().into_owned());
                            if mi(ui, &name, "") {
                                acts.push(Act::Nav(a, f.clone()));
                            }
                        }
                    })
                    .response;
                self.menu_slot(ui, &mr, 'A', &mut bar);
                let mr = ui
                    .menu_button("보기(V)", |ui| {
                        if mi(ui, &chk(self.show_tree, "폴더 트리"), "F9, Ctrl+E") {
                            acts.push(Act::ToggleTree);
                        }
                        if mi(ui, &chk(self.preview, "미리보기 창"), "Alt+P") {
                            acts.push(Act::TogglePreview);
                        }
                        if mi(ui, &chk(self.show_hidden, "숨김 파일 표시"), "") {
                            acts.push(Act::ToggleHidden);
                        }
                        if mi(ui, "모두 새로 고침", "Ctrl+F5") {
                            acts.push(Act::ReloadAll);
                        }
                        ui.separator();
                        let cur = self
                            .panes
                            .get(&a)
                            .map(|pp| (pp.tabs[pp.cur.min(pp.tabs.len() - 1)].sort, pp.view));
                        if let Some((so, view)) = cur {
                            submenu(ui, "정렬 기준 (지금 쓰는 창)", |ui| {
                                sort_menu(ui, a, so, &mut acts);
                            });
                            submenu(ui, "보기 방식 (지금 쓰는 창)", |ui| {
                                for (v, l) in [(0u8, "자세히"), (1, "큰 아이콘")] {
                                    if mi(ui, &chk(view == v, l), "") {
                                        acts.push(Act::ViewMode(a, v));
                                    }
                                }
                            });
                        }
                        submenu(ui, "열 표시", |ui| {
                            for (k, l) in [(0, "수정한 날짜"), (2, "크기"), (1, "유형")] {
                                if mi(ui, &chk(self.show_cols[k], l), "") {
                                    acts.push(Act::ToggleCol(k));
                                }
                            }
                        });
                        if mi(ui, "폴더 크기 계산 (지금 쓰는 창)", "Ctrl+F9") {
                            acts.push(Act::FolderSizes);
                        }
                        submenu(ui, "필터", |ui| {
                            if mi(ui, &chk(self.keep_dirs, "필터를 걸어도 폴더는 보이기"), "") {
                                acts.push(Act::ViewOpt(0));
                            }
                            if mi(ui, &chk(self.hide_temp, "임시 파일 숨기기 (~$…, .tmp)"), "") {
                                acts.push(Act::ViewOpt(1));
                            }
                            if mi(ui, "지금 창의 필터 저장", "") {
                                acts.push(Act::FilterSave);
                            }
                            if mi(ui, "필터 지우기", "") {
                                acts.push(Act::FilterUse(String::new()));
                            }
                            if !self.filters.is_empty() {
                                ui.separator();
                            }
                            for f in &self.filters {
                                if mi(ui, &format!("쓰기: {f}"), "") {
                                    acts.push(Act::FilterUse(f.clone()));
                                }
                            }
                            if !self.filters.is_empty() {
                                submenu(ui, "저장한 필터 지우기", |ui| {
                                    for (i, f) in self.filters.iter().enumerate() {
                                        if mi(ui, f, "") {
                                            acts.push(Act::FilterDel(i));
                                        }
                                    }
                                });
                            }
                        });
                        ui.separator();
                        if mi(ui, &chk(self.statusbar, "상태 표시줄"), "") {
                            acts.push(Act::ToggleStatus);
                        }
                        if mi(ui, "전체 화면", "F11") {
                            acts.push(Act::Fullscreen);
                        }
                        ui.separator();
                        submenu(ui, "새로 만들기", |ui| {
                            if mi(ui, "폴더", "Ctrl+Shift+N") {
                                acts.push(Act::NewFolder);
                            }
                            if mi(ui, "텍스트 문서", "") {
                                acts.push(Act::NewText);
                            }
                        });
                        if mi(ui, "터미널에서 열기", "") {
                            acts.push(Act::Run(1));
                        }
                        if mi(ui, "속성", "Alt+Enter") {
                            acts.push(Act::Props);
                        }
                    })
                    .response;
                self.menu_slot(ui, &mr, 'V', &mut bar);
                let mr = ui
                    .menu_button("검색(Q)", |ui| {
                        if mi(ui, "파일 찾기 (디스크 전체)", "F3") {
                            acts.push(Act::FindOpen);
                        }
                        // 트리에서 고른 폴더(없으면 지금 창의 폴더) 아래에서만
                        let here = self.cur_dir(a).filter(|d| d.as_path() != Path::new(fsx::PC));
                        let spot = self.tree_sel.clone().filter(|d| d.as_path() != Path::new(fsx::PC));
                        if mi(ui, "지금 창의 폴더에서 찾기", "") {
                            if let Some(d) = here.clone() {
                                acts.push(Act::FindIn(d));
                            }
                        }
                        if self.show_tree {
                            if mi(ui, "트리에서 고른 폴더에서 찾기", "") {
                                if let Some(d) = spot.or(here) {
                                    acts.push(Act::FindIn(d));
                                }
                            }
                        }
                        ui.separator();
                        if mi(ui, "색인 새로 만들기", "") {
                            acts.push(Act::IndexRebuild);
                        }
                    })
                    .response;
                self.menu_slot(ui, &mr, 'Q', &mut bar);
                let mr = ui
                    .menu_button("추가 기능(X)", |ui| {
                        if mi(ui, "폴더 비교…", "") {
                            acts.push(Act::Tool(ToolAct::CmpOpen));
                        }
                        if mi(ui, "중복 파일 찾기…", "") {
                            acts.push(Act::Tool(ToolAct::DupsOpen));
                        }
                        if mi(ui, "저장 공간 분석…", "") {
                            acts.push(Act::Tool(ToolAct::UsageOpen));
                        }
                        ui.separator();
                        if mi(ui, &chk(self.ontop, "N-dir 를 항상 위에"), "") {
                            acts.push(Act::OnTop);
                        }
                        submenu(ui, "시작할 때 창 배치", |ui| {
                            if mi(ui, &chk(self.start < 0, "마지막으로 쓰던 배치 그대로"), "") {
                                acts.push(Act::StartMode(-1));
                            }
                            for k in 0..6i8 {
                                if mi(ui, &chk(self.start == k, &format!("항상 {}", PRESET_NAMES[k as usize])), "") {
                                    acts.push(Act::StartMode(k));
                                }
                            }
                        });
                        submenu(ui, "글자 크기", |ui| {
                            if mi(ui, "크게", "Ctrl++") {
                                acts.push(Act::Zoom(1));
                            }
                            if mi(ui, "작게", "Ctrl+-") {
                                acts.push(Act::Zoom(-1));
                            }
                            if mi(ui, "기본 크기", "Ctrl+0") {
                                acts.push(Act::Zoom(0));
                            }
                        });
                        if mi(ui, &chk(self.use_colors, "확장자별 글자색"), "") {
                            acts.push(Act::ToggleColors);
                        }
                        if mi(ui, "확장자별 글자색 고르기…", "") {
                            acts.push(Act::ColorsOpen);
                        }
                        if mi(ui, &chk(self.sync, "창 연동 이동"), "") {
                            acts.push(Act::ToggleSync);
                        }
                        if mi(ui, "화면 돋보기 (Windows 돋보기)", "") {
                            acts.push(Act::Magnify);
                        }
                        ui.separator();
                        if cfg!(windows) {
                            if mi(ui, &chk(autostart_on(), "윈도우 시작할 때 N-dir 자동 실행"), "") {
                                acts.push(Act::Run(9));
                            }
                            if mi(ui, "네트워크 드라이브 연결…", "") {
                                acts.push(Act::Run(6));
                            }
                        }
                        if mi(ui, "설정 파일 열기", "") {
                            acts.push(Act::Run(7));
                        }
                    })
                    .response;
                self.menu_slot(ui, &mr, 'X', &mut bar);
                let mr = ui
                    .menu_button("이동(G)", |ui| {
                        for (label, p) in [("바탕화면", user_dir(0)), ("문서", user_dir(1)), ("다운로드", user_dir(2))]
                        {
                            if mi(ui, label, "") {
                                acts.push(Act::Nav(a, p));
                            }
                        }
                        ui.separator();
                        if mi(ui, fsx::PC, "") {
                            acts.push(Act::Nav(a, PathBuf::from(fsx::PC)));
                        }
                        for (n, p) in self.tree_kids.get(Path::new(fsx::PC)).cloned().unwrap_or_default() {
                            if mi(ui, &n, "") {
                                acts.push(Act::Nav(a, p));
                            }
                        }
                        ui.separator();
                        if mi(ui, "뒤로", "Alt+←") {
                            acts.push(Act::Back(a));
                        }
                        if mi(ui, "앞으로", "Alt+→") {
                            acts.push(Act::Fwd(a));
                        }
                        if mi(ui, "상위 폴더", "Backspace") {
                            acts.push(Act::Up(a));
                        }
                    })
                    .response;
                self.menu_slot(ui, &mr, 'G', &mut bar);
                let mr = ui
                    .menu_button("정보(H)", |ui| {
                        if mi(ui, "단축키 보기", "F1") {
                            acts.push(Act::Help);
                        }
                        let info = match &newer {
                            Some(v) => format!("새 버전 {v}    "), // 뒤 빈칸은 주황색 점 자리
                            None => format!("버전 {VERSION}"),
                        };
                        let top = ui.cursor().min.y;
                        let hit = mi(ui, "N-dir 정보", &info);
                        if newer.is_some() {
                            let q = Pos2::new(ui.min_rect().max.x - 9.0, top + 10.5);
                            ui.painter().circle_filled(q, 3.5, ORANGE);
                        }
                        if hit {
                            acts.push(Act::About);
                        }
                        if mi(ui, "오픈소스 라이선스", "") {
                            acts.push(Act::Licenses);
                        }
                        ui.separator();
                        if mi(ui, "오류 보고…", "") {
                            acts.push(Act::MailTo("오류 보고"));
                        }
                        if mi(ui, "개선 제안…", "") {
                            acts.push(Act::MailTo("개선 제안"));
                        }
                        if mi(ui, &format!("연락처: {CONTACT} (누르면 주소 복사)"), "") {
                            acts.push(Act::CopyContact);
                        }
                    })
                    .response;
                if newer.is_some() {
                    // 새 정식 버전이 나왔다는 표시
                    ui.painter().circle_filled(mr.rect.right_top() + vec2(2.0, 5.0), 3.5, ORANGE);
                }
                self.menu_slot(ui, &mr, 'H', &mut bar);
                ui.ctx().data_mut(|d| d.insert_temp(menu_end, mr.rect.max.x));
            });
            self.menu_side_keys(ui.ctx(), &bar);
        }
        // 진행 표시와 [취소]: 배치 단추 왼쪽에 (오른쪽부터 놓으므로 단추가 먼저). 좁으면 아랫줄에
        {
            let mut below = ops_row.map(|r| {
                top.max.y = r.max.y;
                ui.new_child(
                    UiBuilder::new()
                        .max_rect(r.shrink2(vec2(6.0, 1.0)))
                        .layout(Layout::right_to_left(Align::Center))
                        .id_salt("ops"),
                )
            });
            let ui = below.as_mut().unwrap_or(&mut bar);
            ui.add_space(8.0);
            if let Some((n, _)) = self.shown.as_ref().filter(|_| retry)
                && ui.small_button("남은 것만 다시 시도").on_hover_text(&n.text).clicked()
            {
                acts.push(Act::Retry);
            }
            if let Some((name, t)) = &undo
                && ui.small_button(*name).on_hover_text(t).clicked()
            {
                acts.push(Act::UndoFiles);
            }
            if self.running > 0 {
                let prog = self
                    .ctl
                    .as_ref()
                    .map(|c| (c.done.load(Ordering::Relaxed), c.total.load(Ordering::Relaxed)))
                    .filter(|p| p.1 > 0);
                if self.ctl.is_some()
                    && ui
                        .small_button("취소")
                        .on_hover_text("지금 하던 항목까지만 하고 멈춥니다. 남은 것은 원래 자리에 그대로 있습니다")
                        .clicked()
                {
                    acts.push(Act::CancelOp);
                }
                ui.add_space(4.0);
                ui.label(match prog {
                    Some((d, t)) => format!("작업 중… {d}/{t}"),
                    None => "작업 중…".to_string(),
                });
                // 개수가 늘어나는 것을 보여 줄 때만 거듭 그린다. Windows 에 맡긴 복사는 진행 창이 따로 뜨고 여기는 바뀌는 것이 없다.
                // 화면 전체를 그리는 일이라, 느린 화면 장치에서는 복사하는 내내 창이 버벅일 수 있다. 끝나면 작업 스레드가 깨운다
                if self.ctl.as_ref().is_some_and(|c| !c.uncounted.load(Ordering::Relaxed)) {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                }
            }
        }

        // 배치 계산
        let foot = Rect::from_min_max(
            Pos2::new(full.min.x, full.max.y - if self.statusbar { 22.0 } else { 0.0 }),
            full.max,
        );
        if self.statusbar {
            self.status_ui(ui, foot);
        }
        // 창 제목: 고른 항목 하나의 경로(없으면 지금 폴더) — N-dir
        {
            let sel = self.selection(self.active);
            let t = if sel.len() == 1 {
                sel[0].to_string_lossy().into_owned()
            } else {
                self.cur_dir(self.active)
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_default()
            };
            let t = if t.is_empty() {
                "N-dir".to_string()
            } else {
                format!("{t} — N-dir")
            };
            if t != self.title {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
                self.title = t;
            }
        }
        let outer = Rect::from_min_max(Pos2::new(full.min.x, top.max.y), Pos2::new(full.max.x, foot.min.y)).shrink(3.0);
        let tree_w = if self.show_tree {
            self.tree_w.clamp(100.0, (outer.width() * 0.6).max(100.0))
        } else {
            0.0
        };
        if self.show_tree {
            // 트리와 창 사이 경계를 끌어 너비 조절
            let gr = Rect::from_min_size(Pos2::new(outer.min.x + tree_w, outer.min.y), vec2(4.0, outer.height()));
            let g = ui.interact(gr.expand2(vec2(1.5, 0.0)), ui.scope_id().with("treew"), Sense::drag());
            if g.hovered() || g.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                ui.painter().rect_filled(gr, 0.0, GREEN.gamma_multiply(0.55));
            }
            if g.dragged() {
                if let Some(pp) = g.interact_pointer_pos() {
                    self.tree_w = (pp.x - outer.min.x - 2.0).clamp(100.0, (outer.width() * 0.6).max(100.0));
                }
            }
            if g.double_clicked() {
                self.tree_w = 220.0;
            }
        }
        let pv_w = if self.preview { (outer.width() * 0.3).min(340.0) } else { 0.0 };
        let area = Rect::from_min_max(
            outer.min + vec2(if self.show_tree { tree_w + 4.0 } else { 0.0 }, 0.0),
            outer.max - vec2(15.0 + if self.preview { pv_w + 4.0 } else { 0.0 }, 15.0),
        );
        lag::at("미리보기와 폴더 트리");
        if self.preview {
            self.preview_ui(ui, Rect::from_min_max(Pos2::new(outer.max.x - pv_w, outer.min.y), outer.max));
        }
        // 놓을 수 없는 자리(폴더 트리): 밖에서 끌어온 파일을 여기 놓아도 받지 않는다
        let mut no_drop: Vec<Rect> = vec![];
        if self.show_tree {
            no_drop.push(Rect::from_min_size(outer.min, vec2(tree_w + 4.0, outer.height())));
            self.tree_ui(
                ui,
                Rect::from_min_size(outer.min, vec2(tree_w, outer.height())),
                &mut acts,
                None,
            );
        }
        // 오른쪽·아래쪽 끝의 "창 추가" 띠
        for (side, r, tip) in [
            (
                true,
                Rect::from_min_max(
                    Pos2::new(area.max.x + 2.0, area.min.y),
                    Pos2::new(area.max.x + 15.0, area.max.y),
                ),
                "오른쪽 끝에 창 추가",
            ),
            (
                false,
                Rect::from_min_max(Pos2::new(area.min.x, area.max.y + 2.0), Pos2::new(area.max.x, outer.max.y)),
                "아래쪽 끝에 창 추가",
            ),
        ] {
            let resp = ui
                .interact(r, ui.scope_id().with(("addstrip", side)), Sense::click())
                .on_hover_text(tip);
            ui.painter().rect_filled(
                r,
                2.0,
                if resp.hovered() {
                    GREEN.gamma_multiply(0.35)
                } else {
                    Color32::from_rgb(219, 223, 228)
                },
            );
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                "+",
                FontId::proportional(13.0),
                Color32::from_rgb(70, 70, 70),
            );
            if resp.clicked() {
                acts.push(Act::AddEdge(side));
            }
        }
        let (mut rects, mut divs): (Vec<(PaneId, R)>, Vec<Div>) = (vec![], vec![]);
        self.tree.place(
            R {
                x: area.min.x,
                y: area.min.y,
                w: area.width(),
                h: area.height(),
            },
            &mut vec![],
            &mut rects,
            &mut divs,
        );

        // 구분선: 위치가 맞고 맞닿은 것은 묶어서 함께, Shift 를 누르면 그 줄만
        for (i, d) in divs.iter().enumerate() {
            let r = if d.side {
                Rect::from_min_max(
                    Pos2::new(d.pos - layout::GAP / 2.0, d.lo),
                    Pos2::new(d.pos + layout::GAP / 2.0, d.hi),
                )
            } else {
                Rect::from_min_max(
                    Pos2::new(d.lo, d.pos - layout::GAP / 2.0),
                    Pos2::new(d.hi, d.pos + layout::GAP / 2.0),
                )
            };
            let resp = ui.interact(r.expand(1.0), ui.scope_id().with(("div", &d.path, d.idx)), Sense::drag());
            if resp.hovered() || resp.dragged() {
                ctx.set_cursor_icon(if d.side {
                    egui::CursorIcon::ResizeHorizontal
                } else {
                    egui::CursorIcon::ResizeVertical
                });
            }
            if resp.drag_started() {
                self.push_undo();
                self.drag = Some(if ui.input(|i| i.modifiers.shift) {
                    vec![i]
                } else {
                    layout::linked(&divs, i)
                });
            }
            if resp.dragged() {
                if let (Some(g), Some(p)) = (&self.drag, resp.interact_pointer_pos()) {
                    let t = layout::target(&divs, g, if d.side { p.x } else { p.y });
                    for &j in g {
                        self.tree.move_div(&divs[j], t);
                    }
                    self.saved_tree = None;
                }
            }
            if resp.drag_stopped() {
                self.drag = None;
            }
            let hot = self.drag.as_ref().map_or(resp.hovered(), |g| g.contains(&i));
            if hot {
                ui.painter().rect_filled(r, 0.0, GREEN.gamma_multiply(0.55));
            }
        }

        // 창을 끌어 옮기는 중: 놓일 자리를 보여 주고, 놓으면 옮김
        if let Some(src) = self.pane_drag {
            let ar = R {
                x: area.min.x,
                y: area.min.y,
                w: area.width(),
                h: area.height(),
            };
            let (pos, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
            let d = pos.and_then(|p| layout::drop_at(&rects, ar, src, p.x, p.y));
            if down {
                // 끄는 창을 작게 줄인 반투명 그림이 마우스를 따라옴 (2.5 와 같이 폭 220)
                if let (Some(pos), Some((_, sr)), Some(pp)) = (pos, rects.iter().find(|(p, _)| *p == src), self.panes.get(&src)) {
                    let lp = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("panedrag")));
                    let k = 220.0 / sr.w.max(1.0);
                    let g = Rect::from_min_size(pos - vec2(20.0, 12.0), vec2(220.0, (sr.h * k).clamp(70.0, 260.0)));
                    let al = |c: Color32| c.gamma_multiply(0.72);
                    lp.rect_filled(g, 3.0, al(Color32::WHITE));
                    lp.rect_filled(Rect::from_min_size(g.min, vec2(g.width(), 14.0)), 3.0, al(PALE));
                    let t = &pp.tabs[pp.cur.min(pp.tabs.len() - 1)];
                    let name = t
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| t.path.to_string_lossy().into_owned());
                    lp.rect_filled(
                        Rect::from_min_size(g.min + vec2(2.0, 16.0), vec2(70.0, 12.0)),
                        1.0,
                        al(Color32::from_rgb(255, 243, 224)),
                    );
                    lp.text(
                        g.min + vec2(5.0, 22.0),
                        Align2::LEFT_CENTER,
                        &name,
                        FontId::proportional(8.5),
                        al(Color32::from_rgb(30, 30, 30)),
                    );
                    let rows = ((g.height() - 36.0) / 10.0) as usize;
                    for (n, ix) in t.shown.iter().take(rows).enumerate() {
                        if let Some(e) = t.entries.get(*ix) {
                            let y = g.min.y + 36.0 + n as f32 * 10.0;
                            lp.rect_filled(
                                Rect::from_min_size(Pos2::new(g.min.x + 5.0, y - 3.0), vec2(7.0, 6.0)),
                                1.0,
                                al(if e.dir {
                                    Color32::from_rgb(245, 196, 81)
                                } else {
                                    Color32::from_rgb(170, 178, 188)
                                }),
                            );
                            lp.with_clip_rect(g.shrink(2.0)).text(
                                Pos2::new(g.min.x + 16.0, y),
                                Align2::LEFT_CENTER,
                                &e.name,
                                FontId::proportional(8.0),
                                al(Color32::from_rgb(40, 40, 40)),
                            );
                        }
                    }
                    lp.rect_stroke(g, 3.0, Stroke::new(1.0, al(GREEN)), StrokeKind::Inside);
                }
                hand_cursor(&ctx, true);
                if let Some(d) = d {
                    let lp = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop")));
                    let r = to_rect(layout::drop_rect(&rects, ar, d));
                    lp.rect_filled(r, 2.0, GREEN.gamma_multiply(0.28));
                    lp.rect_stroke(r, 2.0, Stroke::new(2.0, GREEN), StrokeKind::Inside);
                    let label = match d {
                        layout::Drop::Swap(_) => "자리 바꾸기",
                        layout::Drop::Edge { .. } => "이쪽 끝에 길게 붙이기",
                        _ => "여기에 붙이기",
                    };
                    lp.text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(13.0),
                        Color32::from_rgb(0, 80, 66),
                    );
                }
            } else {
                if let Some(d) = d {
                    self.push_undo();
                    self.tree.apply_drop(src, d);
                    self.saved_tree = None;
                }
                self.pane_drag = None;
            }
        }

        let mut drop_to: Option<PathBuf> = None;
        let drives: Vec<(String, PathBuf)> = self.tree_kids.get(Path::new(fsx::PC)).cloned().unwrap_or_default();
        self.tree_load(&ctx, PathBuf::from(fsx::PC));
        let mut zones: Vec<(Rect, PathBuf)> = vec![];
        self.pane_at.clear();
        lag::at("파일 목록");
        for (pid, r) in rects {
            self.pane_at.push((to_rect(r), pid));
            let Some(mut pane) = self.panes.remove(&pid) else { continue };
            if !pane.tab().loaded && pane.tab().pending.is_none() {
                let p = pane.tab().path.clone();
                self.panes.insert(pid, pane);
                self.nav(&ctx, pid, p, false);
                pane = self.panes.remove(&pid).unwrap();
            }
            let cut: BTreeSet<PathBuf> = self
                .clip
                .as_ref()
                .filter(|c| c.cut)
                .map(|c| c.paths.iter().cloned().collect())
                .unwrap_or_default();
            let empty = HashMap::new();
            let px = Px {
                rename: &mut self.rename,
                cut: &cut,
                icons: &mut self.icons,
                colors: if self.use_colors { &self.colors } else { &empty },
                focus: &mut self.focus,
                places: (&drives, &self.favorites),
                cols_on: self.show_cols,
                dragging: self.file_drag.as_deref(),
                drop: &mut drop_to,
                zones: &mut zones,
            };
            pane_ui(ui, pid, to_rect(r), &mut pane, pid == self.active, &mut acts, px);
            let tr = pane.tree_rect;
            self.panes.insert(pid, pane);
            if let Some(r) = tr {
                no_drop.push(r);
                self.tree_ui(ui, r, &mut acts, Some(pid));
            }
        }

        lag::at("끌어다 놓기");
        // 파일을 끌어다 놓기: 폴더 줄 위면 그 폴더로, 아니면 그 창의 폴더로. Ctrl 을 누르면 복사, 다른 드라이브면 복사, 그 밖에는 이동
        if let Some(files) = self.file_drag.clone() {
            let (pos, down, ctrl, shift) = ui.input(|i| {
                (
                    i.pointer.latest_pos(),
                    i.pointer.primary_down(),
                    i.modifiers.command,
                    i.modifiers.shift,
                )
            });
            let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_os_string());
            let target = drop_to.clone().filter(|t| {
                files.iter().all(|f| f.parent() != Some(t.as_path()) || ctrl) && !files.iter().any(|f| t.starts_with(f))
            });
            // Ctrl = 복사, Shift = 이동, 아무것도 안 누르면 같은 드라이브는 이동·다른 드라이브는 복사
            let copy = ctrl
                || (!shift
                    && target
                        .as_ref()
                        .map_or(false, |t| files.first().map_or(false, |f| root(f) != root(t))));
            // Windows: 끄는 채로 마우스가 우리 창 밖으로 나가면 운영체제의 끌어다 놓기로 넘긴다 (탐색기·다른 프로그램에 놓을 수 있게)
            // 마우스 좌표가 잠깐 들어오지 않을 때는 운영체제에 직접 물어, 실제로 창을 벗어났을 때만 넘긴다
            #[cfg(windows)]
            let left = down
                && match pos {
                    Some(p) => !ctx.content_rect().contains(p),
                    None => win::cursor_in_window().is_none(),
                };
            #[cfg(not(windows))]
            let left = false;
            if left {
                self.file_drag = None;
                acts.push(Act::DragOut(files));
            } else if down {
                ctx.request_repaint(); // 끄는 동안은 계속 다시 그림 (가장자리 자동 스크롤이 마우스가 멈춰 있어도 이어지게)
                if let Some(p) = pos {
                    let lp = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("filedrag")));
                    let label = match &target {
                        Some(t) => format!(
                            "{}개 {} → {}",
                            files.len(),
                            if copy { "복사" } else { "이동" },
                            t.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| t.to_string_lossy().into_owned())
                        ),
                        None => format!("{}개", files.len()),
                    };
                    let g = lp.layout_no_wrap(label, FontId::proportional(FONT), Color32::WHITE);
                    let r = Rect::from_min_size(p + vec2(14.0, 14.0), g.size() + vec2(12.0, 6.0));
                    lp.rect_filled(
                        r,
                        4.0,
                        if target.is_some() {
                            GREEN
                        } else {
                            Color32::from_rgb(120, 120, 120)
                        },
                    );
                    lp.galley(r.min + vec2(6.0, 3.0), g, Color32::WHITE);
                }
            } else {
                if let Some(t) = target {
                    self.run_transfer(&ctx, files, t, !copy, None);
                }
                self.file_drag = None;
            }
        }
        // 밖에서 끌어다 놓은 파일: 놓을 때마다 한 묶음으로 따로 받는다 (묶음마다 놓은 자리와 눌린 키가 다를 수 있다)
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        #[allow(unused_mut)]
        let mut groups: Vec<DropGroup> = vec![DropGroup {
            at: None,
            temp: false,
            paths: dropped,
            keys: None,
        }];
        // Windows: 끌어 넣기를 직접 받음(win::droptarget) — 탐색기 파일은 경로로, 메일 첨부 등은 임시 폴더에 받아 쓴 파일로 들어옴
        #[cfg(windows)]
        {
            if !self.drop_ready {
                let c = ctx.clone();
                self.drop_ready = win::install_drop_target(move || c.request_repaint());
            }
            for it in win::take_drops() {
                if let Some(n) = it.note {
                    self.notice = Some(Notice {
                        text: n,
                        bad: true,
                        retry: None,
                    });
                }
                groups.push(DropGroup {
                    at: it.at.map(|(x, y)| Pos2::new(x, y) / ctx.pixels_per_point()),
                    temp: it.temp,
                    paths: it.paths,
                    keys: Some((it.ctrl, it.shift)),
                });
            }
        }
        // 놓기 영역: 창 전체(그 창의 폴더) → 목록 자리 → 폴더 줄 순으로 쌓아 두고, 찾을 때는 뒤에서부터(가장 구체적인 것 먼저)
        let mut all: Vec<(Rect, PathBuf)> = self
            .pane_at
            .iter()
            .filter_map(|(r, pid)| Some((*r, self.cur_dir(*pid)?)))
            .collect();
        all.extend(zones);
        all.extend(no_drop.into_iter().map(|r| (r, PathBuf::new()))); // 빈 경로 = 놓을 수 없는 자리 (맨 뒤 = 가장 먼저 걸림)
        self.zones = all;
        // Windows: 끄는 동안의 커서(복사·이동)를 정하려면 끌어 넣기 수신부가 놓기 영역을 알아야 한다 (화소 단위로 넘김)
        #[cfg(windows)]
        {
            let k = ctx.pixels_per_point();
            win::set_drop_zones(
                self.zones
                    .iter()
                    .map(|(r, d)| ([r.min.x * k, r.min.y * k, r.max.x * k, r.max.y * k], d.clone()))
                    .collect(),
            );
        }
        // 밖에서 끌어온 것이 우리 창 위에 머무는 동안: 놓일 창에 녹색 테두리, 폴더 줄 위면 그 줄을 강조 (놓으면 어디로 들어가는지 미리 보이게)
        #[cfg(windows)]
        let hover = win::drag_hover().map(|(x, y)| Pos2::new(x, y) / ctx.pixels_per_point());
        #[cfg(not(windows))]
        let hover: Option<Pos2> = None;
        if let Some(p) = hover.or(self.fake_hover) {
            let spot = self.zones.iter().rev().find(|(r, _)| r.contains(p)).cloned();
            let pane = self.pane_at.iter().find(|(r, _)| r.contains(p)).copied();
            if let (Some((zr, dir)), Some((pr, pid))) = (spot, pane) {
                if !dir.as_os_str().is_empty() && dir != Path::new(fsx::PC) {
                    let lp = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drophint")));
                    lp.rect_stroke(pr.shrink(1.0), 0.0, Stroke::new(3.0, GREEN), StrokeKind::Inside);
                    if self.cur_dir(pid).as_deref() != Some(dir.as_path()) {
                        lp.rect_filled(zr, 0.0, GREEN.gamma_multiply(0.32)); // 폴더 줄
                        lp.rect_stroke(zr, 0.0, Stroke::new(1.5, GREEN), StrokeKind::Inside);
                    }
                }
            }
        }
        for g in groups {
            self.take_in(&ctx, g, &drop_to);
        }
        lag::at("도구 창");
        self.windows_ui(&ctx, &mut acts);
        self.tools_ui(&ctx, &mut acts);
        // 다른 탭으로 옮겼거나, 이름 칸이 초점을 잃은 채 남으면(보이지 않게 굴러감 등) 고친 이름을 저장하고 닫는다
        if let Some(r) = self.rename.as_ref().filter(|r| !r.focus) {
            if (r.tab != self.tab_id() || !ctx.memory(|m| m.has_focus(rename_id())))
                && !acts.iter().any(|a| matches!(a, Act::CommitRename(..) | Act::RenameStep(_)))
            {
                acts.push(Act::CommitRename(r.path.clone(), r.text.clone()));
            }
        }
        if self.rename.is_none() {
            if let Some(d) = self.renamed.take() {
                for t in self
                    .panes
                    .values_mut()
                    .flat_map(|p| p.tabs.iter_mut())
                    .filter(|t| t.path == d)
                {
                    t.follow = t.sel.iter().next().cloned().filter(|_| t.sel.len() == 1);
                }
                self.reload_dirs(&ctx, &[d], &[]);
            }
        }
        for a in acts {
            let a = match a {
                Act::CloseTab(p, usize::MAX) => Act::CloseTab(p, self.panes.get(&p).map_or(0, |pp| pp.cur)),
                Act::DupTab(p, usize::MAX) => Act::DupTab(p, self.panes.get(&p).map_or(0, |pp| pp.cur)),
                x => x,
            };
            lag::at(if matches!(a, Act::DragOut(_)) {
                lag::DRAG
            } else {
                "명령 실행"
            });
            self.apply(&ctx, a);
        }

        if !self.script.is_empty() {
            // 시험용 명령 실행 (NDIR_SCRIPT)
            ctx.request_repaint();
            let now = self.t0.elapsed().as_secs_f32();
            while self.script.first().map_or(false, |c| c.0 <= now) {
                let (_, cmd) = self.script.remove(0);
                let a = self.active;
                let (op, arg) = cmd.split_once(' ').unwrap_or((cmd.as_str(), ""));
                match op {
                    "preset" => self.apply(
                        &ctx,
                        Act::Preset(match arg.parse().unwrap_or(4) {
                            1 => 0,
                            2 => 1,
                            3 => 4,
                            _ => 5,
                        }),
                    ),
                    "kind" => self.apply(&ctx, Act::Preset(arg.parse().unwrap_or(5))),
                    "newtab" => self.apply(&ctx, Act::NewTab(a)),
                    "closetab" => {
                        let i = arg.parse().unwrap_or(0);
                        self.apply(&ctx, Act::CloseTab(a, i));
                    }
                    "seltab" => {
                        let i = arg.parse().unwrap_or(0);
                        self.apply(&ctx, Act::SelTab(a, i));
                    }
                    "reopen" => self.apply(&ctx, Act::ReopenTab(a)),
                    "nav" if arg == fsx::PC => self.apply(&ctx, Act::Nav(a, arg.into())),
                    "nav" => self.apply(&ctx, Act::Nav(a, home().join(arg))),
                    "active" => {
                        let v = self.tree.pane_list();
                        self.active = v[arg.parse::<usize>().unwrap_or(0).min(v.len() - 1)];
                    }
                    "filter" => {
                        if let Some(p) = self.panes.get_mut(&a) {
                            p.filter = arg.to_string();
                        }
                        self.apply(&ctx, Act::Refilter(a));
                    }
                    "selall" => {
                        if let Some(p) = self.panes.get_mut(&a) {
                            let t = p.tab();
                            t.sel = t.shown.iter().map(|&i| t.entries[i].path.clone()).collect();
                        }
                    }
                    "sort" => self.apply(&ctx, Act::SortBy(a, arg.parse().unwrap_or(0))),
                    "undofiles" => self.apply(&ctx, Act::UndoFiles),
                    "undo" => self.apply(&ctx, Act::Undo),
                    "split" => self.apply(&ctx, Act::Split(a, arg == "r")),
                    "addedge" => self.apply(&ctx, Act::AddEdge(arg == "r")),
                    "up" => self.apply(&ctx, Act::Up(a)),
                    "move" => {
                        let w: Vec<&str> = arg.split(' ').collect();
                        self.apply(&ctx, Act::Move(w[0].parse().unwrap_or(1), w.len() > 1));
                    }
                    "tree" => self.apply(&ctx, Act::ToggleTree),
                    "treeopen" => self.apply(&ctx, Act::TreeToggle(home().join(arg))),
                    "fav" => self.apply(&ctx, Act::FavAdd),
                    "favorg" => self.apply(&ctx, Act::FavOrganize),
                    "sizes" => self.apply(&ctx, Act::FolderSizes),
                    "help" => self.apply(&ctx, Act::Help),
                    "find" => {
                        self.apply(&ctx, Act::FindOpen);
                        if let Some(f) = &mut self.find {
                            f.query = arg.to_string();
                            f.running = true;
                            let (tx, rx) = channel();
                            f.rx = Some(rx);
                            f.here = true;
                            let (root, q, cancel, c2) = (f.root.clone(), f.query.clone(), f.cancel.clone(), ctx.clone());
                            std::thread::spawn(move || {
                                extra::find(vec![root], q, cancel, false, tx, move || c2.request_repaint())
                            });
                        }
                    }
                    // findall <이름>: 디스크 전체에서 찾기 (찾기 창의 [찾기]를 누른 것과 같게)
                    // findin 폴더::검색어 — 그 폴더 안에서만 찾기
                    "findin" => {
                        if let Some((d, q)) = arg.split_once("::") {
                            self.apply(&ctx, Act::FindIn(PathBuf::from(d)));
                            if let Some(f) = &mut self.find {
                                f.query = q.to_string();
                            }
                        }
                    }
                    "findall" => {
                        self.apply(&ctx, Act::FindOpen);
                        if let Some(f) = &mut self.find {
                            f.query = arg.to_string();
                            f.here = false;
                        }
                    }
                    // type <글자>: 목록에서 글자를 친 것처럼
                    "type" => self.inject.push(egui::Event::Text(arg.to_string())),
                    // tool <이름> [값]: 도구 창 시험
                    "tool" => self.tool_test(&ctx, arg),
                    "reveal" => self.apply(&ctx, Act::Reveal(home().join(arg))),
                    "preview" => self.apply(&ctx, Act::TogglePreview),
                    "zip" => self.apply(&ctx, Act::Zip),
                    "unzip" => self.apply(&ctx, Act::Unzip),
                    "laysave" => self.apply(&ctx, Act::LayoutSave(arg.to_string())),
                    "layload" => {
                        let f = layout_dir().join(format!("{arg}.ndir"));
                        self.apply(&ctx, Act::LayoutLoad(f));
                    }
                    "sync" => self.apply(&ctx, Act::ToggleSync),
                    "export" => self.apply(&ctx, Act::ExportList(arg.parse().unwrap_or(0))),
                    "batch" => {
                        self.apply(&ctx, Act::BatchOpen);
                        if let Some(b) = &mut self.batch {
                            b.pattern = arg.to_string();
                        }
                    }
                    "batchgo" => self.apply(&ctx, Act::BatchApply),
                    "view" => self.apply(&ctx, Act::ViewMode(a, arg.parse().unwrap_or(1))),
                    // alt 1 / alt 0: Alt 를 누른 채인 것처럼 (끌어서 상자 선택 시험)
                    "alt" => self.inject.push(egui::Event::ModifiersChanged(if arg == "1" {
                        Modifiers::ALT
                    } else {
                        Modifiers::NONE
                    })),
                    "panetree" => self.apply(&ctx, Act::PaneTree(a)),
                    "open" => self.apply(&ctx, Act::Open(home().join(arg))),
                    "colors" => self.apply(&ctx, Act::ColorsOpen),
                    "nexttab" => self.apply(&ctx, Act::NextTab(1)),
                    "nextpane" => self.apply(&ctx, Act::NextPane(1)),
                    "rename" => self.apply(&ctx, Act::StartRename),
                    "tabkey" => self.inject.push(egui::Event::Key {
                        key: Key::Tab,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }),
                    "sendto" => self.apply(&ctx, Act::SendTo(false)),
                    "altmenu" => self.alt_menu = arg.chars().next(),
                    "f4" => self.apply(&ctx, Act::Focus(4)),
                    "f8" => self.apply(&ctx, Act::Focus(3)),
                    "addpane" => self.apply(&ctx, Act::Focus(5)),
                    "keyleft" => self.inject.push(egui::Event::Key {
                        key: Key::ArrowLeft,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }),
                    // hover <x> <y>: 밖에서 끌어온 것이 그 자리에 머무는 것처럼 (놓일 자리 표시 시험). hover 만 쓰면 해제
                    "hover" => {
                        let w: Vec<f32> = arg.split(' ').filter_map(|x| x.parse().ok()).collect();
                        self.fake_hover = (w.len() == 2).then(|| Pos2::new(w[0], w[1]));
                    }
                    // key <이름>: 아무 키나 한 번 누름 (예: key ArrowRight, key Enter)
                    "key" => {
                        if let Some(k) = Key::from_name(arg) {
                            self.inject.push(egui::Event::Key {
                                key: k,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: Modifiers::NONE,
                            });
                        }
                    }
                    "keydown" => self.inject.push(egui::Event::Key {
                        key: Key::ArrowDown,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }),
                    "closelast" => {
                        let a = self.active;
                        self.apply(&ctx, Act::CloseTab(a, usize::MAX));
                    }
                    "drop" => {
                        // drop <옮길 창 번호> <x> <y>
                        let w: Vec<f32> = arg.split(' ').filter_map(|x| x.parse().ok()).collect();
                        let (mut rc, mut dv) = (vec![], vec![]);
                        let ar = R {
                            x: 3.0,
                            y: 27.0,
                            w: 1179.0,
                            h: 715.0,
                        };
                        self.tree.place(ar, &mut vec![], &mut rc, &mut dv);
                        let src = self.tree.pane_list()[w[0] as usize];
                        if let Some(d) = layout::drop_at(&rc, ar, src, w[1], w[2]) {
                            self.push_undo();
                            self.tree.apply_drop(src, d);
                        }
                    }
                    "sel" => {
                        if let Some(p) = self.panes.get_mut(&a) {
                            let t = p.tab();
                            t.sel = t
                                .entries
                                .iter()
                                .filter(|e| arg.split(',').any(|n| n == e.name))
                                .map(|e| e.path.clone())
                                .collect();
                        }
                    }
                    "copy" => self.apply(&ctx, Act::Copy(false)),
                    "cut" => self.apply(&ctx, Act::Copy(true)),
                    "paste" => self.apply(&ctx, Act::Paste),
                    "retry" => self.apply(&ctx, Act::Retry),
                    "delete" => self.apply(&ctx, Act::Delete),
                    "newfolder" => self.apply(&ctx, Act::NewFolder),
                    "rename" => {
                        let v = self.selection(a);
                        if let Some(p) = v.first() {
                            self.apply(&ctx, Act::CommitRename(p.clone(), arg.to_string()));
                        }
                    }
                    "show" => {}
                    "mmove" | "mdown" | "mup" => {
                        let w: Vec<f32> = arg.split(' ').filter_map(|x| x.parse().ok()).collect();
                        let pos = Pos2::new(w[0], w[1]);
                        self.inject.push(egui::Event::PointerMoved(pos));
                        if op != "mmove" {
                            self.inject.push(egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed: op == "mdown",
                                modifiers: Modifiers::NONE,
                            });
                        }
                    }
                    "div" => {
                        // div <세로줄 번호> <위치> [shift]
                        let w: Vec<&str> = arg.split(' ').collect();
                        let (mut rc, mut dv) = (vec![], vec![]);
                        self.tree.place(
                            R {
                                x: 3.0,
                                y: 29.0,
                                w: 1194.0,
                                h: 728.0,
                            },
                            &mut vec![],
                            &mut rc,
                            &mut dv,
                        );
                        let v: Vec<usize> = (0..dv.len()).filter(|&i| dv[i].side).collect();
                        let g = if w.len() > 2 {
                            vec![v[w[0].parse::<usize>().unwrap()]]
                        } else {
                            layout::linked(&dv, v[w[0].parse::<usize>().unwrap()])
                        };
                        let t = layout::target(&dv, &g, w[1].parse().unwrap());
                        for &j in &g {
                            self.tree.move_div(&dv[j], t);
                        }
                    }
                    _ => {}
                }
                let st: Vec<String> = self
                    .tree
                    .pane_list()
                    .iter()
                    .map(|id| {
                        let p = &self.panes[id];
                        format!(
                            "[{}{}{}]",
                            if *id == self.active { "*" } else { "" },
                            p.tabs
                                .iter()
                                .enumerate()
                                .map(|(i, t)| format!("{}{}", if i == p.cur { ">" } else { "" }, t.name()))
                                .collect::<Vec<_>>()
                                .join(","),
                            p.err
                                .as_ref()
                                .map(|e| format!(" ERR:{}", e.0.file_name().unwrap_or_default().to_string_lossy()))
                                .unwrap_or_default()
                        )
                    })
                    .collect();
                let p = &self.panes[&self.active];
                let t = &p.tabs[p.cur.min(p.tabs.len() - 1)];
                println!(
                    "{cmd:<22} => {} hidden={} | 활성창 {}개 보임, {}개 선택, 위치={} | 클립보드 {} | 알림: {}",
                    st.join(" "),
                    self.hidden.len(),
                    t.shown.len(),
                    t.sel.len(),
                    t.name(),
                    self.clip.as_ref().map_or("없음".to_string(), |c| format!(
                        "{}개{}",
                        c.paths.len(),
                        if c.cut { "(잘라냄)" } else { "" }
                    )),
                    self.notice.as_ref().or(self.shown.as_ref().map(|s| &s.0)).map_or("", |n| n.text.as_str())
                );
            }
        }
    }
}

/// 밖에서 끌어다 놓은 한 묶음
struct DropGroup {
    at: Option<Pos2>, // 놓은 자리 (모르면 None)
    temp: bool,       // 임시 폴더에 받아 둔 것(메일 첨부 등)인가
    paths: Vec<PathBuf>,
    keys: Option<(bool, bool)>, // 놓는 순간의 (Ctrl, Shift). 모르면 None
}

impl App {
    /// 밖에서 끌어다 놓은 한 묶음을 받는다: 놓은 자리의 창을 활성 창으로 만들고(놓은 곳이 곧 작업하는 곳) 그 창의 폴더로 받는다.
    /// 자리를 알 수 없을 때만 마우스 위치, 그것도 없으면 활성 창으로 받는다
    fn take_in(&mut self, ctx: &egui::Context, g: DropGroup, drop_to: &Option<PathBuf>) {
        if g.paths.is_empty() {
            return;
        }
        let at = g.at;
        #[cfg(windows)]
        let at = at.or_else(|| win::cursor_in_window().map(|(x, y)| Pos2::new(x, y) / ctx.pixels_per_point()));
        // 놓은 자리의 폴더: 폴더 줄 위면 그 폴더, 아니면 그 창의 폴더
        let spot = at.and_then(|p| self.zones.iter().rev().find(|(r, _)| r.contains(p)).map(|z| z.1.clone()));
        // 자리를 아는데 놓기 영역이 아니면(폴더 트리·메뉴 줄·상태 표시줄 등) 받지 않는다. 활성 창으로 대신 받으면 파일이 엉뚱한 폴더로 옮겨진다
        if at.is_some() && spot.as_ref().map_or(true, |d| d.as_os_str().is_empty()) {
            self.notice = Some(Notice {
                text: "여기에는 놓을 수 없습니다 (파일 목록이 있는 창 위에 놓아 주세요)".into(),
                bad: true,
                retry: None,
            });
            return;
        }
        let pane = at.and_then(|p| self.pane_at.iter().find(|(r, _)| r.contains(p)).map(|x| x.1));
        if let Some(pid) = pane {
            self.active = pid;
        }
        let no_place = Notice {
            text: "놓을 폴더를 찾지 못했습니다 (ZIP 안·내 PC 에는 놓을 수 없습니다)".into(),
            bad: true,
            retry: None,
        };
        if g.temp {
            let target = spot
                .or_else(|| self.cur_dir(self.active))
                .filter(|d| d != Path::new(fsx::PC) && d.is_dir());
            match target {
                // 임시 폴더에 받아 둔 것이므로 '이동'. 클립보드와는 상관없는 작업이라는 표시로 u64::MAX
                Some(t) => self.run_transfer(ctx, g.paths, t, true, Some(u64::MAX)),
                None => self.notice = Some(no_place),
            }
            return;
        }
        let (lay, dropped): (Vec<PathBuf>, Vec<PathBuf>) = g
            .paths
            .into_iter()
            .partition(|p| p.extension().map_or(false, |x| x == "ndir"));
        if let Some(f) = lay.first() {
            let d = layout_dir();
            let _ = std::fs::create_dir_all(&d);
            let to = ops::free_name(&d, &f.file_name().unwrap_or_default().to_string_lossy(), "");
            let _ = std::fs::copy(f, &to);
            self.scan_layouts();
            self.load_layout_file(&to);
        }
        if dropped.is_empty() {
            return;
        }
        let target = spot
            .or_else(|| drop_to.clone())
            .or_else(|| self.cur_dir(self.active))
            .filter(|d| d != Path::new(fsx::PC) && d.is_dir());
        let Some(t) = target else {
            self.notice = Some(no_place);
            return;
        };
        {
            let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_os_string());
            let files: Vec<PathBuf> = dropped
                .into_iter()
                .filter(|f| f.parent() != Some(t.as_path()) && !t.starts_with(f))
                .collect();
            // 탐색기와 같은 규칙: 같은 드라이브면 이동, 다른 드라이브면 복사 (Ctrl 을 누르고 있으면 복사, Shift 면 이동)
            let (ctrl, shift) = g
                .keys
                .unwrap_or_else(|| ctx.input(|i| (i.modifiers.command, i.modifiers.shift)));
            let copy = ctrl || (!shift && files.first().map_or(true, |f| root(f) != root(&t)));
            if !files.is_empty() {
                self.run_transfer(ctx, files, t, !copy, None);
            }
        }
    }
}

impl App {
    /// 위쪽 메뉴 하나를 등록한다: Alt+글자로 불렸으면 열고, ←→ 이동에 쓰도록 목록에 넣는다
    fn menu_slot(&mut self, ui: &egui::Ui, mr: &egui::Response, letter: char, bar: &mut Vec<(char, egui::Id)>) {
        let id = egui::Popup::default_response_id(mr);
        if self.alt_menu == Some(letter) {
            self.alt_menu = None;
            egui::Popup::open_id(ui.ctx(), id);
            // 다른 곳에 남아 있는 초점을 놓는다 — 남아 있으면 메뉴 안에서 ↑↓ 가 먹지 않는다
            ui.ctx().memory_mut(|m| {
                if let Some(f) = m.focused() {
                    m.surrender_focus(f);
                }
            });
            ui.ctx().request_repaint(); // 메뉴가 그려진 화면이 한 번 있어야 첫 방향키부터 먹는다
        }
        bar.push((letter, id));
    }

    /// 위쪽 메뉴가 열려 있을 때 ← → 로 옆 메뉴로 넘어간다 (하위 메뉴가 열려 있으면 그쪽이 먼저: ← 는 하위 메뉴 닫기, → 는 하위 메뉴 열기)
    fn menu_side_keys(&mut self, ctx: &egui::Context, bar: &[(char, egui::Id)]) {
        use egui::containers::menu::MenuState;
        let Some(k) = bar.iter().position(|(_, id)| egui::Popup::is_id_open(ctx, *id)) else {
            self.menu_side = (None, false);
            return;
        };
        let sub_open = MenuState::from_id(ctx, bar[k].1, |s| s.open_item.is_some());
        let (pending_right, sub_was) = std::mem::replace(&mut self.menu_side, (None, sub_open));
        let (left, right) = ctx.input(|i| (i.key_pressed(Key::ArrowLeft), i.key_pressed(Key::ArrowRight)));
        let n = bar.len();
        let mut go = None;
        // → 는 한 화면 기다렸다가 넘어간다: 그사이 하위 메뉴가 열렸으면 하위 메뉴가 있는 항목이었던 것이므로 넘어가지 않는다
        if pending_right == Some(bar[k].0) && !sub_open && !sub_was {
            go = Some((k + 1) % n);
        }
        if !sub_open && !sub_was {
            if left {
                go = Some((k + n - 1) % n);
            } else if right {
                self.menu_side.0 = Some(bar[k].0);
                ctx.request_repaint();
            }
        }
        if let Some(t) = go {
            egui::Popup::close_id(ctx, bar[k].1);
            self.alt_menu = Some(bar[t].0);
            self.menu_side = (None, false);
            ctx.request_repaint();
        }
    }
}
