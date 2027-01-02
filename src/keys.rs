//! 단축키: 눌린 키를 동작(Act)으로 바꿈, 단축키 목록(F1 창에 표시)
use super::*;

impl App {
    pub(crate) fn keys(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        #[cfg(windows)]
        {
            let down = ctx.input(|i| i.focused) && win::ctrl_v_down();
            if down && !self.v_down && !ctx.memory(|m| m.focused().is_some()) {
                acts.push(Act::Paste);
            }
            self.v_down = down;
        }
        let a = self.active;
        let pane_at = self.pane_at.clone();
        for (shift, ctrl) in std::mem::take(&mut self.tabs_in) {
            let d = if shift { -1 } else { 1 };
            if ctrl {
                acts.push(Act::NextTab(d));
            } else if self.rename.is_none() {
                ctx.memory_mut(|m| {
                    if let Some(id) = m.focused() {
                        m.surrender_focus(id);
                    }
                });
                acts.push(Act::NextPane(d));
            }
        }
        // 이름을 바꾸는 중의 위·아래: 옆 파일의 이름으로. 입력 칸이 이번에 들어온 글자(한글 입력기가 마저 넘긴 글자 등)까지
        // 다 받은 뒤에 저장하도록, 동작은 화면을 다 그린 다음에 실행된다
        acts.extend(std::mem::take(&mut self.steps_in).into_iter().map(Act::RenameStep));
        let typing = ctx.memory(|m| m.focused().is_some());
        let typing = typing || egui::Popup::is_any_open(ctx);
        if !typing && ctx.input(|i| i.key_pressed(Key::Escape) && i.viewport().fullscreen == Some(true)) {
            acts.push(Act::Fullscreen);
        }
        for (k, c) in [
            (Key::F, 'F'),
            (Key::E, 'E'),
            (Key::L, 'L'),
            (Key::A, 'A'),
            (Key::V, 'V'),
            (Key::Q, 'Q'),
            (Key::X, 'X'),
            (Key::G, 'G'),
            (Key::H, 'H'),
        ] {
            if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, k)) {
                self.alt_menu = Some(c);
            }
        }
        ctx.input_mut(|i| {
            let ctrl = Modifiers::COMMAND;
            let cs = Modifiers::COMMAND | Modifiers::SHIFT;
            if i.consume_key(cs, Key::T) {
                if !typing {
                    acts.push(Act::NewTabAt);
                }
            }
            if i.consume_key(ctrl, Key::T) {
                acts.push(Act::NewTab(a));
            }
            if i.consume_key(ctrl, Key::W) {
                acts.push(Act::CloseTab(a, usize::MAX));
            }
            // 글자를 쓰는 중이면 그 칸의 되돌리기에 맡긴다
            if !typing {
                // 다시 하기가 없으므로, 길게 눌러도 한 번만 되돌린다
                i.events
                    .retain(|e| !matches!(e, egui::Event::Key { key: Key::Z, repeat: true, modifiers, .. } if modifiers.command));
                if i.consume_key(ctrl, Key::Z) {
                    acts.push(Act::Undo);
                }
            }
            for (k, n) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 3), (Key::Num4, 5)] {
                if i.consume_key(ctrl, k) {
                    acts.push(Act::Preset(n));
                }
            }
            if i.consume_key(Modifiers::ALT, Key::ArrowLeft) {
                acts.push(Act::Back(a));
            }
            // 마우스 옆 단추: 뒤로·앞으로. 마우스가 올라가 있는 창에 적용 (창 밖이면 활성 창)
            let under = i
                .pointer
                .latest_pos()
                .and_then(|q| pane_at.iter().find(|(r, _)| r.contains(q)).map(|x| x.1))
                .unwrap_or(a);
            if i.pointer.button_pressed(egui::PointerButton::Extra1) {
                acts.push(Act::Back(under));
            }
            if i.pointer.button_pressed(egui::PointerButton::Extra2) {
                acts.push(Act::Fwd(under));
            }
            if i.consume_key(Modifiers::ALT, Key::ArrowRight) {
                acts.push(Act::Fwd(a));
            }
            if i.consume_key(Modifiers::ALT, Key::ArrowUp) {
                acts.push(Act::Up(a));
            }
            if i.consume_key(Modifiers::NONE, Key::F5) {
                acts.push(Act::Reload(a));
            }
            if !typing && i.consume_key(Modifiers::NONE, Key::Backspace) {
                acts.push(Act::Up(a));
            }
            if i.consume_key(cs, Key::N) || i.consume_key(ctrl, Key::N) {
                acts.push(Act::NewFolder);
            }
            if i.consume_key(cs, Key::A) {
                acts.push(Act::InvertSel);
            }
            if i.consume_key(cs, Key::W) {
                acts.push(Act::ClosePane(a));
            }
            if i.consume_key(cs, Key::ArrowRight) {
                acts.push(Act::Split(a, true));
            }
            if i.consume_key(cs, Key::ArrowDown) {
                acts.push(Act::Split(a, false));
            }
            if i.consume_key(ctrl, Key::K) {
                acts.push(Act::DupTab(a, usize::MAX));
            }
            if i.consume_key(ctrl, Key::F5) {
                acts.push(Act::ReloadAll);
            }
            if i.consume_key(Modifiers::ALT, Key::K) {
                acts.push(Act::SendTo(false));
            }
            if i.consume_key(Modifiers::ALT, Key::M) {
                acts.push(Act::SendTo(true));
            }
            if i.consume_key(Modifiers::ALT, Key::F11) {
                acts.push(Act::Run(4));
            }
            if i.consume_key(cs, Key::C) {
                acts.push(Act::CopyPath);
            }
            if i.consume_key(ctrl, Key::F9) {
                acts.push(Act::FolderSizes);
            }
            if i.consume_key(ctrl, Key::E) || i.consume_key(Modifiers::NONE, Key::F9) {
                acts.push(Act::ToggleTree);
            }
            if i.consume_key(ctrl, Key::L) || i.consume_key(Modifiers::ALT, Key::D) || i.consume_key(Modifiers::ALT, Key::S) {
                acts.push(Act::Focus(1));
            }
            if i.consume_key(Modifiers::NONE, Key::F4) {
                acts.push(Act::Focus(4));
            }
            if i.consume_key(ctrl, Key::M) {
                acts.push(Act::FilterToggle);
            }
            if i.consume_key(ctrl, Key::B) {
                acts.push(Act::Focus(5));
            }
            if i.consume_key(Modifiers::NONE, Key::F8) {
                acts.push(Act::Focus(3));
            }
            if i.consume_key(ctrl, Key::F) {
                acts.push(Act::Focus(2));
            }
            if i.consume_key(ctrl, Key::D) {
                acts.push(Act::FavAdd);
            }
            if i.consume_key(ctrl, Key::Q) {
                acts.push(Act::Focus(3));
            }
            if i.consume_key(Modifiers::ALT, Key::P) {
                acts.push(Act::TogglePreview);
            }
            if i.consume_key(Modifiers::NONE, Key::F3) {
                acts.push(Act::FindOpen);
            }
            if i.consume_key(Modifiers::NONE, Key::F1) {
                acts.push(Act::Help);
            }
            if i.consume_key(Modifiers::NONE, Key::F11) {
                acts.push(Act::Fullscreen);
            }
            if i.consume_key(ctrl, Key::Plus) || i.consume_key(ctrl, Key::Equals) {
                acts.push(Act::Zoom(1));
            }
            if i.consume_key(ctrl, Key::Minus) {
                acts.push(Act::Zoom(-1));
            }
            if i.consume_key(ctrl, Key::Num0) {
                acts.push(Act::Zoom(0));
            }
            if !typing {
                if i.consume_key(ctrl, Key::Enter) {
                    acts.push(Act::OpenOutside);
                }
                if i.consume_key(Modifiers::SHIFT, Key::Enter) {
                    acts.push(Act::NewTabAt);
                }
                for (k, n) in [
                    (Key::ArrowUp, 0u8),
                    (Key::ArrowDown, 1),
                    (Key::Home, 2),
                    (Key::End, 3),
                    (Key::PageUp, 4),
                    (Key::PageDown, 5),
                ] {
                    if i.consume_key(Modifiers::SHIFT, k) {
                        acts.push(Act::Move(n, true));
                    }
                    if i.consume_key(Modifiers::NONE, k) {
                        acts.push(Act::Move(n, false));
                    }
                }
            }
            if !typing {
                if i.consume_key(ctrl, Key::A) {
                    acts.push(Act::SelectAll);
                }
                if i.consume_key(Modifiers::SHIFT, Key::Delete) {
                    acts.push(Act::AskPurge);
                }
                if i.consume_key(Modifiers::NONE, Key::Delete) {
                    acts.push(Act::Delete);
                }
                if i.consume_key(Modifiers::NONE, Key::F2) {
                    acts.push(Act::StartRename);
                }
                if i.consume_key(Modifiers::ALT, Key::Enter) {
                    acts.push(Act::Props);
                }
                if i.consume_key(Modifiers::NONE, Key::Enter) {
                    acts.push(Act::OpenSel);
                }
                // 목록에서 글자를 치면 그 글자로 시작하는 파일로 간다. 한/영 상태에 따라 글자(Text)나 입력기(Ime)로 온다
                if !i.modifiers.alt && !i.modifiers.command && !i.modifiers.ctrl && self.alt_menu.is_none() {
                    for e in &i.events {
                        if let egui::Event::Text(s) | egui::Event::Ime(egui::ImeEvent::Commit(s)) = e {
                            acts.push(Act::Tool(ToolAct::Type(s.clone())));
                        }
                    }
                }
                // 복사·잘라내기·붙여넣기는 운영체제가 따로 이벤트로 알려 준다
                let mut ev = vec![];
                i.events.retain(|e| match e {
                    egui::Event::Copy => {
                        ev.push(Act::Copy(false));
                        false
                    }
                    egui::Event::Cut => {
                        ev.push(if i.modifiers.shift && !i.modifiers.command {
                            Act::AskPurge
                        } else {
                            Act::Copy(true)
                        });
                        false
                    }
                    egui::Event::Paste(_) | egui::Event::PasteImage(_) => {
                        if cfg!(not(windows)) {
                            ev.push(Act::Paste);
                        }
                        false
                    }
                    _ => true,
                });
                acts.extend(ev);
            }
        });
    }
}

/// 이름을 바꾸는 중의 입력을 (이번 화면에 줄 것, 다음 화면으로 미룰 것)으로 나눈다.
/// 느린 폴더에서는 이름을 바꾸는 동안 화면이 멈춰 방향키와 그 뒤에 친 글자가 한꺼번에 들어온다. 그대로 주면 글자가 앞 파일의 이름에 붙으므로,
/// 입력 칸을 옮기거나 닫는 키 뒤에 친 것과 새 입력 칸이 뜨기 전(opening)에 친 것은 미룬다.
/// 그 키 바로 뒤에 오는 한글 입력기의 마무리(Commit, 빈 Preedit)는 앞 파일에 친 글자이므로 미루지 않는다
pub(crate) fn split_rename_keys(all: Vec<egui::Event>, opening: bool) -> (Vec<egui::Event>, Vec<egui::Event>) {
    use egui::{Event, ImeEvent};
    let (mut now, mut later) = (vec![], vec![]);
    let mut hold = opening;
    for e in all {
        let step = matches!(&e, Event::Key { key: Key::ArrowUp | Key::ArrowDown, modifiers, .. } if !modifiers.any());
        let typed = match &e {
            Event::Key { pressed, .. } => *pressed && !step,
            Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) => true,
            Event::Ime(ImeEvent::Preedit { text, .. }) => !text.is_empty(),
            _ => false,
        };
        // 하나라도 미뤘으면 뒤따르는 입력도 모두 미뤄 차례를 지킨다
        let input = matches!(
            e,
            Event::Key { .. } | Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_) | Event::Ime(_)
        );
        if hold && (typed || (input && !later.is_empty())) {
            later.push(e);
            continue;
        }
        hold |= step
            || matches!(&e, Event::Key { key: Key::Enter | Key::Escape | Key::Tab, pressed: true, modifiers, .. } if !modifiers.alt);
        now.push(e);
    }
    (now, later)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, ImeEvent};

    fn key(key: Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Default::default(),
        }
    }
    fn text(s: &str) -> Event {
        Event::Text(s.into())
    }
    fn commit(s: &str) -> Event {
        Event::Ime(ImeEvent::Commit(s.into()))
    }
    fn preedit(s: &str) -> Event {
        Event::Ime(ImeEvent::Preedit {
            text: s.into(),
            active_range_chars: None,
        })
    }

    #[test]
    fn rename_keys_wait_for_next_field() {
        let down = || key(Key::ArrowDown, true);
        // 방향키 뒤에 친 글자와 그 뒤의 방향키는 차례대로 다음 화면에
        let all = vec![text("1"), down(), text("2"), down(), text("3"), key(Key::Enter, true)];
        let (now, later) = split_rename_keys(all, false);
        assert_eq!(now, [text("1"), down()]);
        let (now, later) = split_rename_keys(later, true); // 입력 칸이 뜨는 화면에는 아무것도 주지 않음
        assert!(now.is_empty());
        let (now, later) = split_rename_keys(later, false);
        assert_eq!(now, [text("2"), down()]);
        assert_eq!(later, [text("3"), key(Key::Enter, true)]);
        // 방향키만 이어 누르면 미루지 않음
        let all = vec![down(), key(Key::ArrowDown, false), down()];
        assert_eq!(split_rename_keys(all.clone(), true), (all, vec![]));
        // 한글: 마무리 글자는 앞 파일에, 새로 조합하는 글자부터는 다음 파일에
        let all = vec![down(), preedit(""), commit("가"), preedit("ㄴ"), commit("나")];
        let (now, later) = split_rename_keys(all, false);
        assert_eq!(now, [down(), preedit(""), commit("가")]);
        assert_eq!(later, [preedit("ㄴ"), commit("나")]);
    }
}
