//! 따로 뜨는 창: 단축키, 정보, 라이선스, 폴더로 보내기, 배치 저장, 이름 일괄 바꾸기, 글자색, 찾기
use super::*;

impl App {
    /// 찾기 창과 단축키 창
    pub(crate) fn windows_ui(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        if self.help {
            let mut open = true;
            subwin(ctx, "ndir-keys", "N-dir 단축키", [520.0, 560.0], &mut open, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    egui::Grid::new("keys")
                        .num_columns(2)
                        .spacing([18.0, 3.0])
                        .striped(true)
                        .show(ui, |ui| {
                            for (k, d) in KEYS {
                                ui.label(egui::RichText::new(*k).strong());
                                ui.label(*d);
                                ui.end_row();
                            }
                        });
                });
            });
            self.help = open;
        }
        if self.about && !self.about_was {
            self.update.open(ctx);
        }
        self.about_was = self.about;
        if self.about {
            let mut open = true;
            let state = self.update.state();
            subwin(ctx, "ndir-about", "N-dir 정보", [420.0, 210.0], &mut open, |ui| {
                ui.label(egui::RichText::new("N-dir").strong().size(17.0));
                ui.horizontal(|ui| {
                    let kind = if VERSION.contains('-') { "시험판" } else { "정식판" };
                    ui.label(egui::RichText::new(format!("설치된 버전: {VERSION} ({kind})")).strong());
                    if ui.small_button("복사").clicked() {
                        ui.ctx().copy_text(format!("N-dir {VERSION}"));
                    }
                });
                let (ok, new, gray) = (
                    Color32::from_rgb(0, 110, 90),
                    Color32::from_rgb(170, 60, 20),
                    Color32::from_rgb(110, 110, 110),
                );
                let mut newer = None;
                let (msg, ink) = match state {
                    update::State::Asking => ("최신 버전을 확인하는 중…".to_string(), gray),
                    update::State::Failed => ("최신 버전을 확인하지 못했습니다. 인터넷 연결을 확인해 주세요.".to_string(), gray),
                    update::State::Latest(v) => match update::compare(VERSION, &v) {
                        std::cmp::Ordering::Less => {
                            newer = Some(v.clone());
                            (format!("새 버전 {v} 이(가) 나왔습니다."), new)
                        }
                        std::cmp::Ordering::Equal => ("최신 버전을 쓰고 있습니다.".to_string(), ok),
                        std::cmp::Ordering::Greater => (format!("최신 정식 버전 {v} 보다 앞선 시험판입니다."), ok),
                    },
                };
                ui.label(egui::RichText::new(msg).color(ink));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if let Some(v) = newer {
                        if ui.button(format!("{v} 바로 내려받기")).clicked() {
                            sys::open(update::file_url());
                        }
                    }
                    if ui.button("다운로드 페이지 열기").clicked() {
                        sys::open(update::PAGE);
                    }
                });
                ui.add_space(6.0);
                ui.label("탐색창을 원하는 만큼 이어 붙여 쓰는 파일 탐색 프로그램");
                ui.label(format!("오류·개선 요청: {CONTACT}"));
            });
            self.about = open;
        }
        if self.lic {
            let mut open = true;
            subwin(ctx, "ndir-lic", "오픈소스 라이선스", [500.0, 340.0], &mut open, |ui| {
                ui.label("N-dir 는 아래 오픈소스 소프트웨어를 사용합니다. 주요 항목만 적은 것이며, 전체 목록과 라이선스·저작권 고지 원문은 아래 단추로 볼 수 있습니다.");
                if ui.button("전체 목록과 라이선스 전문 열기").clicked() {
                    let f = std::env::temp_dir().join("N-dir_오픈소스_라이선스.txt");
                    if std::fs::write(&f, NOTICES).is_ok() {
                        sys::open(&f);
                    }
                }
                ui.add_space(4.0);
                egui::Grid::new("lic")
                    .num_columns(2)
                    .spacing([14.0, 3.0])
                    .striped(true)
                    .show(ui, |ui| {
                        for (n, l) in [
                            ("egui / eframe", "MIT 또는 Apache-2.0"),
                            ("winit", "Apache-2.0"),
                            ("serde / serde_json", "MIT 또는 Apache-2.0"),
                            ("chrono", "MIT 또는 Apache-2.0"),
                            ("image", "MIT 또는 Apache-2.0"),
                            ("zip", "MIT"),
                            ("encoding_rs", "(MIT 또는 Apache-2.0) 및 BSD-3-Clause"),
                            ("trash", "MIT"),
                            ("open", "MIT"),
                            ("windows / windows-sys", "MIT 또는 Apache-2.0"),
                            ("Rust 표준 라이브러리", "MIT 또는 Apache-2.0"),
                        ] {
                            ui.label(n);
                            ui.label(l);
                            ui.end_row();
                        }
                    });
            });
            self.lic = open;
        }
        if let Some((mv, text)) = &mut self.sendto {
            let (mut open, mut go): (bool, Option<PathBuf>) = (true, None);
            let mv = *mv;
            let mut cands: Vec<PathBuf> = self
                .tree
                .pane_list()
                .iter()
                .filter(|p| **p != self.active)
                .filter_map(|p| {
                    self.panes
                        .get(p)
                        .map(|pp| pp.tabs[pp.cur.min(pp.tabs.len() - 1)].path.clone())
                })
                .filter(|d| d != Path::new(fsx::PC))
                .collect();
            for f in &self.favorites {
                if !cands.contains(f) {
                    cands.push(f.clone());
                }
            }
            cands.dedup();
            subwin(
                ctx,
                "ndir-sendto",
                if mv { "폴더로 이동" } else { "폴더로 복사" },
                [540.0, 360.0],
                &mut open,
                |ui| {
                    ui.label("보낼 폴더를 고르거나 경로를 입력하세요.");
                    ui.horizontal(|ui| {
                        let enter = only_field(
                            ui,
                            egui::TextEdit::singleline(text).hint_text("폴더 경로").desired_width(360.0),
                        );
                        if ui.button(if mv { "이동" } else { "복사" }).clicked() || (enter && !text.trim().is_empty()) {
                            go = Some(PathBuf::from(text.trim().trim_matches('"')));
                        }
                    });
                    ui.separator();
                    ui.label(
                        egui::RichText::new(if mv {
                            "다른 창에 열려 있는 폴더와 즐겨찾기 (누르면 위 칸에 채워지고, [이동]을 눌러야 옮깁니다)"
                        } else {
                            "다른 창에 열려 있는 폴더와 즐겨찾기 (누르면 바로 복사합니다)"
                        })
                            .size(11.0)
                            .color(Color32::GRAY),
                    );
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for c in &cands {
                            if menu_item(ui, &c.to_string_lossy(), "") {
                                if mv {
                                    *text = c.to_string_lossy().into_owned();
                                } else {
                                    go = Some(c.clone());
                                }
                            }
                        }
                    });
                },
            );
            if let Some(d) = go {
                acts.push(Act::SendGo(d, mv));
            } else if !open {
                self.sendto = None;
            }
        }
        if let Some(v) = &self.purge {
            let (mut yes, mut no) = (false, false);
            egui::Window::new("완전히 삭제")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    let what = if v.len() == 1 {
                        format!("'{}'", v[0].file_name().unwrap_or_default().to_string_lossy())
                    } else {
                        format!("항목 {}개", v.len())
                    };
                    ui.label(format!("{what}을(를) 완전히 삭제하시겠습니까?"));
                    ui.label(
                        egui::RichText::new("휴지통으로 가지 않아 되돌릴 수 없습니다.").color(Color32::from_rgb(170, 50, 0)),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("   예 (Enter)   ").clicked() {
                            yes = true;
                        }
                        if ui.button("   아니요 (Esc)   ").clicked() {
                            no = true;
                        }
                    });
                    ui.input(|i| {
                        if i.key_pressed(Key::Enter) {
                            yes = true;
                        }
                        if i.key_pressed(Key::Escape) {
                            no = true;
                        }
                    });
                });
            if yes {
                acts.push(Act::Purge);
            } else if no {
                self.purge = None;
            }
        }
        if let Some(name) = &mut self.name_input {
            let (mut open, mut go) = (true, false);
            subwin(ctx, "ndir-layoutname", "배치 저장", [360.0, 120.0], &mut open, |ui| {
                ui.label("지금 창 배치와 열린 탭을 이 이름으로 저장합니다.");
                let enter = only_field(
                    ui,
                    egui::TextEdit::singleline(name)
                        .hint_text("예: 문서 정리용")
                        .desired_width(240.0),
                );
                if ui.button("저장").clicked() || enter {
                    go = true;
                }
            });
            if go {
                acts.push(Act::LayoutSave(name.clone()));
                self.name_input = None;
            } else if !open {
                self.name_input = None;
            }
        }
        if let Some(name) = &mut self.shortcut_input {
            let (mut open, mut go) = (true, false);
            subwin(
                ctx,
                "ndir-shortcutname",
                "바탕 화면에 배치 바로가기 만들기",
                [440.0, 130.0],
                &mut open,
                |ui| {
                    ui.label("바로가기 이름 (바탕 화면에 \"N-dir - 이름\" 으로 만들어집니다).");
                    ui.label("이 바로가기로 열면 지금의 창 배치와 폴더로 시작합니다.");
                    let enter = only_field(
                        ui,
                        egui::TextEdit::singleline(name)
                            .hint_text("예: 문서 정리용")
                            .desired_width(260.0),
                    );
                    if ui.button("만들기").clicked() || enter {
                        go = true;
                    }
                },
            );
            if go {
                acts.push(Act::ShortcutMake(name.clone()));
                self.shortcut_input = None;
            } else if !open {
                self.shortcut_input = None;
            }
        }
        if let Some(fe) = &mut self.fav_edit {
            let (mut open, mut ok, mut cancel) = (true, false, false);
            subwin(ctx, "ndir-favs", "즐겨찾기 구성", [620.0, 400.0], &mut open, |ui| {
                ui.label("끌어서 순서를 바꿉니다. 빼려면 고른 뒤 [빼기] (폴더 자체는 지워지지 않음)");
                let row_h = 24.0;
                let list_h = (ui.available_height() - 44.0).max(60.0);
                egui::ScrollArea::vertical()
                    .max_height(list_h)
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        let mut swap = None;
                        let n = fe.list.len();
                        for i in 0..n {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::hover());
                            // 항목(경로)마다 고정된 이름표: 순서가 바뀌어도 끌고 있는 항목을 계속 따라감
                            let resp = ui.interact(rect, ui.id().with(("fav", &fe.list[i])), egui::Sense::click_and_drag());
                            if resp.clicked() || resp.drag_started() {
                                fe.sel = Some(i);
                            }
                            let picked = fe.sel == Some(i);
                            if picked || resp.hovered() {
                                ui.painter().rect_filled(
                                    rect,
                                    2.0,
                                    if picked {
                                        egui::Color32::from_rgb(204, 228, 247)
                                    } else {
                                        egui::Color32::from_rgb(238, 238, 238)
                                    },
                                );
                            }
                            ui.painter().with_clip_rect(rect).text(
                                egui::Pos2::new(rect.min.x + 8.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                fe.list[i].to_string_lossy(),
                                egui::FontId::proportional(FONT),
                                egui::Color32::from_rgb(30, 30, 30),
                            );
                            if resp.dragged() {
                                if let Some(y) = ui.input(|k| k.pointer.latest_pos()).map(|p| p.y) {
                                    if y < rect.min.y && i > 0 {
                                        swap = Some((i, i - 1));
                                    } else if y > rect.max.y && i + 1 < n {
                                        swap = Some((i, i + 1));
                                    }
                                }
                            }
                        }
                        if let Some((a, b)) = swap {
                            fe.list.swap(a, b);
                            fe.sel = Some(b);
                        }
                    });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let sel = fe.sel.filter(|&i| i < fe.list.len());
                    if ui.add_enabled(sel.is_some(), egui::Button::new("빼기")).clicked() {
                        if let Some(i) = sel {
                            fe.list.remove(i);
                            fe.sel = None;
                        }
                    }
                    if ui
                        .add_enabled(sel.is_some_and(|i| i > 0), egui::Button::new("▲ 위로"))
                        .clicked()
                    {
                        if let Some(i) = sel {
                            fe.list.swap(i, i - 1);
                            fe.sel = Some(i - 1);
                        }
                    }
                    if ui
                        .add_enabled(sel.is_some_and(|i| i + 1 < fe.list.len()), egui::Button::new("▼ 아래로"))
                        .clicked()
                    {
                        if let Some(i) = sel {
                            fe.list.swap(i, i + 1);
                            fe.sel = Some(i + 1);
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("취소").clicked() {
                            cancel = true;
                        }
                        if ui.button("확인").clicked() {
                            ok = true;
                        }
                    });
                });
            });
            if ok {
                acts.push(Act::FavSet(fe.list.clone()));
            } else if cancel || !open {
                self.fav_edit = None;
            }
        }
        if let Some(b) = &mut self.batch {
            let (mut open, mut go) = (true, false);
            subwin(ctx, "ndir-batch", "이름 일괄 바꾸기", [620.0, 480.0], &mut open, |ui| {
                egui::Grid::new("batch").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label("찾을 글자");
                    ui.horizontal(|ui| {
                        field(ui, egui::TextEdit::singleline(&mut b.find).desired_width(150.0));
                        ui.label("→ 바꿀 글자");
                        field(ui, egui::TextEdit::singleline(&mut b.rep).desired_width(150.0));
                    });
                    ui.end_row();
                    ui.label("이름 틀");
                    ui.horizontal(|ui| {
                        field(ui, egui::TextEdit::singleline(&mut b.pattern).desired_width(200.0));
                        ui.label(
                            egui::RichText::new("{이름} = 원래 이름, {번호} = 차례 번호")
                                .size(11.0)
                                .color(Color32::GRAY),
                        );
                    });
                    ui.end_row();
                    ui.label("번호");
                    ui.horizontal(|ui| {
                        ui.label("시작");
                        ui.add(egui::DragValue::new(&mut b.start).range(0..=99999));
                        ui.label("자릿수");
                        ui.add(egui::DragValue::new(&mut b.digits).range(1..=6));
                    });
                    ui.end_row();
                });
                ui.separator();
                let names: Vec<(String, String)> = b
                    .items
                    .iter()
                    .map(|(p, d, no)| {
                        let o = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        let n = ops::batch_name(&o, *d, *no, &b.find, &b.rep, &b.pattern, b.start, b.digits);
                        (o, n)
                    })
                    .collect();
                // 줄마다 바꿀 수 없는 까닭: 같은 이름이 둘 / 쓸 수 없는 글자 / 고르지 않은 파일의 이름
                let mut count: HashMap<String, usize> = HashMap::new();
                for x in &names {
                    *count.entry(ops::name_key(&x.1, b.fold)).or_default() += 1;
                }
                let why = |o: &str, n: &str| {
                    let k = ops::name_key(n, b.fold);
                    if count.get(&k).is_some_and(|c| *c > 1) {
                        Some("같은 이름이 둘 이상 생깁니다")
                    } else if o != n && ops::bad_name(n, cfg!(windows)) {
                        Some("쓸 수 없는 이름입니다")
                    } else if o != n && b.taken.contains(&k) {
                        Some("고르지 않은 파일이 이미 쓰는 이름입니다")
                    } else {
                        None
                    }
                };
                let changed = names.iter().filter(|x| x.0 != x.1).count();
                let clash = names.iter().find_map(|x| why(&x.0, &x.1));
                ui.horizontal(|ui| {
                    ui.label(format!("{}개 중 {changed}개가 바뀝니다", names.len()));
                    if let Some(t) = clash {
                        ui.colored_label(Color32::from_rgb(190, 40, 0), format!("{t} (빨간 줄)"));
                    } else if !b.failed.is_empty() {
                        ui.colored_label(Color32::from_rgb(190, 40, 0), &b.failed);
                    }
                    if ui.add_enabled(changed > 0 && clash.is_none(), egui::Button::new("바꾸기")).clicked() {
                        go = true;
                    }
                });
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .max_height(260.0)
                    .show_rows(ui, ROW_H, names.len(), |ui, range| {
                        for i in range {
                            let (o, n) = &names[i];
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                            let half = r.width() / 2.0;
                            text(
                                ui,
                                Rect::from_min_size(r.min, vec2(half - 8.0, ROW_H)),
                                Pos2::new(r.min.x + 4.0, r.center().y),
                                Align2::LEFT_CENTER,
                                o,
                                Color32::GRAY,
                            );
                            text(
                                ui,
                                r,
                                Pos2::new(r.min.x + half, r.center().y),
                                Align2::LEFT_CENTER,
                                &format!("→ {n}"),
                                if why(o, n).is_some() {
                                    Color32::from_rgb(190, 40, 0)
                                } else if o != n {
                                    Color32::from_rgb(0, 110, 90)
                                } else {
                                    Color32::from_rgb(60, 60, 60)
                                },
                            );
                        }
                    });
            });
            if go {
                acts.push(Act::BatchApply);
            } else if !open {
                self.batch = None;
            }
        }
        if let Some(groups) = &mut self.color_edit {
            let (mut open, mut changed, mut del) = (true, false, None);
            subwin(
                ctx,
                "ndir-colors",
                "확장자별 글자색 고르기",
                [480.0, 460.0],
                &mut open,
                |ui| {
                    changed |= ui.checkbox(&mut self.use_colors, "확장자별로 파일 이름에 색 넣기").changed();
                    ui.label(
                        egui::RichText::new("확장자는 빈칸으로 띄어 여러 개 적습니다. 예: .xlsx .xls .csv")
                            .size(11.0)
                            .color(Color32::GRAY),
                    );
                    ui.separator();
                    for (i, (exts, col)) in groups.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            changed |= ui.color_edit_button_srgba(col).changed();
                            changed |= field(ui, egui::TextEdit::singleline(exts).desired_width(260.0)).changed();
                            ui.label(egui::RichText::new("보기.txt").color(*col));
                            if ui.small_button("빼기").clicked() {
                                del = Some(i);
                            }
                        });
                    }
                    if let Some(i) = del {
                        groups.remove(i);
                        changed = true;
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("줄 추가").clicked() {
                            groups.push((String::new(), Color32::from_rgb(0, 110, 160)));
                        }
                        if ui.button("기본값으로").clicked() {
                            let mut g: Vec<(String, Color32)> = vec![];
                            let d = default_colors();
                            let mut ks: Vec<&String> = d.keys().collect();
                            ks.sort();
                            for k in ks {
                                let c = hex(&d[k]).unwrap();
                                match g.iter_mut().find(|x| x.1 == c) {
                                    Some(x) => {
                                        x.0.push(' ');
                                        x.0.push_str(k);
                                    }
                                    None => g.push((k.clone(), c)),
                                }
                            }
                            *groups = g;
                            changed = true;
                        }
                    });
                },
            );
            if changed {
                self.ext_colors = groups
                    .iter()
                    .flat_map(|(e, c)| {
                        e.split_whitespace().map(move |x| {
                            (
                                format!(".{}", x.trim_start_matches('.').to_lowercase()),
                                format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b()),
                            )
                        })
                    })
                    .collect();
                self.colors = self
                    .ext_colors
                    .iter()
                    .filter_map(|(k, v)| Some((k.trim_start_matches('.').to_string(), hex(v)?)))
                    .collect();
            }
            if !open {
                self.color_edit = None;
            }
        }
        // 색인의 상태 (찾기 창에 보여 주고, 쓸 수 있으면 글자를 칠 때마다 색인에서 찾는다)
        let ix = self.index.clone();
        let ix_busy = self.index_busy.load(Ordering::Relaxed);
        let ix_count = self.index_count.load(Ordering::Relaxed);
        let ix_slow = self.index_slow_busy.load(Ordering::Relaxed);
        let ix_slow_count = self.index_slow_count.load(Ordering::Relaxed);
        let Some(f) = &mut self.find else { return };
        if !f.open {
            return;
        }
        let mut open = true;
        let mut start = false;
        // 찾기는 따로 떨어진 창: N-dir 창 밖으로 옮겨 둘 수 있음
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("ndir-find"),
            egui::ViewportBuilder::default()
                .with_title("N-dir 찾기")
                .with_inner_size([820.0, 480.0]),
            |ui, _class| {
                if ui
                    .ctx()
                    .input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape))
                {
                    open = false;
                }
                egui::Frame::new()
                    .inner_margin(8.0)
                    .fill(ui.visuals().panel_fill)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("이름");
                            let r = field(
                                ui,
                                egui::TextEdit::singleline(&mut f.query)
                                    .desired_width(240.0)
                                    .hint_text("예: 제안서  또는  *.pdf;*.docx"),
                            );
                            if f.focus {
                                r.request_focus();
                                f.focus = false;
                            }
                            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                start = true;
                            }
                            if f.running {
                                if ui.button("중지").clicked() {
                                    f.cancel.store(true, Ordering::Relaxed);
                                }
                            } else if ui.button("찾기").clicked() {
                                start = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.add_enabled_ui(!f.running, |ui| {
                                ui.checkbox(&mut f.here, "지금 폴더에서만");
                            });
                            ui.label(
                                egui::RichText::new(if f.here {
                                    format!("찾는 곳: {}", f.root.display())
                                } else {
                                    if f.scope.is_empty() {
                                        "찾는 곳: 디스크 전체 (네트워크 드라이브·Google Drive 포함. Windows 폴더·휴지통 같은 시스템 폴더는 건너뜀)"
                                            .to_string()
                                    } else {
                                        format!("찾는 곳: {}  (시스템 폴더는 건너뜀)", f.scope)
                                    }
                                })
                                .size(11.0)
                                .color(Color32::GRAY),
                            );
                        });
                        // 색인 상태 한 줄
                        ui.horizontal(|ui| {
                            let (text, tip) = match &ix {
                                Some(ix) => {
                                    let ago = |t: i64| {
                                        let age = (index::now() - t).max(0);
                                        if age < 90 {
                                            "방금".to_string()
                                        } else if age < 5400 {
                                            format!("{}분 전", age / 60)
                                        } else {
                                            format!("{}시간 전", age / 3600)
                                        }
                                    };
                                    let age = ago(ix.built);
                                    let slow = ix
                                        .tail_built()
                                        .map(|t| {
                                            if t == 0 {
                                                " (네트워크·Google Drive는 연결되지 않아 아직 훑지 못함)".to_string()
                                            } else {
                                                format!(" (네트워크·Google Drive는 {} 기준)", ago(t))
                                            }
                                        })
                                        .unwrap_or_default();
                                    let mut failed = String::new();
                                    if ix.failed > 0 {
                                        failed += &format!(" · 열지 못한 폴더 {}개", ix.failed);
                                    }
                                    if ix.skipped > 0 {
                                        failed += &format!(" · 읽지 못한 항목 {}개", ix.skipped);
                                    }
                                    (
                                        format!(
                                            "색인: 파일 {}개 · {age} 기준{slow}{failed}{}",
                                            ix.files(),
                                            {
                                                let mut b = String::new();
                                                if ix_busy {
                                                    b += &format!(" · 로컬 새로 만드는 중… {ix_count}개");
                                                }
                                                if ix_slow {
                                                    b += &format!(" · 네트워크·Google Drive 훑는 중… {ix_slow_count}개 (끝나면 결과에 더해집니다)");
                                                }
                                                b
                                            }
                                        ),
                                        "색인이 준비되어 있어 글자를 치는 대로 바로 찾습니다.\n초성(ㅇㅎㄱㅎㅅ → 여행계획서)과 한영 오타(dugod → 여행)도 알아봅니다.\n숨김·시스템 파일과 문서를 열 때 생기는 ~$ 임시 파일은 넣지 않습니다.\n열지 못한 폴더(권한이 없는 다른 사용자 폴더 등) 안의 파일과 읽지 못한 항목은 검색에 나오지 않을 수 있습니다.\n네트워크·Google Drive 에서 이번에 못 읽은 폴더는 전에 훑어 둔 내용을 그대로 씁니다.\n색인에 없는 폴더(색인 뒤에 새로 만든 폴더, AppData 등)에서 찾으면 그 폴더를 직접 훑습니다.",
                                    )
                                }
                                None if ix_busy => (
                                    format!("색인 만드는 중… {ix_count}개 — 끝나면 글자를 치는 대로 바로 찾습니다"),
                                    "그 전에는 [찾기]를 누르면 디스크를 직접 훑어 찾습니다 (시간이 걸립니다).",
                                ),
                                None => ("색인 없음".to_string(), "[색인 새로 만들기]를 누르면 만듭니다."),
                            };
                            ui.label(egui::RichText::new(text).size(11.0).color(Color32::from_rgb(0, 110, 70)))
                                .on_hover_text(tip);
                            if !(ix_busy && ix_slow)
                                && ui
                                    .small_button("색인 새로 만들기")
                                    .on_hover_text("디스크를 다시 훑어 색인을 새로 만듭니다 (새로 생기거나 지워진 파일 반영).\n네트워크 드라이브와 Google Drive 는 느리고 네트워크에 부담이 되어 평소에는 하루에 한 번만 다시 훑는데, 이 단추를 누르면 바로 다시 훑습니다.")
                                    .clicked()
                            {
                                acts.push(Act::IndexRebuild);
                            }
                        });
                        let mut status = if f.limit && f.total > 0 {
                            format!("파일 {}개 중 최신 {}개", f.total, f.results.len())
                        } else {
                            format!("파일 {}개 (최신순)", f.results.len())
                        };
                        if f.running {
                            status += " · 찾는 중…";
                        }
                        if f.limit && f.total == 0 {
                            status += &format!(" · 더 많이 찾았지만 최신 {}개만 보여 줍니다", f.limit_n);
                        }
                        if f.need_enter {
                            status = "이 폴더는 색인에 없습니다 (색인 뒤에 새로 만든 폴더, AppData 같은 제외 폴더 등). Enter나 [찾기]를 누르면 직접 훑어 찾습니다".to_string();
                        }
                        ui.horizontal(|ui| {
                            ui.label(status);
                            if f.limit
                                && !f.running
                                && ui
                                    .button("더 많이 보기")
                                    .on_hover_text("보여 주는 개수를 늘려 처음부터 다시 찾습니다")
                                    .clicked()
                            {
                                acts.push(Act::FindMore);
                            }
                            if f.missed > 0 {
                                ui.colored_label(Color32::from_rgb(170, 50, 0), format!("읽지 못한 항목 {}개", f.missed))
                                    .on_hover_text("폴더는 열었지만 그 안의 일부 항목을 읽지 못했습니다 (네트워크 오류·권한 등).\n이 항목들은 결과에 나오지 않을 수 있습니다.");
                            }
                            if !f.skipped.is_empty() {
                                // 디스크 전체를 찾을 때는 권한이 없는 시스템 폴더가 늘 섞여 있으므로 눈에 덜 띄게
                                ui.colored_label(
                                    if f.here {
                                        Color32::from_rgb(170, 50, 0)
                                    } else {
                                        Color32::GRAY
                                    },
                                    format!(
                                        "읽을 수 없어 건너뛴 폴더 {}{}개",
                                        f.skipped.len(),
                                        if f.skipped.len() >= 300 { "+" } else { "" }
                                    ),
                                )
                                .on_hover_text(
                                    f.skipped
                                        .iter()
                                        .take(30)
                                        .map(|p| p.to_string_lossy().into_owned())
                                        .collect::<Vec<_>>()
                                        .join("\n"),
                                );
                            }
                        });
                        ui.separator();
                        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(
                            ui,
                            ROW_H,
                            f.results.len(),
                            |ui, range| {
                                for i in range {
                                    let (p, when) = &f.results[i];
                                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                                    if resp.hovered() {
                                        ui.painter().rect_filled(r, 0.0, Color32::from_rgb(240, 247, 255));
                                    }
                                    // 이름 | 수정한 날짜 | 경로 | [이동]
                                    let name = p.file_name().unwrap_or_default().to_string_lossy();
                                    let (wn, wd, wb) = ((r.width() * 0.32).max(120.0), 112.0, 48.0);
                                    text(
                                        ui,
                                        Rect::from_min_size(r.min, vec2(wn - 6.0, ROW_H)),
                                        Pos2::new(r.min.x + 4.0, r.center().y),
                                        Align2::LEFT_CENTER,
                                        &name,
                                        Color32::from_rgb(20, 20, 20),
                                    );
                                    let date = chrono::DateTime::from_timestamp(*when, 0)
                                        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
                                        .unwrap_or_default();
                                    text(
                                        ui,
                                        Rect::from_min_size(Pos2::new(r.min.x + wn, r.min.y), vec2(wd - 6.0, ROW_H)),
                                        Pos2::new(r.min.x + wn, r.center().y),
                                        Align2::LEFT_CENTER,
                                        &date,
                                        Color32::from_rgb(70, 70, 70),
                                    );
                                    text(
                                        ui,
                                        Rect::from_min_max(
                                            Pos2::new(r.min.x + wn + wd, r.min.y),
                                            Pos2::new(r.max.x - wb - 6.0, r.max.y),
                                        ),
                                        Pos2::new(r.min.x + wn + wd, r.center().y),
                                        Align2::LEFT_CENTER,
                                        &p.parent().map(|q| q.to_string_lossy().into_owned()).unwrap_or_default(),
                                        Color32::GRAY,
                                    );
                                    // [이동]: 활성 창이 그 파일이 있는 폴더로 가서 그 파일을 선택
                                    let br = Rect::from_min_max(
                                        Pos2::new(r.max.x - wb, r.min.y + 1.0),
                                        Pos2::new(r.max.x - 2.0, r.max.y - 1.0),
                                    );
                                    let b = ui
                                        .interact(br, ui.scope_id().with(("findgo", i)), Sense::click())
                                        .on_hover_text("활성 창에서 이 파일이 있는 폴더로 이동");
                                    ui.painter().rect_filled(
                                        br,
                                        3.0,
                                        if b.hovered() {
                                            Color32::from_rgb(204, 228, 247)
                                        } else {
                                            Color32::from_rgb(232, 236, 240)
                                        },
                                    );
                                    ui.painter().rect_stroke(
                                        br,
                                        3.0,
                                        Stroke::new(1.0, Color32::from_rgb(170, 180, 190)),
                                        StrokeKind::Inside,
                                    );
                                    text(
                                        ui,
                                        br,
                                        br.center(),
                                        Align2::CENTER_CENTER,
                                        "이동",
                                        Color32::from_rgb(30, 30, 30),
                                    );
                                    if b.clicked()
                                        || resp
                                            .on_hover_text("두 번 누르면 그 폴더로 이동해 이 파일을 선택")
                                            .double_clicked()
                                    {
                                        acts.push(Act::Reveal(p.clone()));
                                    }
                                }
                            },
                        );
                    });
            },
        );
        f.open = open;
        if !open {
            f.cancel.store(true, Ordering::Relaxed);
        }
        if start {
            f.limit_n = FIND_LIMIT;
        }
        if std::mem::take(&mut f.again) {
            start = true;
        }
        // 검색어(또는 찾는 곳)가 바뀌면 잠깐 기다렸다가 색인에서 찾는다 — [찾기]를 누르지 않아도 됨
        let key = (f.query.clone(), f.here, f.root.clone());
        if key != f.last_key {
            f.last_key = key;
            f.typed = Some(std::time::Instant::now());
        }
        // 색인을 쓸 수 있는가: 디스크 전체를 찾거나, 찾는 폴더가 색인에 실제로 들어 있을 때.
        // (색인을 만든 뒤에 생긴 폴더나 색인이 건너뛰는 폴더(AppData 등)는 색인에 없다 → 디스크를 직접 훑는다)
        // 폴더를 색인에서 찾아보는 일은 조금 걸리므로 찾을 때만 따진다
        let due = f.typed.is_some_and(|t| t.elapsed().as_secs_f32() >= 0.09);
        let ix_ready = ix.is_some();
        let usable = if start || due {
            ix.filter(|ix| !f.here || ix.has_dir(&f.root))
        } else {
            None
        };
        let mut auto = false;
        if f.typed.is_some() {
            const WAIT: f32 = 0.09;
            if due {
                f.typed = None;
                auto = usable.is_some();
                // 색인은 있는데 찾는 폴더가 색인에 없으면 글자를 칠 때마다 디스크를 훑지는 않는다.
                // 이전 검색어의 결과가 남아 헷갈리지 않게 비우고, Enter·[찾기]로 직접 훑으라고 안내한다
                if !auto && !start && ix_ready && f.here && !f.query.trim().is_empty() {
                    f.cancel.store(true, Ordering::Relaxed);
                    f.results.clear();
                    f.skipped.clear();
                    f.missed = 0;
                    (f.limit, f.total, f.running) = (false, 0, false);
                    f.need_enter = true;
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f32(WAIT));
            }
        }
        // 색인을 만드는 중이면 진행 숫자가 보이게 가끔 다시 그림
        if ix_busy || ix_slow {
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        }
        if start || auto || f.query.trim().is_empty() {
            f.need_enter = false;
        }
        if (start || auto) && f.query.trim().is_empty() {
            f.cancel.store(true, Ordering::Relaxed);
            f.results.clear();
            f.skipped.clear();
            f.missed = 0;
            (f.limit, f.total, f.running) = (false, 0, false);
        } else if (start || auto) && usable.is_some() || start {
            f.cancel.store(true, Ordering::Relaxed);
            f.cancel = Arc::new(AtomicBool::new(false));
            f.results.clear();
            f.skipped.clear();
            f.missed = 0;
            (f.limit, f.total, f.running) = (false, 0, true);
            let (tx, rx) = channel();
            f.rx = Some(rx);
            let (q, cancel, c2, lim) = (f.query.clone(), f.cancel.clone(), ctx.clone(), f.limit_n);
            match usable {
                // 색인에서: 바로 끝난다
                Some(ix) => {
                    f.scope = if f.here {
                        String::new()
                    } else {
                        ix.roots
                            .iter()
                            .map(|r| r.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    };
                    let scope = f.here.then(|| f.root.clone());
                    std::thread::spawn(move || {
                        let (hits, total) = ix.search(&q, scope.as_deref(), lim, &cancel);
                        if !cancel.load(Ordering::Relaxed) {
                            let paths: Vec<PathBuf> = hits.iter().map(|h| h.0.clone()).collect();
                            let _ = tx.send(extra::FindMsg::Hits(hits));
                            let _ = tx.send(extra::FindMsg::Total(total));
                            c2.request_repaint();
                            // 결과를 먼저 보여 주고, 그사이 지워진 파일이 있는지 확인해서 뺀다
                            // (드라이브가 연결되어 있지 않으면 그 드라이브의 결과는 확인하지 않고 둔다 — 확인이 오래 걸리므로)
                            let mut alive: std::collections::HashMap<PathBuf, bool> = Default::default();
                            let mut gone = vec![];
                            for p in paths {
                                if cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                let root = ix.root_of(&p);
                                let up = *alive.entry(root.clone()).or_insert_with(|| root.exists());
                                if up && std::fs::symlink_metadata(&p).is_err() {
                                    gone.push(p);
                                }
                            }
                            if !gone.is_empty() && !cancel.load(Ordering::Relaxed) {
                                let _ = tx.send(extra::FindMsg::Gone(gone));
                            }
                        }
                        let _ = tx.send(extra::FindMsg::Done);
                        c2.request_repaint();
                    });
                }
                // 색인이 없거나 색인에 없는 곳: 디스크를 직접 훑는다
                None => {
                    let roots: Vec<PathBuf> = if f.here {
                        vec![f.root.clone()]
                    } else {
                        crate::tasks::all_drives()
                    };
                    f.scope = if f.here {
                        String::new()
                    } else {
                        roots
                            .iter()
                            .map(|r| r.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    };
                    let whole = !f.here;
                    std::thread::spawn(move || extra::find(roots, q, cancel, whole, tx, move || c2.request_repaint()));
                }
            }
        }
    }
}
