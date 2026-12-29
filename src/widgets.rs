//! 작은 그리기 도구: 메뉴 한 줄, 아이콘, 배치 그림, 손 커서, 별도 창, 정렬·창 추가 메뉴
use super::*;

/// 메뉴 한 줄: 왼쪽에 이름, 오른쪽에 단축키(회색). 누르면 메뉴를 닫고 true
pub(crate) fn menu_item(ui: &mut egui::Ui, label: &str, key: &str) -> bool {
    let resp = menu_row(ui, label, key, false);
    if resp.clicked() {
        ui.close();
    }
    resp.clicked()
}
/// 하위 메뉴가 열리는 메뉴 한 줄. 일반 항목과 같은 자리·높이로 그리고 오른쪽에 화살표를 붙인다
pub(crate) fn submenu(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    let resp = menu_row(ui, label, "", true);
    egui::containers::menu::SubMenu::new().show(ui, &resp, add);
}
/// 고를 것이 없을 때 메뉴에 보이는 회색 안내 (글자 시작 위치는 메뉴 항목과 같다)
pub(crate) fn menu_note(ui: &mut egui::Ui, s: &str) {
    ui.add_enabled_ui(false, |ui| menu_row(ui, s, "", false));
}
fn menu_row(ui: &mut egui::Ui, label: &str, key: &str, sub: bool) -> egui::Response {
    let font = FontId::proportional(FONT + 0.5);
    let (on, off) = (label.starts_with("✔ "), label.starts_with("    "));
    let body = if on { &label["✔ ".len()..] } else { label.trim_start() };
    let (gl, gk) = (
        ui.painter()
            .layout_no_wrap(body.to_string(), font.clone(), Color32::from_rgb(25, 25, 25)),
        ui.painter()
            .layout_no_wrap(key.to_string(), font, Color32::from_rgb(120, 120, 120)),
    );
    // 메뉴마다 지난 화면에서 잰 (가장 넓은 항목 폭, 체크 항목이 있는지)를 기억해 모든 항목을 같은 폭·같은 들여쓰기로 그림
    // (한 메뉴 안에서 흐리게 묶인 항목도 같은 폭을 쓰도록, 묶음이 아니라 메뉴 자체를 기준으로 기억)
    let mid = if egui::containers::menu::is_in_menu(ui) {
        egui::containers::menu::find_menu_root(ui).unique_id
    } else {
        ui.scope_id()
    }
    .with("menu-metrics");
    let (pw, pchk): (f32, bool) = ui.data(|d| d.get_temp(mid)).unwrap_or((0.0, false));
    let ind = if pchk || on || off { 18.0 } else { 0.0 };
    let own = gl.size().x + ind + if sub {
        36.0
    } else if key.is_empty() {
        14.0
    } else {
        gk.size().x + 36.0
    };
    let w = own.max(pw).max(110.0);
    if own > pw + 0.5 || ((on || off) && !pchk) {
        ui.data_mut(|d| d.insert_temp(mid, (own.max(pw), pchk || on || off)));
        ui.ctx().request_repaint();
    }
    // 방향키·Enter 로 고르기는 egui 의 메뉴 기능(초점 이동)에 맡긴다: ↑↓ 로 항목 이동, → 로 하위 메뉴 열기, ← 로 돌아가기, Enter 로 실행.
    // (예전에는 여기서 따로 커서를 관리했는데, egui 의 초점 이동과 겹쳐 둘이 따로 움직였다)
    let (r, resp) = ui.allocate_exact_size(vec2(w, 21.0), Sense::click());
    // (resp.has_focus() 는 프로그램 창이 활성일 때만 참이라, 초점 자체만 본다)
    let open = sub && {
        use egui::containers::menu::{MenuState, SubMenu};
        MenuState::from_ui(ui, |st, _| st.open_item == Some(SubMenu::id_from_widget_id(resp.id)))
    };
    if open || resp.hovered() || ui.memory(|m| m.has_focus(resp.id)) {
        ui.painter().rect_filled(r, 3.0, Color32::from_rgb(225, 236, 247));
    }
    if on {
        let c = Pos2::new(r.min.x + 11.0, r.center().y);
        let st = Stroke::new(1.8, Color32::from_rgb(40, 40, 40));
        ui.painter().line_segment([c + vec2(-4.0, 0.0), c + vec2(-1.0, 3.5)], st);
        ui.painter().line_segment([c + vec2(-1.0, 3.5), c + vec2(4.5, -3.5)], st);
    }
    ui.painter().galley(
        Pos2::new(r.min.x + 6.0 + ind, r.center().y - gl.size().y / 2.0),
        gl,
        Color32::from_rgb(25, 25, 25),
    );
    ui.painter().galley(
        Pos2::new(r.max.x - 6.0 - gk.size().x, r.center().y - gk.size().y / 2.0),
        gk,
        Color32::from_rgb(120, 120, 120),
    );
    if sub {
        let c = Pos2::new(r.max.x - 10.0, r.center().y);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![c + vec2(-2.0, -4.0), c + vec2(2.5, 0.0), c + vec2(-2.0, 4.0)],
            Color32::from_rgb(70, 70, 70),
            Stroke::NONE,
        ));
    }
    resp
}
/// 손 모양 커서 (펼친 손 / 끄는 동안은 움켜쥔 손). Windows 기본 커서에 없는 모양이라 화살표를 숨기고
/// 도형(둥근 네모·굵은 선)으로 직접 그림 — 그림 파일이 아니라서 화면 배율이 달라도 깨지지 않음
pub(crate) fn hand_cursor(ctx: &egui::Context, closed: bool) {
    let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) else {
        return;
    };
    ctx.set_cursor_icon(egui::CursorIcon::None);
    let lp = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("panedrag")));
    let k = 24.0 / 32.0; // 32칸 도안을 24pt 로
    let o = pos - vec2(16.0 * k, 16.0 * k);
    let at = |x: f32, y: f32| o + vec2(x * k, y * k);
    // (왼쪽, 위, 오른쪽) 손가락 넷 — 아래는 손바닥 속으로 들어감. 움켜쥐면 짧아짐
    let fingers: [(f32, f32, f32); 4] = if closed {
        [(9.2, 12.0, 13.0), (13.4, 11.0, 17.2), (17.6, 11.4, 21.4), (21.8, 12.6, 25.2)]
    } else {
        [(9.2, 5.0, 13.0), (13.4, 3.0, 17.2), (17.6, 4.2, 21.4), (21.8, 7.5, 25.2)]
    };
    let (palm_top, palm_bot) = if closed { (14.5, 27.0) } else { (14.0, 29.0) };
    let thumb = if closed {
        (Pos2::new(11.0, 22.0), Pos2::new(8.2, 18.6))
    } else {
        (Pos2::new(11.5, 24.0), Pos2::new(5.6, 17.2))
    };
    let edge = (1.15 * k).max(1.0 / ctx.pixels_per_point()); // 테두리 굵기: 적어도 화면 점 하나
    for (grow, col) in [(edge, Color32::BLACK), (0.0, Color32::WHITE)] {
        for (x0, y0, x1) in fingers {
            let r = Rect::from_min_max(at(x0, y0), at(x1, 20.0)).expand(grow);
            lp.rect_filled(r, r.width() / 2.0, col);
        }
        let r = Rect::from_min_max(at(9.2, palm_top), at(25.2, palm_bot)).expand(grow);
        lp.rect_filled(r, 5.5 * k + grow, col);
        let (a, b, w) = (at(thumb.0.x, thumb.0.y), at(thumb.1.x, thumb.1.y), 4.2 * k + 2.0 * grow);
        lp.line_segment([a, b], Stroke::new(w, col));
        lp.circle_filled(a, w / 2.0, col);
        lp.circle_filled(b, w / 2.0, col);
    }
    let (y0, y1) = if closed { (13.5, 17.5) } else { (9.0, 17.0) };
    for x in [13.2, 17.4, 21.6] {
        lp.line_segment(
            [at(x, y0), at(x, y1)],
            Stroke::new((0.7 * k).max(1.0 / ctx.pixels_per_point()), Color32::BLACK),
        );
    }
}
/// 화면 점에 딱 맞춘 + 표시: 창 위치가 소수점 자리에 걸려도 가로·세로 획이 늘 같은 굵기, 정가운데에서 만남
pub(crate) fn crisp_plus(p: &egui::Painter, c: Pos2, arm: f32, col: Color32) {
    let k = p.ctx().pixels_per_point();
    let t = (1.4 * k).round().max(1.0); // 획 굵기 (화면 점)
    let a = (arm * k).round(); // 팔 길이 (화면 점)
    let (cx, cy) = ((c.x * k - t / 2.0).round(), (c.y * k - t / 2.0).round()); // 가운데 획의 왼쪽·위 (화면 점)
    let px = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(Pos2::new(x0 / k, y0 / k), Pos2::new(x1 / k, y1 / k));
    let mut m = egui::Mesh::default();
    m.add_colored_rect(px(cx - a, cy, cx + t + a, cy + t), col);
    m.add_colored_rect(px(cx, cy - a, cx + t, cy + t + a), col);
    p.add(egui::Shape::mesh(m));
}
/// 따로 떨어진 창: N-dir 창 밖으로 옮겨 둘 수 있음. 닫기 단추나 Esc 로 닫음
pub(crate) fn subwin(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    size: [f32; 2],
    open: &mut bool,
    add: impl FnOnce(&mut egui::Ui),
) {
    let mut add = Some(add);
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of(id),
        egui::ViewportBuilder::default().with_title(title).with_inner_size(size),
        |ui, _class| {
            if ui
                .ctx()
                .input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape))
            {
                *open = false;
            }
            egui::Frame::new()
                .inner_margin(10.0)
                .fill(ui.visuals().panel_fill)
                .show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    if let Some(f) = add.take() {
                        f(ui);
                    }
                });
        },
    );
}
/// 따로 뜨는 창의 입력 칸. 연회색 바탕에서도 칸이 보이게 옅은 테두리를 두른다
pub(crate) fn field(ui: &mut egui::Ui, edit: egui::TextEdit) -> egui::Response {
    ui.scope(|ui| {
        ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0, LINE);
        ui.add(edit)
    })
    .inner
}
/// 창에 하나뿐인 입력 칸: 초점이 아무 데도 없으면 이 칸에 둔다. 돌려주는 값: 이 칸에서 Enter 를 눌렀는가
pub(crate) fn only_field(ui: &mut egui::Ui, edit: egui::TextEdit) -> bool {
    let r = field(ui, edit);
    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    if !enter && ui.memory(|m| m.focused().is_none()) {
        r.request_focus();
    }
    enter
}
/// 정렬 메뉴 (2.5 와 같은 구성): 기준 열 → 방향 → (날짜일 때) 폴더 위치 → 다른 탭·창에 적용
pub(crate) fn sort_menu(ui: &mut egui::Ui, pid: PaneId, so: Sort, acts: &mut Vec<Act>) {
    for (col, name) in [(0u8, "이름"), (3, "수정한 날짜"), (1, "크기"), (2, "유형")] {
        if menu_item(ui, &chk(so.col == col, name), "") {
            acts.push(Act::SortSet(
                pid,
                Sort {
                    col,
                    desc: so.desc,
                    mix: so.mix && col == 3,
                },
            ));
        }
    }
    ui.separator();
    let words = match so.col {
        0 => ("오름차순 (가 → 하, 1 → 9)", "내림차순 (하 → 가, 9 → 1)"),
        1 => ("작은 것부터", "큰 것부터"),
        3 => ("오래된 것부터", "최근 것부터"),
        _ => ("오름차순", "내림차순"),
    };
    if menu_item(ui, &chk(!so.desc, words.0), "") {
        acts.push(Act::SortSet(pid, Sort { desc: false, ..so }));
    }
    if menu_item(ui, &chk(so.desc, words.1), "") {
        acts.push(Act::SortSet(pid, Sort { desc: true, ..so }));
    }
    ui.separator();
    if so.col == 3 {
        if menu_item(ui, &chk(!so.mix, "폴더를 맨 위에 (파일만 날짜순)"), "") {
            acts.push(Act::SortSet(pid, Sort { mix: false, ..so }));
        }
        if menu_item(ui, &chk(so.mix, "폴더·파일 구분 없이 전체 날짜순"), "") {
            acts.push(Act::SortSet(pid, Sort { mix: true, ..so }));
        }
        ui.separator();
    }
    if menu_item(ui, "이 창의 모든 탭에 같은 정렬 적용", "") {
        acts.push(Act::SortTabs(pid));
    }
    if menu_item(ui, "모든 창에 같은 정렬 적용", "") {
        acts.push(Act::SortAll(pid));
    }
}
/// 창 추가 위치 고르기 (2.5 와 같은 그림 방식): 가운데가 지금 창, 둘레 네 칸이 붙일 방향
pub(crate) fn split_picker(ui: &mut egui::Ui, pid: PaneId, acts: &mut Vec<Act>) {
    ui.label(egui::RichText::new("새 창을 붙일 자리 (방향키)").size(11.0));
    for (k, side, before) in [
        (Key::ArrowLeft, true, true),
        (Key::ArrowRight, true, false),
        (Key::ArrowUp, false, true),
        (Key::ArrowDown, false, false),
    ] {
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, k)) {
            acts.push(if before {
                Act::SplitBefore(pid, side)
            } else {
                Act::Split(pid, side)
            });
            ui.close();
        }
    }
    let cell = vec2(46.0, 40.0);
    let mut btn = |ui: &mut egui::Ui, label: &str, side: bool, before: bool| {
        let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
        let p = ui.painter();
        if resp.hovered() {
            p.rect_filled(r, 4.0, Color32::from_rgb(225, 240, 235));
        }
        let b = Rect::from_center_size(r.center() - vec2(0.0, 6.0), vec2(24.0, 18.0));
        p.rect_filled(b, 2.0, Color32::WHITE);
        p.rect_stroke(b, 2.0, Stroke::new(1.3, Color32::from_rgb(90, 100, 110)), StrokeKind::Inside);
        let half = if side {
            Rect::from_min_size(
                Pos2::new(if before { b.min.x } else { b.center().x }, b.min.y),
                vec2(b.width() / 2.0, b.height()),
            )
        } else {
            Rect::from_min_size(
                Pos2::new(b.min.x, if before { b.min.y } else { b.center().y }),
                vec2(b.width(), b.height() / 2.0),
            )
        };
        p.rect_filled(half.shrink(1.5), 1.0, GREEN.gamma_multiply(0.75));
        p.text(
            Pos2::new(r.center().x, r.max.y - 7.0),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(10.5),
            Color32::from_rgb(30, 30, 30),
        );
        if resp.clicked() {
            acts.push(if before {
                Act::SplitBefore(pid, side)
            } else {
                Act::Split(pid, side)
            });
            ui.close();
        }
    };
    let blank = |ui: &mut egui::Ui| {
        ui.allocate_exact_size(cell, Sense::hover());
    };
    ui.horizontal(|ui| {
        blank(ui);
        btn(ui, "위", false, true);
        blank(ui);
    });
    ui.horizontal(|ui| {
        btn(ui, "왼쪽", true, true);
        let (r, _) = ui.allocate_exact_size(cell, Sense::hover());
        ui.painter().rect_filled(r.shrink(3.0), 4.0, Color32::from_rgb(232, 236, 240));
        ui.painter().text(
            r.center(),
            Align2::CENTER_CENTER,
            "지금 창",
            FontId::proportional(FONT),
            Color32::from_rgb(90, 90, 90),
        );
        btn(ui, "오른쪽", true, false);
    });
    ui.horizontal(|ui| {
        blank(ui);
        btn(ui, "아래", false, false);
        blank(ui);
    });
}
pub(crate) fn chk(on: bool, label: &str) -> String {
    format!("{} {label}", if on { "✔" } else { "    " })
}

/// 배치 모양을 그린 단추
pub(crate) fn preset_icon(ui: &mut egui::Ui, kind: usize) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
    let resp = resp.on_hover_text(format!(
        "{}{}",
        PRESET_NAMES[kind],
        match kind {
            0 => "  (Ctrl+1)",
            1 => "  (Ctrl+2)",
            3 => "  (Ctrl+3)",
            5 => "  (Ctrl+4)",
            _ => "",
        }
    ));
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(0, 0, 0, 28));
    }
    let b = Rect::from_center_size(r.center(), vec2(16.0, 13.0));
    let st = Stroke::new(1.4, Color32::from_rgb(0, 120, 100));
    let c = b.center();
    p.rect_filled(b, 1.0, Color32::WHITE);
    p.rect_stroke(b, 1.0, st, StrokeKind::Inside);
    match kind {
        1 => {
            p.vline(c.x, b.y_range(), st);
        }
        2 => {
            p.hline(b.x_range(), c.y, st);
        }
        3 => {
            p.vline(c.x, b.y_range(), st);
            p.hline(c.x..=b.max.x, c.y, st);
        }
        4 => {
            p.vline(b.min.x + b.width() / 3.0, b.y_range(), st);
            p.vline(b.min.x + b.width() * 2.0 / 3.0, b.y_range(), st);
        }
        5 => {
            p.vline(c.x, b.y_range(), st);
            p.hline(b.x_range(), c.y, st);
        }
        _ => {}
    }
    resp
}

pub(crate) fn to_rect(r: R) -> Rect {
    Rect::from_min_size(Pos2::new(r.x, r.y), vec2(r.w, r.h))
}
pub(crate) fn text(ui: &egui::Ui, clip: Rect, pos: Pos2, anchor: Align2, s: &str, color: Color32) {
    ui.painter()
        .with_clip_rect(clip)
        .text(pos, anchor, s, FontId::proportional(FONT), color);
}
pub(crate) fn small_btn(ui: &mut egui::Ui, label: &str, tip: &str, on: bool) -> bool {
    ui.add_enabled(on, egui::Button::new(label).frame(false).min_size(vec2(20.0, 20.0)))
        .on_hover_text(tip)
        .clicked()
}

/// 직접 그린 아이콘 단추 (글꼴에 없는 기호에 기대지 않음)
pub(crate) fn icon(ui: &mut egui::Ui, kind: Ic, tip: &str, sense: Sense) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(20.0, 20.0), sense);
    let resp = resp.on_hover_text(tip);
    let p = ui.painter();
    if resp.hovered() && kind != Ic::Grip {
        p.rect_filled(r, 3.0, Color32::from_rgba_unmultiplied(0, 0, 0, 28));
    }
    let (c, ink) = (r.center(), Color32::from_rgb(70, 78, 88));
    let st = Stroke::new(1.3, ink);
    let b = Rect::from_center_size(c, vec2(13.0, 11.0));
    match kind {
        Ic::Back | Ic::Fwd => {
            let on = ui.is_enabled();
            p.circle_filled(
                c,
                8.0,
                if on {
                    Color32::from_rgb(52, 120, 220)
                } else {
                    Color32::from_rgb(196, 200, 206)
                },
            );
            let d = if kind == Ic::Back { -1.0 } else { 1.0 };
            let w = Stroke::new(1.8, Color32::WHITE);
            p.line_segment([c + vec2(-4.0 * d, 0.0), c + vec2(4.0 * d, 0.0)], w);
            p.line_segment([c + vec2(4.0 * d, 0.0), c + vec2(0.5 * d, -3.5)], w);
            p.line_segment([c + vec2(4.0 * d, 0.0), c + vec2(0.5 * d, 3.5)], w);
        }
        Ic::UpDir => {
            let on = ui.is_enabled();
            let f = Rect::from_center_size(c + vec2(-1.0, 1.5), vec2(13.0, 9.0));
            let y = if on {
                Color32::from_rgb(245, 196, 81)
            } else {
                Color32::from_rgb(215, 215, 215)
            };
            p.rect_filled(Rect::from_min_size(f.min + vec2(0.0, -2.0), vec2(5.0, 3.0)), 1.0, y);
            p.rect_filled(f, 1.5, y);
            let g = Stroke::new(
                2.0,
                if on {
                    Color32::from_rgb(0, 150, 60)
                } else {
                    Color32::from_rgb(170, 170, 170)
                },
            );
            let q = c + vec2(3.0, -1.0);
            p.line_segment([q + vec2(0.0, 5.0), q + vec2(0.0, -5.0)], g);
            p.line_segment([q + vec2(0.0, -5.5), q + vec2(-3.5, -1.5)], g);
            p.line_segment([q + vec2(0.0, -5.5), q + vec2(3.5, -1.5)], g);
        }
        Ic::Pc => {
            let sc = Rect::from_center_size(c + vec2(0.0, -1.5), vec2(14.0, 9.5));
            p.rect_filled(sc, 1.0, Color32::from_rgb(60, 70, 85));
            p.rect_filled(sc.shrink(1.3), 0.5, Color32::from_rgb(70, 150, 235));
            p.rect_filled(
                Rect::from_center_size(c + vec2(0.0, 4.5), vec2(2.5, 3.0)),
                0.0,
                Color32::from_rgb(60, 70, 85),
            );
            p.rect_filled(
                Rect::from_center_size(c + vec2(0.0, 6.5), vec2(8.0, 1.6)),
                0.0,
                Color32::from_rgb(60, 70, 85),
            );
        }
        Ic::SortIc => {
            let a = Stroke::new(1.6, Color32::from_rgb(40, 100, 200));
            let q = c + vec2(-4.5, 0.0);
            p.line_segment([q + vec2(0.0, -6.0), q + vec2(0.0, 6.0)], a);
            p.line_segment([q + vec2(0.0, 6.0), q + vec2(-3.0, 2.5)], a);
            p.line_segment([q + vec2(0.0, 6.0), q + vec2(3.0, 2.5)], a);
            for (i, w) in [8.0f32, 6.0, 4.0].iter().enumerate() {
                let y = c.y - 4.5 + i as f32 * 4.5;
                p.line_segment([Pos2::new(c.x + 0.5, y), Pos2::new(c.x + 0.5 + w, y)], st);
            }
        }
        Ic::AddPane => {
            let w = Rect::from_center_size(c + vec2(-1.0, 0.0), vec2(13.0, 11.0));
            p.rect_stroke(w, 1.0, st, StrokeKind::Inside);
            p.rect_filled(Rect::from_min_size(w.min, vec2(w.width(), 3.0)), 0.0, ink);
            let q = c + vec2(4.5, 4.0);
            p.circle_filled(q, 4.5, Color32::WHITE);
            let g = Stroke::new(1.8, Color32::from_rgb(0, 150, 60));
            p.line_segment([q + vec2(-3.0, 0.0), q + vec2(3.0, 0.0)], g);
            p.line_segment([q + vec2(0.0, -3.0), q + vec2(0.0, 3.0)], g);
        }
        Ic::Refresh => {
            let g = Stroke::new(1.6, Color32::from_rgb(0, 140, 70));
            let n = 14;
            let pts: Vec<Pos2> = (0..=n)
                .map(|i| {
                    let a = -0.6 + i as f32 * (4.9 / n as f32);
                    c + vec2(a.cos() * 5.5, a.sin() * 5.5)
                })
                .collect();
            p.add(egui::Shape::line(pts.clone(), g));
            let e = pts[n];
            p.line_segment([e, e + vec2(-4.0, -0.5)], g);
            p.line_segment([e, e + vec2(0.5, -4.0)], g);
        }
        Ic::Rename => {
            let b = Rect::from_center_size(c, vec2(14.0, 9.0));
            p.rect_stroke(b, 1.0, Stroke::new(1.2, Color32::from_rgb(40, 100, 200)), StrokeKind::Inside);
            p.text(
                b.center() - vec2(1.5, 0.5),
                Align2::CENTER_CENTER,
                "ab",
                FontId::proportional(7.5),
                ink,
            );
            p.vline(b.max.x - 3.0, (b.min.y - 2.0)..=(b.max.y + 2.0), Stroke::new(1.2, ink));
        }
        Ic::Grip => {
            for dx in [-2.5f32, 2.5] {
                for dy in [-4.0f32, 0.0, 4.0] {
                    p.circle_filled(c + vec2(dx, dy), 1.2, Color32::from_rgb(110, 118, 128));
                }
            }
        }
        Ic::SplitR => {
            p.rect_stroke(b, 1.0, st, StrokeKind::Inside);
            p.vline(c.x, b.y_range(), st);
            p.rect_filled(
                Rect::from_min_max(Pos2::new(c.x, b.min.y), b.max).shrink(1.3),
                0.0,
                GREEN.gamma_multiply(0.45),
            );
        }
        Ic::SplitD => {
            p.rect_stroke(b, 1.0, st, StrokeKind::Inside);
            p.hline(b.x_range(), c.y, st);
            p.rect_filled(
                Rect::from_min_max(Pos2::new(b.min.x, c.y), b.max).shrink(1.3),
                0.0,
                GREEN.gamma_multiply(0.45),
            );
        }
        Ic::Find => {
            let s = Stroke::new(1.6, ink);
            p.circle_stroke(c + vec2(-1.5, -1.5), 4.3, s);
            p.line_segment([c + vec2(1.7, 1.7), c + vec2(5.5, 5.5)], Stroke::new(2.0, ink));
        }
        Ic::FindIn => {
            // 폴더 + 돋보기: 고른 폴더 안에서 찾기
            let f = Rect::from_min_size(c + vec2(-7.5, -4.0), vec2(11.0, 8.5));
            p.rect_filled(
                Rect::from_min_size(f.min + vec2(0.0, -2.0), vec2(5.0, 3.0)),
                1.0,
                Color32::from_rgb(232, 176, 60),
            );
            p.rect_filled(f, 1.5, Color32::from_rgb(245, 196, 81));
            let s = Stroke::new(1.5, ink);
            p.circle_filled(c + vec2(2.5, 1.5), 3.4, Color32::WHITE);
            p.circle_stroke(c + vec2(2.5, 1.5), 3.4, s);
            p.line_segment([c + vec2(5.0, 4.0), c + vec2(8.0, 7.0)], Stroke::new(1.9, ink));
        }
        Ic::Close => {
            let s = Stroke::new(1.4, ink);
            p.line_segment([c + vec2(-4.0, -4.0), c + vec2(4.0, 4.0)], s);
            p.line_segment([c + vec2(-4.0, 4.0), c + vec2(4.0, -4.0)], s);
        }
        Ic::Delete => {
            let s = Stroke::new(2.2, Color32::from_rgb(214, 40, 40));
            p.line_segment([c + vec2(-4.5, -4.5), c + vec2(4.5, 4.5)], s);
            p.line_segment([c + vec2(-4.5, 4.5), c + vec2(4.5, -4.5)], s);
        }
        Ic::NewFolder => {
            let f = Rect::from_center_size(c + vec2(-1.0, 1.0), vec2(12.0, 9.0));
            p.rect_filled(
                Rect::from_min_size(f.min + vec2(0.0, -2.0), vec2(5.0, 3.0)),
                1.0,
                Color32::from_rgb(231, 174, 48),
            );
            p.rect_filled(f, 1.5, Color32::from_rgb(245, 196, 81));
            let q = c + vec2(5.0, -4.0);
            let s = Stroke::new(1.8, Color32::from_rgb(0, 140, 70));
            p.line_segment([q + vec2(-3.0, 0.0), q + vec2(3.0, 0.0)], s);
            p.line_segment([q + vec2(0.0, -3.0), q + vec2(0.0, 3.0)], s);
        }
        Ic::Cut => {
            p.line_segment([c + vec2(-3.5, -6.0), c + vec2(2.5, 3.0)], st);
            p.line_segment([c + vec2(3.5, -6.0), c + vec2(-2.5, 3.0)], st);
            let rs = Stroke::new(1.3, Color32::from_rgb(200, 50, 50));
            p.circle_stroke(c + vec2(-3.5, 4.5), 2.2, rs);
            p.circle_stroke(c + vec2(3.5, 4.5), 2.2, rs);
        }
        Ic::Copy => {
            let a = Rect::from_min_size(c + vec2(-5.5, -6.0), vec2(8.0, 9.5));
            p.rect_stroke(a, 1.0, st, StrokeKind::Inside);
            let b2 = a.translate(vec2(3.5, 3.0));
            p.rect_filled(b2, 1.0, Color32::WHITE);
            p.rect_stroke(b2, 1.0, st, StrokeKind::Inside);
        }
        Ic::Paste => {
            let a = Rect::from_center_size(c + vec2(0.0, 0.5), vec2(11.0, 12.0));
            p.rect_filled(a, 1.5, Color32::from_rgb(196, 160, 110));
            p.rect_filled(a.shrink2(vec2(2.0, 2.5)).translate(vec2(0.0, 1.0)), 0.5, Color32::WHITE);
            p.rect_filled(
                Rect::from_center_size(Pos2::new(c.x, a.min.y + 0.5), vec2(5.0, 3.0)),
                1.0,
                ink,
            );
        }
    }
    resp
}
