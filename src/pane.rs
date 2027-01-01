//! 탐색창 하나를 그림: 머리줄(주소·단추), 탭줄, 파일 목록(자세히/큰 아이콘), 아래 도구줄
use super::*;

pub(crate) fn pane_ui(ui: &mut egui::Ui, pid: PaneId, rect: Rect, pane: &mut Pane, active: bool, acts: &mut Vec<Act>, px: Px) {
    let Px {
        rename,
        cut,
        icons,
        colors,
        focus,
        places,
        cols_on,
        dragging,
        drop,
        zones,
    } = px;
    let p = ui.painter().clone();
    p.rect_filled(rect, 0.0, Color32::WHITE);
    if ui.rect_contains_pointer(rect) && ui.input(|i| i.pointer.any_pressed()) && !active {
        acts.push(Act::Activate(pid));
    }
    let inner = rect.shrink(2.0);
    let mut y = inner.min.y;
    let mut row = |h: f32| {
        let r = Rect::from_min_size(Pos2::new(inner.min.x, y), vec2(inner.width(), h));
        y += h;
        r
    };

    // 1) 머리줄: 이동 단추 + 주소
    let head = row(24.0);
    p.rect_filled(head, 0.0, if active { PALE } else { HEAD });
    let (path, can_back, can_fwd, busy) = {
        let t = pane.tab();
        (t.path.clone(), t.hpos > 0, t.hpos + 1 < t.hist.len(), t.pending.is_some())
    };
    let mut h = ui.new_child(
        UiBuilder::new()
            .max_rect(head.shrink2(vec2(3.0, 1.0)))
            .layout(Layout::left_to_right(Align::Center))
            .id_salt((pid, "head")),
    );
    h.spacing_mut().item_spacing.x = 1.0;
    // 창이 좁아지면 주소 칸이 먼저 줄어들고, 아이콘은 끝까지 남김. 아주 좁을 때만 덜 쓰는 것부터 하나씩 숨김
    let hw = head.width();
    // 2.5 와 같은 구성: 손잡이·뒤로·앞으로·위·새로 고침·주소·내 PC·정렬·창 추가·닫기. 좁아지면 주소 칸이 먼저 줄고(최소 70),
    // 그래도 모자라면 새로 고침 → 앞으로 → 내 PC → 정렬 → 뒤로 → 창 추가 → 위 순서로 숨김
    let mut show = [true; 7]; // 0 새로 고침, 1 앞으로, 2 내 PC, 3 정렬, 4 뒤로, 5 창 추가, 6 위
    let mut need = 21.0 * 10.0 + 70.0 + 14.0 + 8.0;
    for k in 0..7 {
        if need > hw {
            show[k] = false;
            need -= 21.0;
        }
    }
    let show_addr = hw >= 21.0 * 4.0 + 40.0;
    let grip = icon(
        &mut h,
        Ic::Grip,
        "끌어서 이 창을 다른 자리로 옮기기\n· 다른 창의 가장자리에 놓으면 그 창 옆으로\n· 다른 창의 가운데에 놓으면 서로 자리 바꿈\n· 화면 맨 바깥 가장자리에 놓으면 그쪽 끝에 길게(전체 높이·전체 폭) 붙음",
        Sense::drag(),
    );
    if grip.hovered() && !grip.dragged() {
        hand_cursor(h.ctx(), h.input(|i| i.pointer.primary_down()));
    }
    if grip.drag_started() {
        acts.push(Act::DragPane(pid));
    }
    let nav = |h: &mut egui::Ui, k: Ic, tip: &str, on: bool| -> bool {
        h.add_enabled_ui(on, |h| icon(h, k, tip, Sense::click()).clicked()).inner
    };
    if show[4] && nav(&mut h, Ic::Back, "뒤로 (Alt+←)", can_back) {
        acts.push(Act::Back(pid));
    }
    if show[1] && nav(&mut h, Ic::Fwd, "앞으로 (Alt+→)", can_fwd) {
        acts.push(Act::Fwd(pid));
    }
    if show[6] && nav(&mut h, Ic::UpDir, "상위 폴더 (Backspace)", path != Path::new(fsx::PC)) {
        acts.push(Act::Up(pid));
    }
    if show[0] && icon(&mut h, Ic::Refresh, "새로 고침 (F5)", Sense::click()).clicked() {
        acts.push(Act::Reload(pid));
    }
    h.with_layout(Layout::right_to_left(Align::Center), |h| {
        if icon(h, Ic::Close, "이 탐색창 닫기", Sense::click()).clicked() {
            acts.push(Act::ClosePane(pid));
        }
        if show[5] {
            let add = icon(
                h,
                Ic::AddPane,
                "창 추가하기 (Ctrl+B) — 누르면 이 창의 위·아래·왼쪽·오른쪽 중 붙일 자리를 고름. 방향키로도 고를 수 있음",
                Sense::click(),
            );
            if *focus == Some((pid, 5)) {
                egui::Popup::open_id(h.ctx(), egui::Popup::default_response_id(&add));
                *focus = None;
            }
            egui::Popup::menu(&add).show(|ui| split_picker(ui, pid, acts));
        }
        if show[3] {
            let so = icon(
                h,
                Ic::SortIc,
                "정렬 방법 고르기 (이 탭에만 적용, 폴더를 옮겨도 유지)",
                Sense::click(),
            );
            let cur = pane.tab().sort;
            egui::Popup::menu(&so).show(|ui| sort_menu(ui, pid, cur, acts));
        }
        if show[2] {
            let pc = icon(
                h,
                Ic::Pc,
                "내 PC · 드라이브 · 자주 쓰는 폴더 · 즐겨찾기로 바로 가기",
                Sense::click(),
            );
            if *focus == Some((pid, 3)) {
                egui::Popup::open_id(h.ctx(), egui::Popup::default_response_id(&pc));
                *focus = None;
            }
            egui::Popup::menu(&pc).show(|ui| {
                if menu_item(ui, fsx::PC, "") {
                    acts.push(Act::Nav(pid, PathBuf::from(fsx::PC)));
                }
                for (n, d) in places.0 {
                    if menu_item(ui, &format!("    {n}"), "") {
                        acts.push(Act::Nav(pid, d.clone()));
                    }
                }
                ui.separator();
                for (label, d) in [("바탕화면", user_dir(0)), ("문서", user_dir(1)), ("다운로드", user_dir(2))] {
                    if menu_item(ui, label, "") {
                        acts.push(Act::Nav(pid, d));
                    }
                }
                if !places.1.is_empty() {
                    ui.separator();
                }
                for f in places.1 {
                    if menu_item(
                        ui,
                        &format!(
                            "★ {}",
                            f.file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| f.to_string_lossy().into_owned())
                        ),
                        "",
                    ) {
                        acts.push(Act::Nav(pid, f.clone()));
                    }
                }
            });
        }
        if show_addr {
            // 지나온 폴더 목록(최근 것부터, 중복 없이) — 주소 칸 오른쪽 ▾ 또는 F4
            let (dr, dresp) = h.allocate_exact_size(vec2(14.0, 20.0), Sense::click());
            let dresp = dresp.on_hover_text("지나온 폴더 목록 (F4)");
            h.painter().rect_filled(dr, 0.0, Color32::WHITE);
            if dresp.hovered() {
                h.painter().rect_filled(dr, 2.0, Color32::from_rgb(225, 236, 247));
            }
            {
                let c = dr.center();
                let st = Stroke::new(1.3, Color32::from_rgb(70, 78, 88));
                h.painter().line_segment([c + vec2(-3.5, -1.5), c + vec2(0.0, 2.0)], st);
                h.painter().line_segment([c + vec2(0.0, 2.0), c + vec2(3.5, -1.5)], st);
            }
            let open_hist = *focus == Some((pid, 4));
            if open_hist {
                egui::Popup::open_id(h.ctx(), egui::Popup::default_response_id(&dresp));
                *focus = Some((pid, 1));
            }
            egui::Popup::menu(&dresp).show(|ui| {
                let mut seen: Vec<&PathBuf> = vec![];
                for d in pane.tab().hist.iter().rev() {
                    if !seen.contains(&d) {
                        seen.push(d);
                    }
                }
                for d in seen.into_iter().take(20) {
                    if menu_item(ui, &d.to_string_lossy(), "") {
                        acts.push(Act::Nav(pid, d.clone()));
                    }
                }
            });
            if !pane.addr_edit {
                pane.addr = path.to_string_lossy().into_owned();
            }
            let r = h.add(
                egui::TextEdit::singleline(&mut pane.addr)
                    .desired_width(f32::INFINITY)
                    .font(FontId::proportional(FONT)),
            );
            if *focus == Some((pid, 1)) {
                r.request_focus();
                *focus = None;
            }
            // 주소창에 들어가면(클릭·Ctrl+L·F4) 전체를 선택해 둠: 바로 새 경로를 치거나 Ctrl+C 로 복사할 수 있게
            if r.gained_focus() {
                let mut st = egui::TextEdit::load_state(h.ctx(), r.id).unwrap_or_default();
                st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(pane.addr.chars().count()),
                )));
                st.store(h.ctx(), r.id);
            }
            pane.addr_edit = r.has_focus();
            if r.lost_focus() && h.input(|i| i.key_pressed(Key::Enter)) {
                acts.push(Act::Nav(pid, PathBuf::from(pane.addr.trim().trim_matches('"'))));
            }
        }
    });

    // 2) 탭줄: 많아지면 긴 탭부터 폭을 줄여 전부 보이게
    let tabs = row(22.0);
    p.rect_filled(tabs, 0.0, Color32::from_rgb(236, 236, 236));
    let names: Vec<String> = pane.tabs.iter().map(|t| t.name()).collect();
    let labels: Vec<String> = pane
        .tabs
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let dup = names.iter().filter(|n| **n == names[i]).count() > 1; // 같은 이름이 여럿이면 상위 폴더도 표시
            match (dup, t.path.parent().and_then(|q| q.file_name())) {
                (true, Some(par)) => format!("{} / {}", par.to_string_lossy(), names[i]),
                _ => names[i].clone(),
            }
        })
        .collect();
    let font = FontId::proportional(FONT);
    let (xw, pad) = (16.0, 18.0);
    let nat: Vec<f32> = labels
        .iter()
        .map(|l| ui.painter().layout_no_wrap(l.clone(), font.clone(), Color32::BLACK).size().x + pad + xw)
        .collect();
    let room = tabs.width() - 28.0;
    let cap = layout::fill(&nat, room, 26.0 + xw);
    let tight = cap.map_or(false, |c| c < 72.0);
    let cap2 = if tight {
        layout::fill(&nat.iter().map(|w| w - xw).collect::<Vec<_>>(), room - xw, 26.0)
    } else {
        cap
    };
    let ws: Vec<f32> = (0..pane.tabs.len())
        .map(|i| match (cap2, tight) {
            (None, _) => nat[i],
            (Some(c), false) => nat[i].min(c),
            (Some(c), true) => {
                if i == pane.cur {
                    nat[i].min(c + xw)
                } else {
                    (nat[i] - xw).min(c)
                }
            }
        })
        .collect();
    let mut x = tabs.min.x;
    for i in 0..pane.tabs.len() {
        let cur = i == pane.cur;
        let show_x = !tight || cur;
        let w = ws[i];
        let r = Rect::from_min_size(Pos2::new(x, tabs.min.y), vec2(w, tabs.height()));
        x += w;
        if r.min.x > tabs.max.x - 28.0 {
            break;
        }
        let resp = ui
            .interact(r, ui.scope_id().with((pid, "tab", pane.tabs[i].id)), Sense::click_and_drag())
            .on_hover_text(pane.tabs[i].path.to_string_lossy());
        p.rect_filled(
            r.shrink2(vec2(0.5, 0.0)),
            0.0,
            if cur {
                Color32::WHITE
            } else {
                Color32::from_rgb(228, 228, 228)
            },
        );
        p.rect_stroke(
            r.shrink2(vec2(0.5, 0.0)),
            0.0,
            Stroke::new(1.0, Color32::from_rgb(200, 200, 200)),
            StrokeKind::Inside,
        );
        if cur {
            p.rect_filled(Rect::from_min_size(r.min, vec2(r.width(), 3.0)), 0.0, ORANGE);
        }
        let tr = Rect::from_min_max(
            Pos2::new(r.min.x + 8.0, r.min.y),
            Pos2::new(r.max.x - if show_x { xw + 2.0 } else { 6.0 }, r.max.y),
        );
        if tr.width() > 6.0 {
            let g = egui::WidgetText::from(labels[i].as_str()).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                tr.width(),
                font.clone(),
            );
            p.with_clip_rect(tr).galley(
                Pos2::new(tr.min.x, tr.center().y - g.size().y / 2.0 + 1.0),
                g,
                Color32::from_rgb(40, 40, 40),
            );
        }
        let mut closed = false;
        if show_x {
            let xr = Rect::from_center_size(Pos2::new(r.max.x - xw / 2.0 - 2.0, r.center().y + 1.0), vec2(13.0, 13.0));
            let xresp = ui
                .interact(xr, ui.scope_id().with((pid, "tabx", pane.tabs[i].id)), Sense::click())
                .on_hover_text("탭 닫기 (Ctrl+W)");
            if xresp.hovered() {
                p.rect_filled(xr, 3.0, Color32::from_rgb(229, 115, 115));
            }
            p.text(
                xr.center(),
                Align2::CENTER_CENTER,
                "×",
                FontId::proportional(12.0),
                Color32::from_rgb(90, 90, 90),
            );
            if xresp.clicked() {
                acts.push(Act::CloseTab(pid, i));
                closed = true;
            }
        }
        if !closed {
            if resp.clicked() {
                acts.push(Act::SelTab(pid, i));
            }
            if resp.middle_clicked() {
                acts.push(Act::CloseTab(pid, i));
            }
            // 탭을 끌어서 순서 바꾸기: 옆 탭 자리로 넘어가면 그 탭과 자리를 바꿈 (바꾼 뒤의 제자리 안에 들어왔을 때만 — 폭이 달라도 왔다 갔다 하지 않게)
            if resp.drag_started() {
                acts.push(Act::SelTab(pid, i));
            }
            if resp.dragged() {
                if let Some(px) = ui.input(|k| k.pointer.latest_pos()).map(|q| q.x) {
                    if i > 0 && px < r.min.x && px < r.min.x - ws[i - 1] + w {
                        acts.push(Act::MoveTab(pid, i, i - 1));
                    } else if i + 1 < ws.len() && px > r.max.x && px > r.min.x + ws[i + 1] {
                        acts.push(Act::MoveTab(pid, i, i + 1));
                    }
                }
            }
        }
        resp.context_menu(|ui| {
            if menu_item(ui, "탭 복제", "") {
                acts.push(Act::DupTab(pid, i));
            }
            if menu_item(ui, "탭 닫기", "") {
                acts.push(Act::CloseTab(pid, i));
            }
            if menu_item(ui, "다른 탭 모두 닫기", "") {
                acts.push(Act::CloseOthers(pid, i));
            }
            if menu_item(ui, "닫은 탭 다시 열기", "") {
                acts.push(Act::Activate(pid));
                acts.push(Act::ReopenTab(pid));
            }
        });
    }
    let plus = Rect::from_min_size(Pos2::new(tabs.max.x - 20.0, tabs.min.y + 3.0), vec2(17.0, 16.0));
    let presp = ui
        .interact(plus, ui.scope_id().with((pid, "plus")), Sense::click())
        .on_hover_text("새 탭 (Ctrl+T)");
    if presp.hovered() {
        p.rect_filled(plus, 3.0, Color32::from_rgba_unmultiplied(0, 0, 0, 28));
    }
    crisp_plus(&p, plus.center(), 4.0, Color32::from_rgb(95, 104, 114));
    if presp.clicked() {
        acts.push(Act::NewTab(pid));
    }

    // 3) 못 연 경로 안내: 원래 위치는 그대로 두고 알림
    if let Some((bad, why)) = pane.err.clone() {
        let er = row(44.0);
        p.rect_filled(er, 0.0, Color32::from_rgb(255, 236, 200));
        let msg = format!("열지 못했습니다: {}  ({why})", bad.display());
        let mut m = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_size(er.min + vec2(6.0, 1.0), vec2(er.width() - 12.0, 21.0)))
                .layout(Layout::left_to_right(Align::Center))
                .id_salt((pid, "errmsg")),
        );
        m.add(egui::Label::new(egui::RichText::new(&msg).color(Color32::from_rgb(150, 60, 0))).truncate())
            .on_hover_text(&msg);
        let mut e = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_size(er.min + vec2(6.0, 22.0), vec2(er.width() - 12.0, 21.0)))
                .layout(Layout::left_to_right(Align::Center))
                .id_salt((pid, "err")),
        );
        if e.small_button("다시 시도").clicked() {
            acts.push(Act::Nav(pid, bad.clone()));
        }
        if let Some(up) = bad.parent() {
            if e.small_button("상위 폴더 열기").clicked() {
                acts.push(Act::Nav(pid, up.to_path_buf()));
            }
        }
        if e.small_button("닫기").clicked() {
            acts.push(Act::ClearErr(pid));
        }
    }

    // 4) 목록 (맨 아래 상태줄 자리를 먼저 뺌)
    let foot = Rect::from_min_max(Pos2::new(inner.min.x, inner.max.y - 22.0), inner.max);
    let hdr = row(ROW_H + 2.0);
    // 창별 폴더 트리는 없앴다 (3.0.7): 폴더 트리는 전체용 하나만
    let tw: f32 = 0.0;
    pane.tree_rect = if tw > 0.0 {
        Some(Rect::from_min_max(
            Pos2::new(inner.min.x, hdr.min.y),
            Pos2::new(inner.min.x + tw, foot.min.y),
        ))
    } else {
        None
    };
    let (hdr, inner_l) = (
        Rect::from_min_max(Pos2::new(hdr.min.x + tw, hdr.min.y), hdr.max),
        inner.min.x + tw,
    );
    let list = Rect::from_min_max(Pos2::new(inner_l, y), Pos2::new(inner.max.x, foot.min.y));
    // 열: 이름 | 수정한 날짜 | 크기 | 유형. 창이 좁아도 열을 빼지 않는다: 이름 열은 namew 까지 줄고, 그래도 넘치면 좌우로 스크롤
    let wd = inner.width() - tw - 14.0;
    let mut cols: Vec<(u8, &str, f32)> = vec![
        (0, "이름", 0.0),
        (3, "수정한 날짜", pane.colw[0]),
        (1, "크기", pane.colw[2]),
        (2, "유형", pane.colw[1]),
    ];
    for (k, c) in [(0usize, 3u8), (1, 2), (2, 1)] {
        if !cols_on[k] {
            cols.retain(|x| x.0 != c);
        }
    }
    cols[0].2 = (wd - cols.iter().map(|c| c.2).sum::<f32>()).max(pane.namew);
    let total_w: f32 = cols.iter().map(|c| c.2).sum();
    // 큰 아이콘 보기는 좌우 스크롤이 없으므로, 머리줄(정렬 단추로 씀)이 다 보이게 너비를 줄여 맞춘다
    let squeezed = pane.view == 1 && total_w > wd + 0.5;
    if squeezed {
        cols.iter_mut().for_each(|c| c.2 *= wd / total_w);
    }
    let overflow = pane.view != 1 && total_w > wd + 0.5;
    // 다른 폴더로 옮긴 직후에는 앞 폴더의 스크롤 위치를 이어받지 않는다
    let to_top = std::mem::take(&mut pane.tab().to_top);
    if to_top {
        pane.tab().scroll_off = 0.0;
        pane.tab().scroll_x = 0.0;
    }
    let sx = if overflow { pane.tab().scroll_x } else { 0.0 };
    let sort = pane.tab().sort;
    p.rect_filled(hdr, 0.0, Color32::from_rgb(247, 247, 247));
    p.hline(
        hdr.x_range(),
        hdr.max.y - 0.5,
        Stroke::new(1.0, Color32::from_rgb(220, 220, 220)),
    );
    // 머리줄은 목록과 함께 좌우로 움직이고, 창 밖으로 나간 부분은 그리지도 눌리지도 않는다
    let mut hu = ui.new_child(UiBuilder::new().max_rect(hdr).id_salt((pid, "hdr")));
    hu.set_clip_rect(hdr.intersect(ui.clip_rect()));
    let hp = hu.painter().clone();
    let mut cx = hdr.min.x - sx;
    let mut edges: Vec<f32> = vec![];
    for (col, title, w) in &cols {
        let cr = Rect::from_min_size(Pos2::new(cx, hdr.min.y), vec2(*w, hdr.height()));
        cx += w;
        edges.push(cx);
        let resp = hu.interact(cr, ui.scope_id().with((pid, "col", *col)), Sense::click());
        if resp.hovered() {
            hp.rect_filled(cr, 0.0, Color32::from_rgb(232, 240, 248));
        }
        let mark = if sort.col == *col {
            match (sort.desc, sort.mix) {
                (true, false) => " ▼",
                (true, true) => " ▼≡",
                (false, true) => " ▲≡",
                (false, false) => " ▲",
            }
        } else {
            ""
        };
        text(
            &hu,
            cr,
            Pos2::new(cr.min.x + 5.0, cr.center().y),
            Align2::LEFT_CENTER,
            &format!("{title}{mark}"),
            Color32::from_rgb(60, 60, 60),
        );
        hp.vline(
            cr.max.x - 0.5,
            cr.y_range(),
            Stroke::new(1.0, Color32::from_rgb(225, 225, 225)),
        );
        if resp.clicked() {
            acts.push(Act::SortBy(pid, *col));
        }
    }
    // 열 경계를 끌어 너비 조절 (창마다 따로 기억). 경계는 늘 마우스를 따라가고, 경계 왼쪽 열의 너비가 바뀐다.
    // 넘칠 때는 뒤의 열이 밀려나고, 다 들어갈 때는 바로 오른쪽 열이 그만큼 자리를 내준다 (전체 너비는 창에 맞춘 그대로)
    let slot = |c: u8| match c {
        3 => 0usize,
        2 => 1,
        _ => 2,
    };
    for (i, x) in edges.iter().enumerate() {
        if squeezed {
            break;
        }
        // 다 들어갈 때 맨 끝 경계는 창 끝에 붙어 있어 끌 수 없고, 더블클릭으로 기본 너비만 되돌린다
        let fixed = i + 1 == cols.len() && !overflow;
        let gr = Rect::from_min_max(Pos2::new(x - 3.0, hdr.min.y), Pos2::new(x + 3.0, hdr.max.y));
        let sense = if fixed { Sense::click() } else { Sense::click_and_drag() };
        let g = hu.interact(gr, ui.scope_id().with((pid, "colw", i)), sense);
        if !fixed && (g.hovered() || g.dragged()) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        let d = g.drag_delta().x;
        if !fixed && g.dragged() && d != 0.0 {
            if overflow && i == 0 {
                pane.namew = (pane.namew + d).clamp(60.0, 1000.0);
            } else if overflow {
                let k = slot(cols[i].0);
                pane.colw[k] = (pane.colw[k] + d).clamp(46.0, 600.0);
            } else {
                let r = slot(cols[i + 1].0);
                let (lo, w) = if i == 0 { (60.0, cols[0].2) } else { (46.0, cols[i].2) };
                // 두 열이 모두 최소·최대 너비 안에 있는 만큼만 옮긴다
                let mut d = d.max(lo - w).max(pane.colw[r] - 600.0).min(pane.colw[r] - 46.0);
                if i > 0 {
                    d = d.min(600.0 - w);
                    pane.colw[slot(cols[i].0)] += d;
                } else {
                    // 이름 열을 줄이면 최소 너비도 따라 줄고, 다시 넓히면 기본값까지 함께 회복한다
                    pane.namew = if d < 0.0 {
                        pane.namew.min(w + d)
                    } else {
                        pane.namew.max((w + d).min(NAMEW))
                    };
                }
                pane.colw[r] -= d;
            }
        }
        if g.double_clicked() {
            if i == 0 {
                pane.namew = NAMEW;
            } else {
                let k = slot(cols[i].0);
                pane.colw[k] = COLW[k];
            }
        }
    }
    let mut lu = ui.new_child(UiBuilder::new().max_rect(list).id_salt((pid, "list")));
    lu.spacing_mut().item_spacing = vec2(0.0, 0.0);
    lu.set_clip_rect(list);
    let tab_id = pane.tab().id;
    let n = pane.tab().shown.len();
    let mods = ui.input(|i| i.modifiers);
    if path != Path::new(fsx::PC) {
        zones.push((list, path.clone()));
    }
    if ui.rect_contains_pointer(list) && path != Path::new(fsx::PC) {
        *drop = Some(path.clone());
    }
    if dragging.is_some() && ui.rect_contains_pointer(list) && path != Path::new(fsx::PC) {
        *drop = Some(path.clone());
        ui.painter()
            .rect_stroke(list, 0.0, Stroke::new(2.0, GREEN), StrokeKind::Inside);
    }
    if overflow {
        // 좌우 스크롤 막대가 목록 아래에 늘 보이고, 마지막 줄을 가리지 않게 자리를 따로 잡는다
        lu.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        lu.visuals_mut().widgets.inactive.bg_fill = Color32::from_rgb(176, 184, 192);
    }
    let hbar = if overflow {
        lu.spacing().scroll.allocated_width()
    } else {
        0.0
    };
    let mut sa = egui::ScrollArea::new([overflow, true])
        .id_salt((pid, tab_id))
        .auto_shrink([false, false]);
    // 이름 바꾸기를 시작할 때는 입력 칸이 보이게 그 줄까지 위아래로 옮기고 맨 왼쪽으로 돌아간다
    let start = rename.as_ref().filter(|r| active && r.focus).and_then(|r| {
        let t = pane.tab();
        t.shown.iter().position(|&i| t.entries[i].path == r.path)
    });
    if start.is_some() {
        pane.tab().want = start;
    }
    if to_top {
        sa = sa.vertical_scroll_offset(0.0);
    }
    if !overflow || to_top || start.is_some() {
        sa = sa.horizontal_scroll_offset(0.0);
    }
    // 보기 방식: 자세히(한 줄에 하나) 또는 큰 아이콘(한 줄에 여러 칸)
    let tile = pane.view == 1;
    let native_menu = cfg!(windows) && pane.tab().real;
    let (tw, th) = if tile { (96.0f32, 84.0f32) } else { (0.0, ROW_H) };
    let per_row = if tile {
        ((list.width() - 14.0) / tw).floor().max(1.0) as usize
    } else {
        1
    };
    let nrows = n.div_ceil(per_row);
    {
        let t = pane.tab();
        if let Some(w) = t.want.take() {
            let y = (w / per_row) as f32 * th;
            if y < t.scroll_off {
                sa = sa.vertical_scroll_offset(y);
            } else if y + th > t.scroll_off + t.view_h {
                sa = sa.vertical_scroll_offset(y + th - t.view_h);
            }
        }
    }
    // 끌어서 상자로 선택하는 중인가: (시작점 x, y — 목록 내용 기준(스크롤과 무관), 시작할 때의 선택(Ctrl 로 더하는 경우))
    let mq_id = egui::Id::new(("marquee", pid, tab_id));
    type Marquee = (f32, f32, Arc<BTreeSet<PathBuf>>);
    let mut marquee: Option<Marquee> = ui.data(|d| d.get_temp(mq_id));
    if marquee.is_some() && !ui.input(|i| i.pointer.primary_down()) {
        marquee = None;
        ui.data_mut(|d| d.remove::<Marquee>(mq_id));
    }
    let name_w = cols[0].2;
    // 파일을 끄는 중이거나 선택 상자를 끄는 중에 목록의 위·아래 가장자리에 마우스를 대면 그쪽으로 저절로 스크롤 (가장자리에 가까울수록 빠르게)
    if dragging.is_some() || marquee.is_some() {
        ui.ctx().request_repaint();
        if let Some(q) = ui.input(|i| i.pointer.latest_pos()) {
            const EDGE: f32 = 30.0;
            let dt = ui.input(|i| i.stable_dt).min(0.05);
            let off = pane.tab().scroll_off;
            let speed = |d: f32| 120.0 + 780.0 * (1.0 - (d / EDGE).clamp(0.0, 1.0)); // 화소/초
            if q.x >= list.min.x && q.x <= list.max.x {
                if q.y < list.min.y + EDGE && q.y > list.min.y - 40.0 && off > 0.0 {
                    sa = sa.vertical_scroll_offset((off - speed(q.y - list.min.y) * dt).max(0.0));
                } else if q.y > list.max.y - EDGE && q.y < list.max.y + 40.0 {
                    let max = (nrows as f32 * th - (list.height() - hbar)).max(0.0);
                    if off < max {
                        sa = sa.vertical_scroll_offset((off + speed(list.max.y - q.y) * dt).min(max));
                    }
                }
            }
        }
    }
    let out = sa.show_rows(&mut lu, th, nrows, |ui, range| {
        let t = pane.tab();
        // 목록 내용의 왼쪽 위 (화면 좌표). 스크롤하면 위로 올라간다
        let (x0, y0, roww) = (
            ui.cursor().min.x,
            ui.cursor().min.y - range.start as f32 * th,
            if overflow {
                total_w.max(list.width() - hbar)
            } else {
                ui.available_width()
            },
        );
        let mut start_marquee = false;
        for row in range {
            let (rr, _) = ui.allocate_exact_size(vec2(roww, th), Sense::hover());
            for k in 0..per_row {
                let vi = row * per_row + k;
                if vi >= n {
                    break;
                }
                let e = t.entries[t.shown[vi]].clone();
                let r = if tile {
                    Rect::from_min_size(Pos2::new(rr.min.x + k as f32 * tw, rr.min.y), vec2(tw, th)).shrink(2.0)
                } else {
                    rr
                };
                // 폴더 줄: 밖에서 끌어다 이 줄 위에 놓으면 그 폴더 안으로 (목록 자리보다 나중에 넣어, 찾을 때 먼저 걸리게)
                if e.dir {
                    zones.push((r.intersect(list), e.path.clone()));
                }
                let resp = ui.interact(r, ui.scope_id().with((pid, tab_id, "it", vi)), Sense::click_and_drag());
                // 이름 위에 마우스를 멈추면 전체 이름을 보인다 (자세히 보기: 이름 열에서만). 끌거나 이름을 바꾸는 중에는 가리지 않게 뺀다
                let on_name = tile || ui.input(|i| i.pointer.hover_pos()).is_some_and(|q| q.x < r.min.x + name_w - 4.0);
                let still = dragging.is_none() && marquee.is_none() && rename.is_none();
                let resp = if on_name && still && resp.hovered() {
                    resp.on_hover_text_at_pointer(&e.name)
                } else {
                    resp
                };
                let selected = t.sel.contains(&e.path);
                if resp.drag_started() && rename.is_none() {
                    // 탐색기처럼: 이름 글자·아이콘 위에서 끌면 파일을 끌고, 그 바깥(자세히 보기: 이름 오른쪽·날짜·크기·유형 칸,
                    // 큰 아이콘 보기: 아이콘과 이름 글자 바깥의 여백)에서 끌면 선택 상자. Alt 를 누른 채 끌면 어디서든 선택 상자
                    let name_px = ui
                        .painter()
                        .layout_no_wrap(e.name.clone(), FontId::proportional(FONT), Color32::BLACK)
                        .size()
                        .x;
                    let blank = mods.alt
                        || ui.input(|i| i.pointer.press_origin()).is_some_and(|q| {
                            if tile {
                                let pic = Rect::from_min_max(r.min + vec2(4.0, 3.0), Pos2::new(r.max.x - 4.0, r.max.y - 20.0));
                                let on_icon = Rect::from_center_size(pic.center(), vec2(52.0, 52.0)).contains(q);
                                let on_name = q.y >= r.max.y - 20.0 && (q.x - r.center().x).abs() <= name_px.min(tw) / 2.0 + 4.0;
                                !(on_icon || on_name)
                            } else {
                                q.x > rr.min.x + (23.0 + name_px + 6.0).min(name_w - 4.0)
                            }
                        });
                    if blank {
                        start_marquee = true;
                    } else {
                        acts.push(Act::DragFiles(pid, e.path.clone()));
                    }
                }
                if let Some(d) = dragging {
                    if e.dir && !d.contains(&e.path) && ui.rect_contains_pointer(r) {
                        *drop = Some(e.path.clone());
                        ui.painter().rect_filled(r, 0.0, GREEN.gamma_multiply(0.3));
                    }
                }
                if selected {
                    ui.painter().rect_filled(r, 0.0, SEL);
                }
                if active && t.cursor == Some(vi) {
                    ui.painter()
                        .rect_stroke(r, 0.0, Stroke::new(1.0, Color32::from_rgb(120, 170, 220)), StrokeKind::Inside);
                }
                if selected {
                } else if resp.hovered() {
                    ui.painter().rect_filled(r, 0.0, Color32::from_rgb(240, 247, 255));
                }
                if tile {
                    let ink = if cut.contains(&e.path) {
                        Color32::from_rgb(160, 160, 160)
                    } else {
                        colors.get(&e.ext).copied().unwrap_or(Color32::from_rgb(20, 20, 20))
                    };
                    let pic = Rect::from_min_max(r.min + vec2(4.0, 3.0), Pos2::new(r.max.x - 4.0, r.max.y - 20.0));
                    match icons.tile(ui.ctx(), &e) {
                        Some(id) => {
                            let sz = ui
                                .ctx()
                                .tex_manager()
                                .read()
                                .meta(id)
                                .map(|m| vec2(m.resolution[0] as f32, m.resolution[1] as f32))
                                .unwrap_or(vec2(32.0, 32.0));
                            let kk =
                                (pic.width() / sz.x)
                                    .min(pic.height() / sz.y)
                                    .min(if sz.x <= 64.0 { 48.0 / sz.x } else { 1.0 });
                            ui.painter().image(
                                id,
                                Rect::from_center_size(pic.center(), sz * kk),
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }
                        None => {
                            let b = Rect::from_center_size(pic.center(), vec2(34.0, 28.0));
                            if e.dir {
                                ui.painter().rect_filled(b, 3.0, Color32::from_rgb(245, 196, 81));
                            } else {
                                ui.painter().rect_stroke(
                                    b.shrink2(vec2(4.0, 0.0)),
                                    2.0,
                                    Stroke::new(1.2, Color32::from_rgb(120, 140, 160)),
                                    StrokeKind::Inside,
                                );
                            }
                        }
                    }
                    let nr = Rect::from_min_max(
                        Pos2::new(r.min.x + 2.0, r.max.y - 19.0),
                        Pos2::new(r.max.x - 2.0, r.max.y - 1.0),
                    );
                    if active && rename.as_ref().map_or(false, |x| x.path == e.path) {
                        let rn = rename.as_mut().unwrap();
                        let resp = ui.put(
                            nr,
                            egui::TextEdit::singleline(&mut rn.text)
                                .id(rename_id())
                                .font(FontId::proportional(FONT))
                                .margin(vec2(2.0, 1.0)),
                        );
                        if rn.focus || resp.gained_focus() {
                            select_name(ui.ctx(), resp.id, &rn.text, e.dir);
                        }
                        if rn.focus {
                            // 이미 초점이 있으면 다시 주지 않는다: 다시 주면 입력 칸의 방향키 잠금이 풀려 초점을 잃는다
                            if !resp.has_focus() {
                                resp.request_focus();
                            }
                            rn.focus = false;
                        } else if resp.lost_focus() {
                            if ui.input(|i| i.key_pressed(Key::Escape)) {
                                *rename = None;
                            } else {
                                acts.push(Act::CommitRename(e.path.clone(), rn.text.clone()));
                            }
                        }
                    } else {
                        let g = egui::WidgetText::from(e.name.as_str()).into_galley(
                            ui,
                            Some(egui::TextWrapMode::Truncate),
                            nr.width(),
                            FontId::proportional(FONT),
                        );
                        ui.painter().with_clip_rect(nr).galley(
                            Pos2::new(nr.center().x - g.size().x / 2.0, nr.min.y + 1.0),
                            g,
                            ink,
                        );
                    }
                }
                let mut cx = r.min.x;
                let editing = active && rename.as_ref().is_some_and(|x| x.path == e.path);
                // 이름 열이 좁아도 입력 칸은 읽을 수 있는 너비로 넓히고, 그 아래 깔리는 칸은 그리지 않는다
                let edit_to = r.min.x + (cols[0].2 - 4.0).max(220.0).min(list.width() - 14.0);
                for (col, _, w) in cols.iter().filter(|_| !tile) {
                    let cr = Rect::from_min_size(Pos2::new(cx, r.min.y), vec2(*w - 4.0, ROW_H));
                    cx += w;
                    if editing && *col != 0 && cr.min.x < edit_to {
                        continue;
                    }
                    match col {
                        0 => {
                            let ic = Rect::from_min_size(Pos2::new(cr.min.x + 4.0, cr.min.y + 4.0), vec2(14.0, 12.0));
                            if let Some(id) = icons.get(ui.ctx(), &e) {
                                ui.painter().image(
                                    id,
                                    Rect::from_min_size(Pos2::new(cr.min.x + 3.0, cr.center().y - 8.0), vec2(16.0, 16.0)),
                                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                    Color32::WHITE,
                                );
                            } else if e.dir {
                                ui.painter().rect_filled(ic, 2.0, Color32::from_rgb(245, 196, 81));
                            } else {
                                ui.painter().rect_stroke(
                                    ic.shrink2(vec2(2.0, 0.0)),
                                    1.0,
                                    Stroke::new(1.0, Color32::from_rgb(120, 140, 160)),
                                    StrokeKind::Inside,
                                );
                            }
                            if editing {
                                let rn = rename.as_mut().unwrap();
                                let er = Rect::from_min_max(Pos2::new(cr.min.x + 20.0, cr.min.y), Pos2::new(edit_to, cr.max.y));
                                let resp = ui.put(
                                    er,
                                    egui::TextEdit::singleline(&mut rn.text)
                                        .id(rename_id())
                                        .font(FontId::proportional(FONT))
                                        .margin(vec2(3.0, 1.0)),
                                );
                                if rn.focus || resp.gained_focus() {
                                    select_name(ui.ctx(), resp.id, &rn.text, e.dir);
                                }
                                if rn.focus {
                                    // 이미 초점이 있으면 다시 주지 않는다: 다시 주면 입력 칸의 방향키 잠금이 풀려 초점을 잃는다
                                    if !resp.has_focus() {
                                        resp.request_focus();
                                    }
                                    rn.focus = false;
                                } else if resp.lost_focus() {
                                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                                        *rename = None;
                                    } else {
                                        acts.push(Act::CommitRename(e.path.clone(), rn.text.clone()));
                                    }
                                }
                            } else {
                                text(
                                    ui,
                                    cr,
                                    Pos2::new(cr.min.x + 23.0, cr.center().y),
                                    Align2::LEFT_CENTER,
                                    &e.name,
                                    if cut.contains(&e.path) {
                                        Color32::from_rgb(160, 160, 160)
                                    } else {
                                        colors.get(&e.ext).copied().unwrap_or(Color32::from_rgb(20, 20, 20))
                                    },
                                );
                            }
                        }
                        3 => {
                            let s = e
                                .mtime
                                .map(|m| {
                                    chrono::DateTime::<chrono::Local>::from(m)
                                        .format("%Y-%m-%d %H:%M")
                                        .to_string()
                                })
                                .unwrap_or_default();
                            text(
                                ui,
                                cr,
                                Pos2::new(cr.min.x + 5.0, cr.center().y),
                                Align2::LEFT_CENTER,
                                &s,
                                Color32::from_rgb(70, 70, 70),
                            );
                        }
                        2 => {
                            let s = fsx::kind_name(e.dir, &e.ext);
                            text(
                                ui,
                                cr,
                                Pos2::new(cr.min.x + 5.0, cr.center().y),
                                Align2::LEFT_CENTER,
                                &s,
                                Color32::from_rgb(70, 70, 70),
                            );
                        }
                        _ => {
                            if !e.dir || t.dsized.contains(&e.path) {
                                text(
                                    ui,
                                    cr,
                                    Pos2::new(cr.max.x - 2.0, cr.center().y),
                                    Align2::RIGHT_CENTER,
                                    &fsx::human(e.size),
                                    Color32::from_rgb(70, 70, 70),
                                );
                            }
                        }
                    }
                }
                if resp.clicked() {
                    t.cursor = Some(vi);
                    acts.push(Act::Activate(pid));
                    if mods.shift && t.anchor.is_some() {
                        let a = t.anchor.unwrap().min(n - 1);
                        let (lo, hi) = (a.min(vi), a.max(vi));
                        if !mods.command {
                            t.sel.clear();
                        }
                        for k in lo..=hi {
                            t.sel.insert(t.entries[t.shown[k]].path.clone());
                        }
                    } else if mods.command {
                        if !t.sel.remove(&e.path) {
                            t.sel.insert(e.path.clone());
                        }
                        t.anchor = Some(vi);
                    } else {
                        t.sel.clear();
                        t.sel.insert(e.path.clone());
                        t.anchor = Some(vi);
                    }
                }
                if resp.double_clicked() {
                    if e.dir {
                        acts.push(Act::Nav(pid, e.path.clone()));
                    } else {
                        acts.push(Act::Open(e.path.clone()));
                    }
                }
                if resp.secondary_clicked() {
                    acts.push(Act::SelectOnly(pid, e.path.clone()));
                    // Windows: 실제 폴더 안의 항목이면 Windows 기본 메뉴를 바로 띄움 (ZIP 안·내 PC 에서는 아래 N-dir 메뉴)
                    if native_menu {
                        acts.push(Act::Activate(pid));
                        acts.push(Act::ShellMenu(true));
                    }
                }
                if !native_menu {
                    resp.context_menu(|ui| {
                        let mut it = |ui: &mut egui::Ui, label: &str, key: &str, a: Act| {
                            if menu_item(ui, label, key) {
                                acts.push(Act::Activate(pid));
                                acts.push(a);
                            }
                        };
                        it(ui, "열기", "Enter", Act::OpenSel);
                        if e.dir {
                            it(ui, "새 탭에서 열기", "Shift+Enter", Act::NewTabAt);
                            it(ui, "오른쪽 새 창에서 열기", "", Act::OpenIn(true));
                            it(ui, "아래 새 창에서 열기", "", Act::OpenIn(false));
                            it(ui, "즐겨찾기에 추가", "", Act::FavPath(e.path.clone()));
                        }
                        ui.separator();
                        it(ui, "잘라내기", "Ctrl+X", Act::Copy(true));
                        it(ui, "복사", "Ctrl+C", Act::Copy(false));
                        it(ui, "붙여넣기", "Ctrl+V", Act::Paste);
                        it(ui, "경로 복사", "Ctrl+Shift+C", Act::CopyPath);
                        ui.separator();
                        it(ui, "이름 바꾸기", "F2", Act::StartRename);
                        it(ui, "삭제 (휴지통)", "Del", Act::Delete);
                        submenu(ui, "새로 만들기", |ui| {
                            if menu_item(ui, "폴더", "Ctrl+Shift+N") {
                                acts.push(Act::Activate(pid));
                                acts.push(Act::NewFolder);
                            }
                            if menu_item(ui, "텍스트 문서", "") {
                                acts.push(Act::Activate(pid));
                                acts.push(Act::NewText);
                            }
                        });
                        let mut it = |ui: &mut egui::Ui, label: &str, key: &str, a: Act| {
                            if menu_item(ui, label, key) {
                                acts.push(Act::Activate(pid));
                                acts.push(a);
                            }
                        };
                        it(ui, "폴더 크기 계산", "Ctrl+F9", Act::FolderSizes);
                        it(ui, "터미널에서 열기", "", Act::Run(1));
                        it(ui, "새로 고침", "F5", Act::Reload(pid));
                        ui.separator();
                        if e.ext == "zip" {
                            it(ui, "ZIP 풀기 (새 폴더에)", "", Act::Unzip);
                        } else {
                            it(ui, "ZIP 으로 묶기", "", Act::Zip);
                        }
                        it(ui, "이름 일괄 바꾸기…", "", Act::BatchOpen);
                        it(ui, "폴더로 복사…", "Alt+K", Act::SendTo(false));
                        it(ui, "폴더로 이동…", "Alt+M", Act::SendTo(true));
                        ui.separator();
                        it(
                            ui,
                            if cfg!(target_os = "macos") {
                                "Finder 창으로 열기"
                            } else {
                                "윈도우 탐색기 창으로 열기"
                            },
                            "Ctrl+Enter",
                            Act::OpenOutside,
                        );
                        it(
                            ui,
                            if cfg!(target_os = "macos") {
                                "Finder 에서 위치 보기"
                            } else {
                                "윈도우 탐색기에서 위치 보기"
                            },
                            "",
                            Act::Run(8),
                        );
                        it(ui, "속성", "Alt+Enter", Act::Props);
                        if cfg!(windows) {
                            ui.separator();
                            it(ui, "Windows 메뉴 더 보기…", "", Act::ShellMenu(true));
                        }
                    });
                }
            }
        }
        // 목록 아래의 빈 곳 (누르기·끌어서 상자 선택·오른쪽 단추 메뉴).
        // 목록 화면의 맨 아래까지 잡는다: 스크롤 영역 안의 남은 높이는 줄 수만큼이라 거의 0 이어서, 마지막 줄 바로 아래 한 줄 높이만 먹던 문제
        let rest = ui.allocate_response(
            vec2(roww, (list.max.y - hbar - ui.cursor().min.y).max(24.0)),
            Sense::click_and_drag(),
        );
        if rest.clicked() || rest.secondary_clicked() {
            acts.push(Act::Activate(pid));
            t.sel.clear();
        }
        // 끌어서 상자로 선택: 빈 곳(또는 줄의 빈 부분)에서 끌기 시작하면 상자가 생기고, 상자에 걸친 항목이 선택된다. Ctrl 을 누른 채면 기존 선택에 더함
        if (rest.drag_started() || start_marquee) && rename.is_none() {
            if let Some(o) = ui.input(|i| i.pointer.press_origin()) {
                let base = if mods.command { t.sel.clone() } else { BTreeSet::new() };
                let m: Marquee = (o.x - x0, o.y - y0, Arc::new(base));
                ui.data_mut(|d| d.insert_temp(mq_id, m.clone()));
                marquee = Some(m);
                acts.push(Act::Activate(pid));
            }
        }
        if let (Some((sx, sy, base)), Some(q)) = (&marquee, ui.input(|i| i.pointer.latest_pos())) {
            // 상자 (목록 내용 기준 좌표)
            let sx = sx + x0;
            let (bx0, bx1) = (sx.min(q.x), sx.max(q.x));
            let (by0, by1) = (sy.min(q.y - y0), sy.max(q.y - y0));
            let mut sel: BTreeSet<PathBuf> = (**base).clone();
            if n > 0 && by1 >= 0.0 {
                let rows_all = n.div_ceil(per_row);
                let (r0, r1) = (
                    (by0.max(0.0) / th).floor() as usize,
                    ((by1 / th).floor() as usize).min(rows_all.saturating_sub(1)),
                );
                for row in r0..=r1.max(r0).min(rows_all.saturating_sub(1)) {
                    if row as f32 * th > by1 {
                        break;
                    }
                    for k in 0..per_row {
                        let vi = row * per_row + k;
                        if vi >= n {
                            break;
                        }
                        // 자세히 보기는 줄 전체가 한 항목, 큰 아이콘 보기는 칸 하나가 한 항목
                        let (ix0, ix1) = if tile {
                            (x0 + k as f32 * tw, x0 + (k + 1) as f32 * tw)
                        } else {
                            (x0, x0 + roww)
                        };
                        if ix1 >= bx0 && ix0 <= bx1 {
                            sel.insert(t.entries[t.shown[vi]].path.clone());
                        }
                    }
                }
            }
            t.sel = sel;
            let boxr = Rect::from_min_max(Pos2::new(bx0, by0 + y0), Pos2::new(bx1, by1 + y0)).intersect(list);
            let lp = ui.painter().with_clip_rect(list);
            lp.rect_filled(boxr, 0.0, Color32::from_rgba_unmultiplied(0, 120, 215, 36));
            lp.rect_stroke(
                boxr,
                0.0,
                Stroke::new(1.0, Color32::from_rgb(0, 120, 215)),
                StrokeKind::Inside,
            );
        }
        rest.context_menu(|ui| {
            let mut it = |ui: &mut egui::Ui, label: &str, key: &str, a: Act| {
                if menu_item(ui, label, key) {
                    acts.push(Act::Activate(pid));
                    acts.push(a);
                }
            };
            it(ui, "붙여넣기", "Ctrl+V", Act::Paste);
            it(ui, "새 폴더", "Ctrl+Shift+N", Act::NewFolder);
            it(ui, "새 텍스트 문서", "", Act::NewText);
            it(
                ui,
                if pane.view == 1 {
                    "보기 방식: 자세히로 바꾸기"
                } else {
                    "보기 방식: 큰 아이콘으로 바꾸기"
                },
                "",
                Act::ViewMode(pid, 1 - pane.view.min(1)),
            );
            it(ui, "새로 고침", "F5", Act::Reload(pid));
            if cfg!(windows) {
                ui.separator();
                it(
                    ui,
                    if !colors.is_empty() {
                        "확장자별 글자색 끄기"
                    } else {
                        "확장자별 글자색 켜기"
                    },
                    "",
                    Act::ToggleColors,
                );
                it(ui, "확장자별 글자색 고르기…", "", Act::ColorsOpen);
                it(ui, "Windows 메뉴 더 보기… (이 폴더)", "", Act::ShellMenu(false));
            }
            it(ui, "폴더 크기 계산", "Ctrl+F9", Act::FolderSizes);
            ui.separator();
            it(ui, "이 폴더를 즐겨찾기에 추가", "Ctrl+D", Act::FavAdd);
            it(ui, "이 폴더의 속성", "", Act::Props);
        });
    });
    {
        let t = pane.tab();
        t.scroll_off = out.state.clamped_offset().y;
        let x = out.state.clamped_offset().x;
        if (x - t.scroll_x).abs() > 0.1 {
            t.scroll_x = x;
            ui.ctx().request_repaint(); // 머리줄을 새 위치에 맞춰 다시 그린다
        }
        t.view_h = out.inner_rect.height();
    }

    // 5) 상태줄: 항목 수·선택 + 필터
    p.rect_filled(foot, 0.0, if active { PALE } else { Color32::from_rgb(227, 231, 236) });
    p.hline(foot.x_range(), foot.min.y, Stroke::new(1.0, LINE));
    let (total, nsel, size) = {
        let t = pane.tab();
        (
            t.shown.len(),
            t.sel.len(),
            t.entries
                .iter()
                .filter(|e| t.sel.contains(&e.path))
                .map(|e| e.size)
                .sum::<u64>(),
        )
    };
    let mut f = ui.new_child(
        UiBuilder::new()
            .max_rect(foot.shrink2(vec2(4.0, 1.0)))
            .layout(Layout::right_to_left(Align::Center))
            .id_salt((pid, "foot")),
    );
    f.spacing_mut().item_spacing.x = 1.0;
    // 2.5 와 같은 구성: 상태 · 필터 · 새 폴더 · 이름 바꾸기 · 잘라내기 · 복사 · 붙여넣기 · 삭제. 필터 칸은 늘 보이고, 좁아지면 필터 칸이 먼저 줄어든 뒤
    // 이름 바꾸기 → 새 폴더 → 잘라내기 → 복사 → 붙여넣기 → 삭제 순으로 숨김 (모두 단축키와 메뉴로도 쓸 수 있음)
    let fw = foot.width();
    let btns = [
        (Ic::Delete, "삭제 — 휴지통으로 (Del)", Act::Delete, 0.0f32),
        (Ic::Paste, "붙여넣기 (Ctrl+V)", Act::Paste, 21.0),
        (Ic::Copy, "복사 (Ctrl+C)", Act::Copy(false), 42.0),
        (Ic::Cut, "잘라내기 (Ctrl+X)", Act::Copy(true), 63.0),
        (Ic::Rename, "이름 바꾸기 (F2)", Act::StartRename, 105.0),
        (
            Ic::NewFolder,
            "새 폴더 만들기 — 이 창에 보이는 폴더 안에 (Ctrl+Shift+N)",
            Act::NewFolder,
            84.0,
        ),
    ];
    let mut shown = 0.0;
    let mut vis = [false; 6];
    for (i, b) in btns.iter().enumerate() {
        if fw >= b.3 + 21.0 + 122.0 {
            vis[i] = true;
            shown += 21.0;
        }
    }
    for i in [0usize, 1, 2, 3, 4, 5] {
        if vis[i] {
            let b = &btns[i];
            if icon(&mut f, b.0, b.1, Sense::click()).clicked() {
                acts.push(Act::Activate(pid));
                acts.push(match b.0 {
                    Ic::Delete => Act::Delete,
                    Ic::Paste => Act::Paste,
                    Ic::Copy => Act::Copy(false),
                    Ic::Cut => Act::Copy(true),
                    Ic::Rename => Act::StartRename,
                    _ => Act::NewFolder,
                });
            }
        }
    }
    {
        let fr = f
            .add(
                egui::TextEdit::singleline(&mut pane.filter)
                    .hint_text("필터")
                    .desired_width((fw - shown - 126.0).clamp(46.0, 104.0))
                    .font(FontId::proportional(FONT)),
            )
            .on_hover_text("이름에 들어간 글자로 걸러 보기 (*.xlsx 처럼 써도 됨, Ctrl+F)");
        if *focus == Some((pid, 2)) {
            fr.request_focus();
            *focus = None;
        }
        if fr.changed() {
            acts.push(Act::Refilter(pid));
        }
    }
    let unread = pane.tab().unread;
    let forms = if busy {
        vec!["읽는 중…".to_string()]
    } else {
        status_forms(total, nsel, size, unread)
    };
    f.with_layout(Layout::left_to_right(Align::Center), |f| {
        // 자리에 들어가는 것 중 가장 자세한 문구. 줄여 쓴 때는 마우스를 올리면 전체가 보인다
        let room = f.available_width();
        let painter = f.painter().clone();
        let fits = |s: &String| {
            let g = painter.layout_no_wrap(s.clone(), FontId::proportional(11.5), Color32::BLACK);
            g.size().x <= room
        };
        let k = forms.iter().position(fits).unwrap_or(forms.len() - 1);
        let ink = if unread > 0 && !busy {
            Color32::from_rgb(170, 60, 20)
        } else {
            Color32::from_rgb(50, 50, 50)
        };
        let r = f.add(
            egui::Label::new(egui::RichText::new(&forms[k]).size(11.5).color(ink))
                .truncate()
                .show_tooltip_when_elided(false),
        );
        if k > 0 || !fits(&forms[k]) {
            r.on_hover_text(&forms[0]);
        }
    });

    p.rect_stroke(
        rect,
        0.0,
        Stroke::new(if active { 2.0 } else { 1.0 }, if active { GREEN } else { LINE }),
        StrokeKind::Inside,
    );
}

/// 이름 입력 칸의 이름표. 줄이 바뀌거나 목록이 다시 정렬돼도 입력이 끊기지 않게 늘 같은 것을 쓴다
pub(crate) fn rename_id() -> egui::Id {
    egui::Id::unique("ndir-rename")
}
/// 이름 바꾸기를 시작할 때 이름을 선택해 둠: 바로 치면 새 이름으로 바뀌도록. 탐색기처럼 파일은 확장자 앞까지, 폴더는 전체
fn select_name(ctx: &egui::Context, id: egui::Id, text: &str, dir: bool) {
    let all = text.chars().count();
    let end = if dir {
        all
    } else {
        text.rfind('.').filter(|&i| i > 0).map_or(all, |i| text[..i].chars().count())
    };
    // 앞 파일의 되돌리기 기록이 남지 않게 새로 시작한다
    let mut st = egui::text_edit::TextEditState::default();
    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(
        egui::text::CCursor::new(0),
        egui::text::CCursor::new(end),
    )));
    st.store(ctx, id);
}

/// 파일창 아래 상태 문구: 자세한 것부터 짧은 것 순서. 못 읽은 항목이 있으면 가장 짧은 문구까지 그 안내를 남긴다
fn status_forms(total: usize, nsel: usize, size: u64, unread: usize) -> Vec<String> {
    let mut v = vec![if nsel > 0 {
        format!("{total}개 항목 · {nsel}개 선택 ({})", fsx::human(size))
    } else {
        format!("{total}개 항목")
    }];
    if unread > 0 {
        v[0] += &format!(" · {unread}개는 읽지 못함");
        let n = if nsel > 0 {
            format!("{nsel}/{total}개")
        } else {
            format!("{total}개")
        };
        v.push(format!("{n} · {unread}개 읽기 실패"));
        v.push(format!("{unread}개 읽기 실패"));
        v.push(format!("실패 {unread}개"));
    } else if nsel > 0 {
        v.push(format!("{nsel}/{total}개 · {}", fsx::human(size)));
        v.push(format!("{nsel}/{total}개"));
    } else {
        v.push(format!("{total}개"));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_keeps_unread() {
        assert_eq!(status_forms(32, 0, 0, 0), ["32개 항목", "32개"]);
        assert_eq!(status_forms(32, 3, 0, 0).last().unwrap(), "3/32개");
        for nsel in [0, 3] {
            // 어떤 길이로 줄여도 못 읽은 개수는 남는다
            assert!(status_forms(32, nsel, 0, 7).iter().all(|s| s.contains("7개")));
        }
    }
}
