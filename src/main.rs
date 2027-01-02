#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod actions;
mod dialogs;
mod diff;
mod drives;
mod dups;
mod extra;
mod frame;
mod fsx;
mod index;
mod keys;
mod lag;
mod layout;
mod ops;
mod pane;
mod panels;
mod pick;
mod setup;
mod state;
mod sys;
mod tasks;
mod tools;
mod update;
mod usage;
mod walk;
mod widgets;
#[cfg(windows)]
mod win;
mod zips;
mod zone;

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Key, Layout, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, UiBuilder, vec2,
};
use fsx::{Entry, Sort};
use keys::*;
use layout::{Div, Node, PaneId, R};
use pane::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use tools::ToolAct;
use widgets::*;

/// 쓰는 오픈소스 전체의 라이선스 종류와 고지 원문 (정보 → 오픈소스 라이선스 에서 열어 볼 수 있음). cargo metadata 로 만든 파일
const NOTICES: &str = include_str!("notices.txt");
/// 버전은 Cargo.toml 한 곳에서만 정함 (화면·설치 창·릴리스 이름이 모두 이 값을 씀)
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");
const CONTACT: &str = "ndir.supply@gmail.com";
const GREEN: Color32 = Color32::from_rgb(0, 145, 120);
const PALE: Color32 = Color32::from_rgb(190, 228, 219);
const ORANGE: Color32 = Color32::from_rgb(240, 140, 0);
const HEAD: Color32 = Color32::from_rgb(214, 220, 227);
const LINE: Color32 = Color32::from_rgb(169, 179, 190);
const SEL: Color32 = Color32::from_rgb(204, 232, 255);
const COLW: [f32; 3] = [122.0, 124.0, 72.0]; // 수정한 날짜, 유형, 크기 열의 기본 너비
const NAMEW: f32 = 130.0; // 이름 열의 최소 너비 기본값 (자리가 남으면 이름 열이 남은 자리를 다 쓴다. 끌어서 더 줄일 수 있음)
const ROW_H: f32 = 18.0;
const FONT: f32 = 12.0;

struct Tab {
    id: u64,
    path: PathBuf,
    entries: Vec<Entry>,
    shown: Vec<usize>,
    sort: Sort,
    sel: BTreeSet<PathBuf>,
    anchor: Option<usize>,
    hist: Vec<PathBuf>,
    hpos: usize,
    seq: u64,
    pending: Option<(PathBuf, bool)>, // 읽는 중인 폴더, 방문 기록에 남길지
    loaded: bool,
    cursor: Option<usize>, // 키보드로 움직이는 현재 줄
    to_top: bool,          // 다른 폴더로 옮겼으니 다음에 그릴 때 스크롤을 맨 위·맨 왼쪽으로
    want: Option<usize>,   // 화면에 보이게 스크롤할 줄
    scroll_off: f32,
    scroll_x: f32, // 좌우 스크롤 위치 (열이 창보다 넓을 때)
    view_h: f32,
    dsized: BTreeSet<PathBuf>,     // 크기를 계산해 둔 폴더
    follow: Option<PathBuf>, // 폴더를 다시 읽은 뒤, 아직 선택돼 있으면 지금 줄을 이 항목의 새 자리로 (이름을 바꾸면 차례가 바뀌므로)
    select_after: Option<PathBuf>, // 폴더를 다 읽은 뒤 선택할 항목(찾기 결과로 이동)
    unread: usize,                 // 읽지 못해 목록에서 빠진 항목 수
    /// 실제 디스크의 폴더인가(내 PC·ZIP 안이 아님). 폴더를 읽을 때 한 번 확인해 적어 둠 — 화면을 그릴 때마다 디스크에 묻지 않기 위해
    real: bool,
}
impl Tab {
    fn new(id: u64, path: PathBuf, sort: Sort) -> Self {
        Tab {
            unread: 0,
            real: false,
            id,
            hist: vec![path.clone()],
            path,
            entries: vec![],
            shown: vec![],
            sort,
            sel: BTreeSet::new(),
            anchor: None,
            hpos: 0,
            seq: 0,
            pending: None,
            loaded: false,
            cursor: None,
            to_top: false,
            want: None,
            scroll_off: 0.0,
            scroll_x: 0.0,
            view_h: 200.0,
            dsized: BTreeSet::new(),
            select_after: None,
            follow: None,
        }
    }
    fn name(&self) -> String {
        self.path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }
    /// k 번째 항목의 이름이 to 로 바뀌었음을 목록에 바로 반영 (다시 읽거나 정렬하지 않음)
    fn renamed(&mut self, k: usize, to: PathBuf) {
        let e = &mut self.entries[k];
        if self.dsized.remove(&e.path) {
            self.dsized.insert(to.clone());
        }
        e.name = to.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !e.dir {
            e.ext = to.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        }
        e.path = to;
    }
    fn refresh(&mut self, filter: &str, vo: Vo) {
        fsx::sort(&mut self.entries, self.sort);
        self.shown = (0..self.entries.len())
            .filter(|&i| {
                let e = &self.entries[i];
                (vo.hidden || !e.hidden)
                    && !(vo.hide_temp && !e.dir && fsx::is_temp(&e.name))
                    && ((vo.keep_dirs && e.dir) || fsx::matches(&e.name, filter))
            })
            .collect();
    }
}

/// 목록에 무엇을 보일지 (모든 창 공통)
#[derive(Clone, Copy)]
struct Vo {
    hidden: bool,
    keep_dirs: bool,
    hide_temp: bool,
}

struct Pane {
    view: u8,
    tree: bool,
    tree_rect: Option<Rect>,
    colw: [f32; 3],
    namew: f32,
    tabs: Vec<Tab>,
    cur: usize,
    closed: Vec<(PathBuf, Sort)>,
    filter: String,
    addr: String,
    addr_edit: bool,
    err: Option<(PathBuf, String)>,
}
impl Pane {
    fn tab(&mut self) -> &mut Tab {
        let i = self.cur.min(self.tabs.len() - 1);
        &mut self.tabs[i]
    }
}

struct Clip {
    paths: Vec<PathBuf>,
    cut: bool,
    seq: u64,
}
struct OpDone {
    cut: Option<u64>,
    what: &'static str,
    dest: Option<PathBuf>,
    out: ops::Outcome,
}
/// ZIP 안의 파일을 풀어 여는 일의 이름 (끝나면 알림 없이 열기만 한다)
const OPEN_ZIPPED: &str = "ZIP 안의 파일 열기";
/// 이동을 되돌리는 일의 이름
const UNDO_MOVE: &str = "되돌리기";
/// 파일 작업이 끝난 뒤 [되돌리기] 단추를 보이는 시간(초)
const UNDO_SHOW: u64 = 30;
/// Ctrl+Z 로 되돌릴 것. 창 배치와 파일 작업을 한 줄로 세워, 나중에 한 것부터 되돌린다
enum Undo {
    Layout(Node, Vec<PaneId>, PaneId),
    Files(FileUndo),
}
struct FileUndo {
    what: &'static str,
    /// 원래 경로, 지금 경로. 되돌릴 수 없는 작업(복사·삭제 등)은 비어 있다:
    /// 그것을 되돌리려고 누른 Ctrl+Z 가 그보다 전에 한 이동을 말없이 되돌리지 않게 자리만 차지한다
    pairs: Vec<(PathBuf, PathBuf)>,
    /// 이름 바꾸기인가 (아니면 이동)
    rename: bool,
    /// 기존 파일을 바꾸거나 폴더가 합쳐져 되돌릴 수 없는 항목의 수
    skipped: usize,
    /// 되돌리려다 실패하고 남은 것인가. 단추로는 다시 할 수 있지만 Ctrl+Z 는 건너뛴다:
    /// 같은 실패만 되풀이해 그 전에 한 일로 못 가지 않게
    tried: bool,
}
struct Notice {
    text: String,
    bad: bool,
    retry: Option<(Vec<PathBuf>, PathBuf, bool)>,
}
pub struct Rename {
    path: PathBuf,
    text: String,
    focus: bool, // 다음에 그릴 때 초점을 줌 (입력 칸이 뜨면 거짓이 됨)
    tab: u64,    // 이름을 바꾸기 시작한 탭. 다른 탭으로 옮기면 고친 이름을 저장하고 끝낸다
}
/// 파일마다 다른 아이콘의 보관 이름 앞에 붙임 (종류별 아이콘과 가르기 위해)
const OWN: &str = "own|";
/// 읽는 중인 아이콘 하나
struct Reading {
    key: String,
    lane: (String, bool),
    since: std::time::Instant,
    age: u64, // 시작할 때의 새로 고침 번호
}
/// 아이콘을 읽을 때 서는 줄: 드라이브(또는 네트워크 공유 폴더)와 바로 가기인지.
/// 바로 가기는 내 디스크에 있어도 끊긴 네트워크를 가리키면 답이 늦으므로 실행 파일 같은 것과 줄을 나눈다
fn lane(e: &Entry) -> (String, bool) {
    let n = if cfg!(windows) { 1 } else { 2 }; // Windows 는 첫 칸이 C: 나 \\서버\공유. 그 밖에는 / 다음 칸까지
    let root: PathBuf = e.path.components().take(n).collect();
    (root.to_string_lossy().to_lowercase(), matches!(e.ext.as_str(), "lnk" | "url"))
}
/// 그림 하나: 가로, 세로, RGBA
type Rgba = (usize, usize, Vec<u8>);
#[cfg(windows)]
fn own_icon(p: &Path, large: bool) -> Option<Rgba> {
    win::own_icon(p, large)
}
/// 파일 아이콘 보관함. 폴더·확장자별로 한 번만 가져오고, 실행 파일·바로가기처럼 파일마다 다른 것은 경로별로 가져옴
#[derive(Default)]
pub struct Icons {
    map: HashMap<String, Option<egui::TextureHandle>>,
    budget: usize,
    thumbs: HashMap<PathBuf, Option<egui::TextureHandle>>,
    busy: usize,
    /// 파일마다 다른 아이콘을 읽는 함수. 파일을 직접 열어 느릴 수 있어 다른 스레드에서 부른다. None 이면 종류별 아이콘만 쓴다
    read: Option<fn(&Path, bool) -> Option<Rgba>>,
    reading: Vec<Reading>,
    age: u64, // 새로 고칠 때마다 하나씩 는다. 그 전에 시작한 읽기의 결과는 버린다
    own: Option<(Sender<(String, Option<Rgba>)>, Receiver<(String, Option<Rgba>)>)>,
    chan: Option<(
        Sender<(PathBuf, Option<(usize, usize, Vec<u8>)>)>,
        Receiver<(PathBuf, Option<(usize, usize, Vec<u8>)>)>,
    )>,
}
impl Icons {
    fn new() -> Self {
        Self {
            #[cfg(windows)]
            read: Some(own_icon),
            ..Self::default()
        }
    }
    /// 큰 아이콘 보기용: 그림 파일은 작은 미리보기 그림(다른 스레드에서 만듦), 그 밖에는 큰 아이콘
    fn tile(&mut self, ctx: &egui::Context, e: &Entry) -> Option<egui::TextureId> {
        let (tx, rx) = self.chan.get_or_insert_with(channel);
        while let Ok((p, r)) = rx.try_recv() {
            self.busy = self.busy.saturating_sub(1);
            let t = r.map(|(w, h, px)| {
                ctx.load_texture(
                    format!("thumb:{}", p.display()),
                    egui::ColorImage::from_rgba_unmultiplied([w, h], &px),
                    egui::TextureOptions::LINEAR,
                )
            });
            self.thumbs.insert(p, t);
        }
        if !e.dir && PV_IMG.contains(&e.ext.as_str()) && e.size <= 40 * 1024 * 1024 {
            match self.thumbs.get(&e.path) {
                Some(Some(t)) => return Some(t.id()),
                Some(None) => {}
                None if self.busy < 3 => {
                    if self.thumbs.len() > 800 {
                        self.thumbs.clear();
                    }
                    self.thumbs.insert(e.path.clone(), None);
                    self.busy += 1;
                    let (tx, p, c2) = (tx.clone(), e.path.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        let r = open_image(&p).ok().map(|im| {
                            let r = im.thumbnail(160, 120).to_rgba8();
                            (r.width() as usize, r.height() as usize, r.into_raw())
                        });
                        let _ = tx.send((p, r));
                        c2.request_repaint();
                    });
                }
                None => ctx.request_repaint(),
            }
        }
        self.pick(ctx, e, true)
    }
    fn get(&mut self, ctx: &egui::Context, e: &Entry) -> Option<egui::TextureId> {
        self.pick(ctx, e, false)
    }
    fn pick(&mut self, ctx: &egui::Context, e: &Entry, large: bool) -> Option<egui::TextureId> {
        let own = matches!(e.ext.as_str(), "exe" | "lnk" | "ico" | "url" | "msi" | "scr" | "cpl")
            || (e.dir && e.path.parent().is_none());
        if own && let Some(id) = self.pick_own(ctx, e, large) {
            return Some(id);
        }
        let key = format!(
            "{}{}",
            if large { "L|" } else { "" },
            if e.dir { "<dir>".to_string() } else { format!(".{}", e.ext) }
        );
        if let Some(t) = self.map.get(&key) {
            return t.as_ref().map(|t| t.id());
        }
        if self.budget == 0 {
            ctx.request_repaint();
            return None;
        } // 한 화면에 몇 개씩만 가져와 멈춤을 막음
        self.budget -= 1;
        self.trim();
        let t = load_icon(ctx, &key, e, large);
        let id = t.as_ref().map(|t| t.id());
        self.map.insert(key, t);
        id
    }
    /// 실행 파일·바로가기처럼 파일마다 다른 아이콘. 아직 읽는 중이거나 읽지 못했으면 None (그동안 종류별 아이콘을 보여 준다).
    /// 크기나 수정 시각이 바뀌면 다시 읽는다: 복사 중이라 읽지 못한 파일도 다 써지면 제 아이콘이 나온다
    fn pick_own(&mut self, ctx: &egui::Context, e: &Entry, large: bool) -> Option<egui::TextureId> {
        let read = self.read?;
        while let Some((key, r)) = self.own.as_ref().and_then(|c| c.1.try_recv().ok()) {
            let i = self.reading.iter().position(|r| r.key == key);
            if i.is_none_or(|i| self.reading.swap_remove(i).age != self.age) {
                continue; // 새로 고치기 전에 읽은 것. 아래에서 다시 읽는다
            }
            let t = r.map(|(w, h, px)| {
                let im = egui::ColorImage::from_rgba_unmultiplied([w, h], &px);
                ctx.load_texture(&key, im, egui::TextureOptions::LINEAR)
            });
            self.map.insert(key, t);
        }
        let key = format!(
            "{OWN}{}|{:?}|{}|{}",
            if large { "L" } else { "" },
            e.mtime,
            e.size,
            e.path.display()
        );
        if let Some(t) = self.map.get(&key) {
            return t.as_ref().map(|t| t.id());
        }
        // 쓰는 중인 USB 는 건드리지 않는다. 작업이 끝나면 화면을 다시 그리므로 그때 읽는다
        if self.reading.iter().any(|r| r.key == key) || (drives::busy() && drives::polled(&e.path)) {
            return None; // 읽던 것이 끝나면 그 스레드가 화면을 다시 그리게 한다
        }
        // 줄마다 한 번에 3개씩. 5초 넘게 답이 없는 것은 빼고 세되, 한 줄에 12개까지만 둔다.
        // 줄이 드라이브마다 따로라서 끊긴 네트워크 드라이브의 줄이 꽉 차도 다른 드라이브의 아이콘은 나온다.
        // 여러 드라이브가 함께 끊겨 모두 24개가 되면, 그때부터는 읽는 것이 하나도 없는 줄만 하나씩 읽는다.
        // 그래서 스레드는 많아야 24개에 줄마다 하나를 더한 만큼이고, 멀쩡한 드라이브는 그때도 차례를 기다리지 않는다
        let lane = lane(e);
        let (mut live, mut all) = (0, 0);
        for r in self.reading.iter().filter(|r| r.lane == lane) {
            all += 1;
            live += usize::from(r.since.elapsed().as_secs() < 5);
        }
        if live >= 3 || all >= 12 || (all > 0 && self.reading.len() >= 24) {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
            return None;
        }
        self.trim();
        self.map.insert(key.clone(), None);
        self.reading.push(Reading {
            key: key.clone(),
            lane,
            since: std::time::Instant::now(),
            age: self.age,
        });
        let (tx, p, c2) = (self.own.get_or_insert_with(channel).0.clone(), e.path.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send((key, read(&p, large)));
            c2.request_repaint();
        });
        None
    }
    /// 새로 고침: 크기와 수정 시각이 똑같은 파일로 바뀌었어도 다시 읽게 한다
    fn forget_own(&mut self) {
        self.age += 1;
        self.map.retain(|k, _| !k.starts_with(OWN));
    }
    fn trim(&mut self) {
        if self.map.len() > 4000 {
            self.map.clear();
        }
    }
}
/// 폴더·확장자별 아이콘. 파일을 열어 보지 않는다
#[cfg(windows)]
fn load_icon(ctx: &egui::Context, key: &str, e: &Entry, large: bool) -> Option<egui::TextureHandle> {
    let target = if e.dir {
        PathBuf::from("folder")
    } else {
        PathBuf::from(format!("x.{}", e.ext))
    };
    let (w, h, px) = win::icon_rgba(&target, true, e.dir, large)?;
    Some(ctx.load_texture(
        key,
        egui::ColorImage::from_rgba_unmultiplied([w, h], &px),
        egui::TextureOptions::LINEAR,
    ))
}
#[cfg(not(windows))]
fn load_icon(_ctx: &egui::Context, _key: &str, _e: &Entry, _large: bool) -> Option<egui::TextureHandle> {
    None
}

struct ScanMsg {
    tab: u64,
    seq: u64,
    path: PathBuf,
    record: bool,
    res: Result<Vec<Entry>, String>,
    unread: usize,
    real: bool,
}

enum Act {
    RenameStep(i32), // 이름을 바꾸는 중에 위·아래 파일로 (지금까지 고친 이름은 저장)
    Tool(tools::ToolAct),
    ShellMenu(bool),
    FilterToggle,
    Run(u8),
    ReloadAll,
    Equalize,
    ToggleCol(usize),
    ToggleStatus,
    NewText,
    OnTop,
    StartMode(i8),
    ToggleColors,
    SendTo(bool),
    SendGo(PathBuf, bool),
    About,
    Licenses,
    CopyContact,
    SortTabs(PaneId),
    SortAll(PaneId),
    OpenIn(bool),
    FavPath(PathBuf),
    MailTo(&'static str),
    ViewMode(PaneId, u8),
    PaneTree(PaneId),
    FindMore,
    Magnify,
    SplitBefore(PaneId, bool),
    SortSet(PaneId, Sort),
    AskPurge,
    Purge,
    DupTab(PaneId, usize),
    CloseOthers(PaneId, usize),
    ViewOpt(u8),
    FilterSave,
    FilterUse(String),
    FilterDel(usize),
    Zip,
    Unzip,
    TogglePreview,
    LayoutAsk,
    LayoutSave(String),
    LayoutLoad(PathBuf),
    LayoutDel(PathBuf),
    LayoutFolder,
    BatchOpen,
    BatchApply,
    ExportList(u8),
    ToggleSync,
    CancelOp,
    DragFiles(PaneId, PathBuf),
    DragOut(Vec<PathBuf>),
    ColorsOpen,
    Props,
    SelectOnly(PaneId, PathBuf),
    Move(u8, bool),
    NextTab(i32),
    NextPane(i32),
    FavAdd,
    FavDel(usize),
    FavOrganize,
    TreeRefresh,
    FindIn(PathBuf),
    IndexRebuild,
    FavSet(Vec<PathBuf>),
    MoveTab(PaneId, usize, usize),
    ShortcutAsk,
    ShortcutMake(String),
    ToggleHidden,
    ToggleTree,
    FolderSizes,
    CopyPath,
    InvertSel,
    Zoom(i32),
    FindOpen,
    Reveal(PathBuf),
    TreeToggle(PathBuf),
    Focus(u8),
    Help,
    Quit,
    Fullscreen,
    OpenOutside,
    NewTabAt,
    Mail,
    Split(PaneId, bool),
    AddEdge(bool),
    DragPane(PaneId),
    Copy(bool),
    Paste,
    Delete,
    StartRename,
    CommitRename(PathBuf, String),
    NewFolder,
    SelectAll,
    OpenSel,
    Retry,
    Nav(PaneId, PathBuf),
    Back(PaneId),
    Fwd(PaneId),
    Up(PaneId),
    Reload(PaneId),
    NewTab(PaneId),
    CloseTab(PaneId, usize),
    SelTab(PaneId, usize),
    ReopenTab(PaneId),
    ClosePane(PaneId),
    Activate(PaneId),
    Open(PathBuf),
    SortBy(PaneId, u8),
    Refilter(PaneId),
    Preset(usize),
    Undo,
    /// 창 배치가 그 뒤에 바뀌었어도 마지막 파일 작업을 되돌린다 ([되돌리기] 단추)
    UndoFiles,
    ClearErr(PaneId),
}

#[derive(Serialize, Deserialize)]
struct SavedPane {
    id: PaneId,
    cur: usize,
    tabs: Vec<(PathBuf, Sort)>,
    #[serde(default)]
    colw: Option<[f32; 3]>,
    #[serde(default)]
    namew: Option<f32>,
    #[serde(default)]
    filter: String,
    #[serde(default)]
    view: u8,
    #[serde(default)]
    tree: bool,
}
#[derive(Serialize, Deserialize)]
struct Saved {
    tree: Node,
    hidden: Vec<PaneId>,
    active: PaneId,
    panes: Vec<SavedPane>,
    #[serde(default)]
    show_hidden: bool,
    #[serde(default)]
    favorites: Vec<PathBuf>,
    #[serde(default)]
    show_tree: bool,
    #[serde(default)]
    zoom: Option<f32>,
    #[serde(default)]
    ext_colors: Option<HashMap<String, String>>,
    #[serde(default)]
    use_colors: Option<bool>,
    #[serde(default)]
    keep_dirs: bool,
    #[serde(default)]
    hide_temp: bool,
    #[serde(default)]
    filters: Vec<String>,
    #[serde(default)]
    tree_w: Option<f32>,
    #[serde(default)]
    show_cols: Option<[bool; 3]>,
    #[serde(default)]
    statusbar: Option<bool>,
    #[serde(default)]
    ontop: bool,
    #[serde(default)]
    start: Option<i8>,
}

struct App {
    tree: Node,
    panes: HashMap<PaneId, Pane>,
    hidden: Vec<PaneId>,
    saved_tree: Option<Node>,
    undo: Vec<Undo>,
    /// [되돌리기] 단추를 보이기 시작한 때 (UNDO_SHOW 초 동안만 보인다)
    undo_show: Option<std::time::Instant>,
    /// 지금 되돌리는 중인 이동
    undoing: Option<FileUndo>,
    active: PaneId,
    next_pane: PaneId,
    next_tab: u64,
    show_hidden: bool,
    tx: Sender<ScanMsg>,
    rx: Receiver<ScanMsg>,
    drag: Option<Vec<usize>>,                    // 끌고 있는 구분선 묶음
    pane_drag: Option<PaneId>,                   // 손잡이로 끌고 있는 창
    held: Vec<egui::Event>,                      // 이름을 바꾸는 중에 다음 화면으로 미룬 키 입력 (keys::split_rename_keys)
    steps_in: Vec<i32>,                          // 이름을 바꾸는 중에 가로챈 위(-1)·아래(1) 키
    tabs_in: Vec<(bool, bool)>,                  // 가로챈 Tab 키 (Shift, Ctrl)
    watcher: Option<notify::RecommendedWatcher>, // 열려 있는 폴더의 변경 감시 (자동 새로 고침)
    watch_rx: Option<std::sync::mpsc::Receiver<PathBuf>>,
    watched: std::collections::HashSet<PathBuf>,
    polled: Arc<std::sync::Mutex<std::collections::HashSet<PathBuf>>>, // 감시기 대신 가끔 읽어 보는 폴더 (USB 메모리)
    drive_rx: Option<std::sync::mpsc::Receiver<drives::Change>>,       // 드라이브가 생기거나 빠졌다는 알림
    dirty: HashMap<PathBuf, (f64, f64)>,                               // 바뀐 폴더 → (처음 알림 시각, 마지막 알림 시각)
    alt_menu: Option<char>,                                            // Alt+글자로 열 메뉴
    menu_side: (Option<char>, bool), // 메뉴의 ←→ 이동: (→ 를 누른 메뉴 — 한 화면 뒤에 넘어감, 지난 화면에 하위 메뉴가 열려 있었는지)
    icons: Icons,
    favorites: Vec<PathBuf>,
    show_tree: bool,
    tree_w: f32,
    tree_open: BTreeSet<PathBuf>,
    tree_kids: HashMap<PathBuf, Vec<(String, PathBuf)>>,
    tree_wait: BTreeSet<PathBuf>,
    tree_goal: Option<(PathBuf, std::time::Instant)>, // 트리가 펼쳐서 보여 주려는 폴더 (찾을 때까지, 몇 초 동안만)
    tree_seen: Option<PathBuf>,                       // 트리가 마지막으로 따라간 활성 창의 폴더
    tree_sel: Option<PathBuf>,                        // 트리에서 고른 폴더
    tree_pane: Option<usize>,                         // 트리 머리줄의 창 단추가 마지막으로 가리킨 창 (창 배치 순서의 번호)
    tree_view: (f32, f32),                            // 트리의 (스크롤 위치, 보이는 높이)
    tree_tx: Sender<(PathBuf, Vec<(String, PathBuf)>)>,
    tree_rx: Receiver<(PathBuf, Vec<(String, PathBuf)>)>,
    find: Option<Find>,
    tools: tools::Tools,              // 조건 선택·저장 공간·중복 파일·폴더 비교 창
    index: Option<Arc<index::Index>>, // 파일 색인 (만들어지기 전에는 None)
    index_tx: Sender<Arc<index::Index>>,
    index_rx: Receiver<Arc<index::Index>>,
    index_count: Arc<std::sync::atomic::AtomicUsize>, // 색인을 만드는 동안 지금까지 찾은 파일 수
    index_busy: Arc<AtomicBool>,                      // 색인을 만드는 중
    index_slow_count: Arc<std::sync::atomic::AtomicUsize>, // 네트워크·Google Drive 를 훑는 동안 찾은 파일 수
    index_slow_busy: Arc<AtomicBool>,                 // 네트워크·Google Drive 를 훑는 중 (로컬과 따로 돈다)
    size_tx: Sender<(u64, PathBuf, u64, usize)>,
    size_rx: Receiver<(u64, PathBuf, u64, usize)>,
    size_cancel: Arc<AtomicBool>,
    focus: Option<(PaneId, u8)>,
    ctl: Option<Arc<ops::Ctl>>,                 // 가장 최근에 시작한 작업 (진행 표시용)
    dests: Vec<PathBuf>, // 지금 복사·이동해 넣는 폴더들. 끝날 때까지 목록을 다시 읽지 않는다
    ctls: Vec<Arc<ops::Ctl>>,                   // 진행 중인 모든 작업 (취소는 전부에 전달)
    file_drag: Option<Vec<PathBuf>>,            // 끌고 있는 파일들
    color_edit: Option<Vec<(String, Color32)>>, // 확장자 색상 편집 창
    preview: bool,
    pv_ready: Option<Result<Loaded, String>>,
    pv: Option<Preview>,
    pv_tx: Sender<(PathBuf, Result<Loaded, String>)>,
    pv_rx: Receiver<(PathBuf, Result<Loaded, String>)>,
    layouts: Vec<PathBuf>,          // 저장해 둔 배치 파일들
    name_input: Option<String>,     // 배치 이름 입력 창
    shortcut_input: Option<String>, // 바탕 화면 상태 바로가기 이름 입력 창
    fav_edit: Option<FavEdit>,      // 즐겨찾기 구성 창
    batch: Option<Batch>,           // 이름 일괄 바꾸기 창
    keep_dirs: bool,                // 필터를 걸어도 폴더는 보이기
    hide_temp: bool,                // 임시 파일 숨기기
    filters: Vec<String>,           // 저장해 둔 필터
    sync: bool,                     // 창 연동 이동
    purge: Option<Vec<PathBuf>>,    // 완전 삭제 확인 창
    show_cols: [bool; 3],           // 수정한 날짜, 유형, 크기 열을 보일지
    statusbar: bool,
    ontop: bool,
    start: i8, // 시작할 때 배치: -1 = 마지막 상태 그대로, 0~5 = 항상 그 배치
    about: bool,
    about_was: bool, // 정보 창이 열려 있었는가 (열리는 순간에만 최신 버전을 확인)
    update: update::Check,
    lic: bool,
    sendto: Option<(bool, String)>, // 폴더로 복사/이동 창 (이동인지, 입력한 경로)
    title: String,
    /// 화면에 보이는 알림과 뜬 시각. 새 알림(notice)이 생기면 여기로 옮긴다. 글이 같아도 새로 잰다
    shown: Option<(Notice, std::time::Instant)>,
    disk: Option<(PathBuf, std::time::Instant, Option<(u64, u64)>)>, // 맨 아래 줄에 보일 드라이브 여유 공간
    disk_in: Arc<std::sync::Mutex<Option<(PathBuf, Option<(u64, u64)>)>>>, // 다른 스레드가 알아 온 디스크 여유 공간
    disk_busy: Arc<std::sync::atomic::AtomicBool>,                   // 디스크 여유 공간을 묻고 답을 기다리는 중
    drop_ready: bool,                                                // Windows: 끌어 넣기를 직접 받도록 창에 등록했는가
    skip_drop: Option<std::time::Instant>, // 우리가 직접 처리한 끌어다 놓기: 곧이어 운영체제가 알려 주는 같은 파일 목록은 무시
    zones: Vec<(Rect, PathBuf)>,           // 지난 화면에서 각 창의 목록 자리와 폴더 (밖에서 끌어다 놓을 때 어느 창인지 알기 위해)
    pane_at: Vec<(Rect, PaneId)>,          // 지난 화면에서 각 창이 차지한 자리 (마우스 옆 단추가 마우스 아래 창에 적용되게)
    v_down: bool,                          // Ctrl+V 가 지난 화면에서 눌려 있었는지 (Windows)
    help: bool,
    fullscreen: bool,
    zoom: f32,
    ext_colors: HashMap<String, String>,
    use_colors: bool,
    colors: HashMap<String, Color32>,
    clip: Option<Clip>,
    clip_seq: u64,
    op_tx: Sender<OpDone>,
    op_rx: Receiver<OpDone>,
    running: usize,
    notice: Option<Notice>,
    rename: Option<Rename>,
    renamed: Option<PathBuf>,   // 이어서 이름을 바꾼 폴더: 이름 바꾸기가 끝나면 다시 읽어 차례를 맞춘다
    inject: Vec<egui::Event>,   // 시험용: 가짜 마우스 입력
    fake_hover: Option<Pos2>,   // 시험용: 밖에서 끌어온 것이 머무는 자리 흉내
    script: Vec<(f32, String)>, // 시험용: 정해진 시각에 실행할 명령
    t0: std::time::Instant,
}

fn default_colors() -> HashMap<String, String> {
    [
        (".xlsx .xlsm .xls .csv", "#1D6F42"),
        (".docx .doc .hwp .hwpx", "#2B579A"),
        (".pptx .ppt", "#C43E1C"),
        (".pdf", "#B30B00"),
        (".zip .7z", "#8A6D00"),
        (".py .pyw", "#6A3FA0"),
    ]
    .iter()
    .flat_map(|(e, c)| e.split(' ').map(move |x| (x.to_string(), c.to_string())))
    .collect()
}
fn hex(s: &str) -> Option<Color32> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some(Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

/// 미리보기: 그림은 줄여서, 글자 파일은 앞부분만 다른 스레드에서 읽음
enum Loaded {
    Image(usize, usize, Vec<u8>),
    Text(String, bool),
    Gone, // 파일이 없음
}
enum PvBody {
    Loading,
    Later, // 작업 중인 USB 의 파일: 끝난 뒤에 읽는다
    Image(egui::TextureHandle),
    Text(String, bool),
    Info,
    Error(String),
}
struct Preview {
    path: PathBuf,
    size: u64,
    mtime: Option<std::time::SystemTime>,
    body: PvBody,
}
const PV_IMG: &[&str] = &["png", "jpg", "jpeg", "gif", "bmp"];
const PV_TXT: &[&str] = &[
    "txt", "md", "csv", "log", "json", "xml", "ini", "py", "pyw", "rs", "bat", "cmd", "ps1", "yml", "yaml", "toml", "html",
    "htm", "css", "js", "sql", "ndir",
];
fn load_preview(p: &Path, ext: &str) -> Result<Loaded, String> {
    if ext == "pdf" {
        #[cfg(windows)]
        {
            let png = win::pdf_first_page(p)?;
            let im = image::load_from_memory(&png).map_err(|e| e.to_string())?;
            let im = if im.width() > 1400 || im.height() > 1400 {
                im.thumbnail(1400, 1400)
            } else {
                im
            };
            let r = im.to_rgba8();
            return Ok(Loaded::Image(r.width() as usize, r.height() as usize, r.into_raw()));
        }
        #[cfg(not(windows))]
        {
            return Err("PDF 미리보기는 Windows 에서만 됩니다".into());
        }
    }
    if PV_IMG.contains(&ext) {
        let im = open_image(p)?;
        let im = if im.width() > 1400 || im.height() > 1400 {
            im.thumbnail(1400, 1400)
        } else {
            im
        };
        let r = im.to_rgba8();
        Ok(Loaded::Image(r.width() as usize, r.height() as usize, r.into_raw()))
    } else {
        use std::io::Read;
        let mut buf = vec![0u8; 128 * 1024];
        let mut f = std::fs::File::open(p).map_err(|e| e.to_string())?;
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        buf.truncate(n);
        let more = f.metadata().map(|m| m.len() as usize > n).unwrap_or(false);
        Ok(Loaded::Text(String::from_utf8_lossy(&buf).into_owned(), more))
    }
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
fn autostart_on() -> bool {
    if !cfg!(windows) {
        return false;
    }
    sys::tool("reg.exe")
        .args(["query", RUN_KEY, "/v", "N-dir"])
        .output()
        .map(|o| o.status.success()).unwrap_or(false)
}
/// 그 폴더가 있는 디스크의 여유 공간 (알 수 없으면 None)
#[cfg(windows)]
fn disk_free_of(dir: &Path) -> Option<u64> {
    win::disk_free(dir).map(|f| f.0)
}
#[cfg(unix)]
fn disk_free_of(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(st.f_bavail as u64 * st.f_frsize as u64)
}
/// 복사·이동. Windows 에서는 탐색기와 같은 진행 창·이름 충돌 창이 뜨도록 Windows 에 맡기고, 그 밖에는 직접 한다.
#[cfg(not(windows))]
fn transfer_os(srcs: &[PathBuf], dest: &Path, cut: bool, ctl: &ops::Ctl) -> ops::Outcome {
    ops::transfer(srcs, dest, cut, ctl)
}
#[cfg(windows)]
fn transfer_os(srcs: &[PathBuf], dest: &Path, cut: bool, ctl: &ops::Ctl) -> ops::Outcome {
    let same = srcs.iter().all(|s| s.parent() == Some(dest));
    // ZIP 안에서 꺼내는 경우, 같은 자리로 '이동'(할 일 없음)은 직접 처리
    if (cut && same) || srcs.iter().any(|s| !s.exists()) || !dest.is_dir() {
        return ops::transfer(srcs, dest, cut, ctl);
    }
    // 시작하기 전에 받는 자리의 상태를 적어 둠: 끝난 뒤 '원래 있던 파일'과 '이번에 생기거나 바뀐 파일'을 구분하기 위해
    let stamp = |p: &Path| {
        std::fs::symlink_metadata(p)
            .ok()
            .map(|m| (m.len(), m.modified().ok(), m.is_dir()))
    };
    let before: Vec<Option<(u64, Option<std::time::SystemTime>, bool)>> = srcs
        .iter()
        .map(|s| s.file_name().and_then(|n| stamp(&dest.join(n))))
        .collect();
    ctl.uncounted.store(true, Ordering::Relaxed);
    let (ok, aborted) = win::shell_transfer(srcs, dest, cut, !cut && same);
    // 같은 이름을 둘 이상 옮기면 어느 것이 어느 이름이 됐는지 알 수 없다
    let mut names: HashMap<String, usize> = HashMap::new();
    for s in srcs {
        *names
            .entry(s.file_name().unwrap_or_default().to_string_lossy().to_lowercase())
            .or_default() += 1;
    }
    let only = |s: &Path| names.get(&s.file_name().unwrap_or_default().to_string_lossy().to_lowercase()) == Some(&1);
    let mut o = ops::Outcome::default();
    for (s, was) in srcs.iter().zip(before) {
        let there = s.file_name().map(|n| dest.join(n));
        let now = there.as_ref().and_then(|t| stamp(t));
        // 전부 끝났다고 Windows 가 알려 준 경우가 아니면 증거가 있어야 '됨'으로 침:
        //  이동 = 원본이 없어짐 / 복사 = 받는 자리에 새로 생겼거나, 원래 있던 파일이 이번에 바뀜(크기·수정 시각이 달라짐).
        //  원래 있던 것이 그대로면(건너뜀·취소·실패) 된 것이 아님. 원래 있던 '폴더'는 안쪽이 어디까지 복사됐는지 알 수 없어 된 것으로 치지 않음
        let changed = match (&was, &now) {
            (None, Some(_)) => true,
            (Some(a), Some(b)) => !a.2 && (a.0 != b.0 || a.1 != b.1),
            _ => false,
        };
        let finished = ok || if cut { !s.exists() } else { !same && changed };
        if finished {
            o.done.push(s.clone());
            // 받는 자리에 없던 이름이 새로 생기고 원본이 없어진 것만 되돌릴 수 있다 (바꾸기·합치기·둘 다 유지를 고른 것은 뺀다)
            if let (true, None, Some(_), Some(t)) = (cut, &was, &now, &there)
                && only(s)
                && std::fs::symlink_metadata(s).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                o.moved.push((s.clone(), t.clone()));
            }
            if let Some(t) = there.filter(|t| !same && t.exists()) {
                o.made.push(t);
            }
        } else if aborted {
            o.left.push(s.clone());
        } else {
            o.failed.push((s.clone(), "Windows 가 이 항목을 끝내지 못했습니다".into()));
        }
    }
    o.cancelled = aborted && !o.left.is_empty();
    o
}
/// 바탕화면(0)·문서(1)·다운로드(2)의 실제 위치. Windows 에서는 시스템이 알려 주는 곳(OneDrive 로 옮겨진 경우 포함), 그 밖에는 사용자 폴더 아래
fn user_dir(n: u8) -> PathBuf {
    static DIRS: std::sync::OnceLock<[PathBuf; 3]> = std::sync::OnceLock::new();
    DIRS.get_or_init(|| {
        let h = home();
        [0u8, 1, 2].map(|k| {
            #[cfg(windows)]
            if let Some(p) = win::known_folder(k) {
                return p;
            }
            h.join(["Desktop", "Documents", "Downloads"][k as usize])
        })
    })[n.min(2) as usize]
        .clone()
}
/// 바로가기(.lnk)가 폴더를 가리키면 그 폴더. 바로가기가 아니거나, 파일·프로그램을 가리키거나, 알 수 없으면 None
fn link_dir(p: &Path) -> Option<PathBuf> {
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
        return None;
    }
    #[cfg(windows)]
    {
        let (t, stored_dir) = win::link_target(p)?;
        // 네트워크 위치는 직접 확인하지 않는다(꺼져 있으면 수십 초 멈춤). 바로가기 파일 안에 적혀 있는 "대상이 폴더인지" 기록으로 판단하고,
        // 들어가 보는 일은 평소처럼 뒤쪽 작업이 하므로 서버가 느리거나 꺼져 있어도 화면은 멈추지 않는다
        let dir = if win::is_remote(&t) {
            stored_dir == Some(true)
        } else {
            t.is_dir()
        };
        return Some(t).filter(|_| dir);
    }
    #[cfg(not(windows))]
    None
}
/// 항목이 폴더면 그 경로, 폴더를 가리키는 바로가기면 가리키는 폴더, 아니면 None
fn folder_of(p: &Path) -> Option<PathBuf> {
    if p.is_dir() { Some(p.to_path_buf()) } else { link_dir(p) }
}
/// 파일·폴더를 연결된 프로그램으로 엶
fn open_file(p: impl AsRef<Path>) {
    // Windows: rundll32 에게 맡겨 엶(win::shell_open 설명 참고). 그렇게 못 했을 때(폴더 등)만 아래의 방식
    #[cfg(windows)]
    if win::shell_open(p.as_ref()) {
        return;
    }
    sys::open(p.as_ref());
}
/// 그림 열기. 풀었을 때 지나치게 큰 그림(6천만 화소 초과)은 메모리를 다 쓰지 않도록 열지 않음
fn open_image(p: &Path) -> Result<image::DynamicImage, String> {
    let (w, h) = image::ImageReader::open(p)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_dimensions()
        .map_err(|e| e.to_string())?;
    if w as u64 * h as u64 > 60_000_000 {
        return Err(format!("그림이 너무 커서 미리보기를 건너뜀 ({w}×{h})"));
    } // 6천만 화소 = 풀면 약 240MB
    let mut r = image::ImageReader::open(p)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut lim = image::Limits::default();
    lim.max_alloc = Some(384 * 1024 * 1024);
    r.limits(lim); // 풀 때 쓰는 메모리도 384MB 까지만
    r.decode().map_err(|e| e.to_string())
}
struct Batch {
    /// 경로, 폴더인가, 차례 번호(0부터). 일부만 바뀌고 남은 것도 처음 번호를 그대로 쓴다
    items: Vec<(PathBuf, bool, usize)>,
    /// 같은 폴더의 고르지 않은 항목들이 쓰는 이름 (ops::name_key)
    taken: std::collections::HashSet<String>,
    /// 대소문자만 다른 이름을 같은 이름으로 보는 폴더인가
    fold: bool,
    /// 바꾸지 못한 것이 있어 창을 닫지 않았을 때의 까닭
    failed: String,
    find: String,
    rep: String,
    pattern: String,
    start: usize,
    digits: usize,
}
fn layout_dir() -> PathBuf {
    data_dir().join("layouts")
}
fn out_dir() -> PathBuf {
    let d = user_dir(1);
    if d.is_dir() { d.join("N-dir") } else { data_dir().join("out") }
}

/// 즐겨찾기 구성 창에서 고치는 중인 목록 (확인을 눌러야 반영)
struct FavEdit {
    list: Vec<PathBuf>,
    orig: Vec<PathBuf>, // 창을 열 때의 목록: 그 뒤에 따로 추가된 즐겨찾기를 [확인] 때 잃지 않기 위해
    sel: Option<usize>,
}

struct Find {
    limit_n: usize,
    again: bool,
    query: String,
    root: PathBuf,
    here: bool,                        // 참 = 지금 폴더(root) 아래에서만, 거짓 = 디스크 전체
    scope: String,                     // 디스크 전체를 찾을 때 실제로 찾는 드라이브들 (화면 표시용)
    last_key: (String, bool, PathBuf), // 마지막으로 본 (검색어, 지금 폴더에서만, 찾는 곳) — 바뀌면 색인에서 다시 찾는다
    typed: Option<std::time::Instant>, // 검색어가 바뀐 시각 (잠깐 기다렸다가 찾기 시작)
    total: usize,                      // 맞는 파일의 전체 수 (색인에서 찾았을 때만 앎, 모르면 0)
    results: Vec<(PathBuf, i64)>,      // 찾은 파일과 수정 시각. 최신순, 많으면 최신 limit_n 개만 남김
    skipped: Vec<PathBuf>,
    missed: usize, // 폴더는 열었지만 읽지 못한 항목 수
    running: bool,
    limit: bool,
    cancel: Arc<AtomicBool>,
    rx: Option<Receiver<extra::FindMsg>>,
    open: bool,
    focus: bool,
    need_enter: bool, // 찾는 폴더가 색인에 없어 글자를 쳐도 찾지 않았다 → Enter·[찾기]로 직접 훑으라고 안내
}
const FIND_LIMIT: usize = 5000;

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}
fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("NDIR_DATA") {
        return PathBuf::from(d);
    }
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(home)
            .join("N-dir")
    } else if cfg!(target_os = "macos") {
        home().join("Library/Application Support/N-dir")
    } else {
        home().join(".config/N-dir")
    }
}
fn start_dirs() -> Vec<PathBuf> {
    let h = home();
    (0..3u8)
        .map(user_dir)
        .map(|p| if p.is_dir() { p } else { h.clone() })
        .chain(std::iter::once(PathBuf::from(fsx::PC)))
        .collect()
}

const KEYS: &[(&str, &str)] = &[
    ("Ctrl+T / Ctrl+W", "새 탭 / 탭 닫기 (마지막 탭이면 탐색창 닫기)"),
    ("Ctrl+Shift+T", "고른 폴더를 새 탭에서 열기"),
    ("Ctrl+K", "탭 복제"),
    ("Ctrl+B", "창 추가 — 붙일 자리 그림을 열고 방향키로 고름"),
    ("Ctrl+Shift+→ / ↓", "활성 창 오른쪽 / 아래에 붙이기"),
    ("Ctrl+Shift+W", "활성 창 닫기"),
    ("Ctrl+Shift+A", "선택 반전"),
    ("Alt+K / Alt+M", "폴더로 복사 / 이동"),
    ("Ctrl+F5", "모두 새로 고침"),
    ("Alt+F11", "다시 시작"),
    ("Ctrl+Tab / Ctrl+Shift+Tab", "다음 탭 / 이전 탭"),
    ("Tab / Shift+Tab", "다음 창 / 이전 창"),
    ("Ctrl+1 / 2 / 3 / 4", "1창 / 2창 좌우 / 3창 (좌 1 + 우 2) / 4창"),
    ("Ctrl+Z", "되돌리기: 파일 이동, 이름 바꾸기, 창 배치 (나중에 한 것부터. 복사·삭제는 되돌리지 않음)"),
    ("손잡이 끌기", "창을 다른 자리로 옮기기"),
    ("구분선 끌기 / Shift+끌기", "맞춰진 구분선 함께 / 그 줄만"),
    ("Alt+← / Alt+→ / Alt+↑", "뒤로 / 앞으로 / 상위 폴더"),
    ("Backspace", "상위 폴더"),
    ("Enter", "열기"),
    ("Ctrl+Enter", "기본 탐색기에서 열기"),
    ("Shift+Enter", "새 탭으로 열기"),
    ("↑ ↓ Home End PgUp PgDn", "줄 이동 (Shift 와 함께 범위 선택)"),
    ("Ctrl+A", "모두 선택"),
    ("글자 치기", "그 글자로 시작하는 파일로 이동 (한글은 초성도 됨)"),
    ("Ctrl+C / X / V", "복사 / 잘라내기 / 붙여넣기"),
    ("Del", "삭제 (휴지통)"),
    ("Shift+Del", "완전히 삭제 (휴지통에 남지 않아 되돌릴 수 없음)"),
    ("F2", "이름 바꾸기 (고치다가 ↑ ↓ 를 누르면 저장하고 옆 파일로)"),
    ("Ctrl+N, Ctrl+Shift+N", "새 폴더"),
    ("Ctrl+Shift+C", "경로 복사"),
    ("Alt+Enter", "속성"),
    ("오른쪽 단추", "메뉴"),
    ("Ctrl+L, Alt+D, Alt+S", "주소 입력"),
    ("F4", "주소 입력 + 지나온 폴더 목록"),
    ("Alt+F / E / L / A / V / Q / X / G / H", "위쪽 메뉴 열기 (↑ ↓ 로 고르고 Enter)"),
    ("Ctrl+F", "필터 입력"),
    ("Ctrl+M", "필터 입력 / 필터 지우기"),
    ("F8, Ctrl+Q", "바로 가기 메뉴 (내 PC · 자주 쓰는 폴더 · 즐겨찾기)"),
    ("Esc", "전체 화면 끝내기"),
    ("F3", "찾기"),
    ("F5", "새로 고침"),
    ("Ctrl+E, F9", "폴더 트리"),
    ("Alt+P", "미리보기 창"),
    ("Ctrl+F9", "폴더 크기 계산"),
    ("Ctrl+D", "즐겨찾기에 추가"),
    ("Ctrl + / - / 0", "글자 크게 / 작게 / 기본"),
    ("F11", "전체 화면"),
    ("F1", "이 목록"),
    ("Alt+F4", "끝내기"),
];

const PRESET_NAMES: [&str; 6] = [
    "1창",
    "2창 (좌우)",
    "2창 (상하)",
    "3창 (좌 1 + 우 2)",
    "3창 (가로로 나란히)",
    "4창 (2×2)",
];
#[derive(Clone, Copy, PartialEq)]
enum Ic {
    Refresh,
    Rename,
    Find,
    FindIn,
    Grip,
    SplitR,
    SplitD,
    Close,
    NewFolder,
    Cut,
    Copy,
    Paste,
    Delete,
    Back,
    Fwd,
    UpDir,
    Pc,
    SortIc,
    AddPane,
}
/// 창 하나를 그릴 때 함께 넘기는 것들
struct Px<'a> {
    rename: &'a mut Option<Rename>,
    cut: &'a BTreeSet<PathBuf>,
    icons: &'a mut Icons,
    colors: &'a HashMap<String, Color32>,
    focus: &'a mut Option<(PaneId, u8)>,
    places: (&'a [(String, PathBuf)], &'a [PathBuf]),
    cols_on: [bool; 3],
    dragging: Option<&'a [PathBuf]>,
    drop: &'a mut Option<PathBuf>,
    zones: &'a mut Vec<(Rect, PathBuf)>,
}

pub(crate) fn app_icon() -> egui::IconData {
    egui::IconData {
        rgba: include_bytes!("icon64.rgba").to_vec(),
        width: 64,
        height: 64,
    }
}
/// 한글 글꼴 (Windows 맑은 고딕 / Mac 산돌고딕 / 리눅스 Noto)
pub(crate) fn fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for f in [
        "C:/Windows/Fonts/malgun.ttf",
        "/System/Library/Fonts/AppleSDGothicNeo.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ] {
        if let Ok(b) = std::fs::read(f) {
            fonts.font_data.insert("ko".into(), egui::FontData::from_owned(b).into());
            fonts
                .families
                .get_mut(&egui::FontFamily::Proportional)
                .unwrap()
                .insert(0, "ko".into());
            break;
        }
    }
    ctx.set_fonts(fonts);
    ctx.set_visuals(egui::Visuals::light());
}
fn main() -> eframe::Result {
    #[cfg(windows)]
    win::no_disk_popups();
    if setup::is_installer() {
        setup::install();
        return Ok(());
    } // N-dir_Setup.exe 로 실행됨: 설치
    if std::env::args().any(|a| a == "--setup") {
        return setup::finish();
    }
    if std::env::args().any(|a| a == "--uninstall") {
        setup::uninstall();
        return Ok(());
    } // "설치된 앱" 에서 제거             // 설치 마무리 창
    let opt = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([420.0, 300.0])
            .with_title("N-dir")
            .with_icon(app_icon()),
        ..Default::default()
    };
    // 작업 폴더를 설치 폴더에 두지 않음: 여기서 띄운 다른 프로그램(명령 프롬프트 등)이 설치 폴더를 붙잡으면 새 버전 설치가 막힘
    #[cfg(windows)]
    if let Some(h) = std::env::var_os("USERPROFILE") {
        let _ = std::env::set_current_dir(h);
    }
    std::thread::spawn(fsx::clean_zip_temp);
    eframe::run_native(
        "N-dir",
        opt,
        Box::new(|cc| {
            fonts(&cc.egui_ctx);
            #[cfg(windows)]
            win::guard_window(cc);
            if let Some(g) = &cc.wgpu_render_state {
                let i = g.adapter.get_info();
                lag::device(format!("{} ({:?}, {:?})", i.name, i.backend, i.device_type));
            }
            Ok(Box::new(App::new()))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn until(ic: &mut Icons, ctx: &egui::Context, e: &Entry) -> bool {
        (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            ic.pick(ctx, e, false).is_some()
        })
    }
    fn exe(p: &Path) -> Entry {
        Entry {
            name: "a.exe".into(),
            path: p.to_path_buf(),
            dir: false,
            size: 1,
            mtime: None,
            ext: "exe".into(),
            hidden: false,
        }
    }

    /// 느린 USB 의 실행 파일 아이콘을 읽는 동안 화면이 멈추지 않고, 읽지 못한 파일도 다 써지면 다시 읽는다
    #[test]
    fn own_icons_are_read_off_the_screen_thread() {
        fn slow(p: &Path, _: bool) -> Option<Rgba> {
            std::thread::sleep(std::time::Duration::from_millis(300));
            std::fs::read(p).ok().map(|_| (1, 1, vec![1, 2, 3, 255]))
        }
        let ctx = egui::Context::default();
        let p = std::env::temp_dir().join(format!("ndir-icon-{}.exe", std::process::id()));
        let mut ic = Icons {
            read: Some(slow),
            ..Icons::default()
        };
        let mut e = exe(&p);
        let t = std::time::Instant::now();
        assert!(ic.pick(&ctx, &e, false).is_none());
        assert!(t.elapsed().as_millis() < 200, "화면 스레드에서 읽음");
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(ic.pick(&ctx, &e, false).is_none(), "없는 파일");
        assert!(ic.reading.is_empty());
        std::fs::write(&p, b"MZ").unwrap();
        e.size = 2;
        assert!(until(&mut ic, &ctx, &e), "바뀐 파일을 다시 읽지 않음");
        // 크기와 시각이 그대로면 보관한 것을 쓰고, 새로 고치면 다시 읽는다
        let _ = std::fs::remove_file(&p);
        assert!(ic.pick(&ctx, &e, false).is_some());
        ic.forget_own();
        assert!(ic.pick(&ctx, &e, false).is_none());
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert!(ic.pick(&ctx, &e, false).is_none(), "새로 고쳐도 옛 아이콘이 남음");
    }

    /// 끊긴 네트워크 드라이브에서 답이 없는 아이콘이 다른 파일의 아이콘을 막지 않는다
    #[test]
    fn stuck_icons_do_not_block_others() {
        const STUCK: &str = if cfg!(windows) { "Z:/a" } else { "/stuck" };
        const OK: &str = if cfg!(windows) { "C:/a" } else { "/ok" };
        fn read(p: &Path, _: bool) -> Option<Rgba> {
            if p.starts_with(STUCK) || p.extension().is_some_and(|x| x == "lnk") {
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
            Some((1, 1, vec![1, 2, 3, 255]))
        }
        let ctx = egui::Context::default();
        let mut ic = Icons {
            read: Some(read),
            ..Icons::default()
        };
        let stuck = |i: usize| exe(Path::new(&format!("{STUCK}/{i}.exe")));
        let ok = |n: &str| exe(Path::new(&format!("{OK}/{n}.exe")));
        // 5초가 지날 때마다 3개씩 더 읽으러 가다가 12개에서 멈춘다
        for round in 1..=5 {
            for i in 0..20 {
                assert!(ic.pick(&ctx, &stuck(i), false).is_none());
            }
            assert_eq!(ic.reading.len(), (round * 3).min(12));
            assert!(
                until(&mut ic, &ctx, &ok(&round.to_string())),
                "{round}번째: 다른 드라이브가 막힘"
            );
            for r in &mut ic.reading {
                r.since -= std::time::Duration::from_secs(6);
            }
        }
        // 새로 고침을 거듭해도 답이 없는 파일을 또 읽으러 가지 않고, 다른 드라이브는 다시 나온다
        ic.forget_own();
        assert!(ic.pick(&ctx, &stuck(0), false).is_none());
        assert_eq!(ic.reading.len(), 12);
        assert!(until(&mut ic, &ctx, &ok("1")));
        // 내 디스크의 바로 가기가 끊긴 곳을 가리켜 줄이 꽉 차도, 같은 디스크의 실행 파일은 나온다
        for i in 0..12 {
            let mut l = exe(Path::new(&format!("{OK}/dead{i}.lnk")));
            l.ext = "lnk".into();
            assert!(ic.pick(&ctx, &l, false).is_none());
            for r in &mut ic.reading {
                r.since -= std::time::Duration::from_secs(6);
            }
        }
        assert_eq!(ic.reading.len(), 24);
        assert!(until(&mut ic, &ctx, &ok("새 파일")));
    }

    /// 여러 드라이브가 함께 끊겨도 읽는 스레드가 끝없이 늘지 않고, 모든 드라이브에 차례가 가며, 멀쩡한 드라이브는 그대로 나온다
    #[test]
    fn many_stuck_drives_stay_bounded() {
        fn read(p: &Path, _: bool) -> Option<Rgba> {
            if !p.ends_with("ok.exe") {
                std::thread::sleep(std::time::Duration::from_secs(60));
            }
            Some((1, 1, vec![1, 2, 3, 255]))
        }
        let ctx = egui::Context::default();
        let mut ic = Icons {
            read: Some(read),
            ..Icons::default()
        };
        let at = |d: char, name: &str| {
            let mut e = exe(Path::new(&if cfg!(windows) {
                format!("{d}:/a/{name}")
            } else {
                format!("/{d}/{name}")
            }));
            e.ext = name.rsplit('.').next().unwrap().into();
            e
        };
        for round in 0..6 {
            for d in 'k'..='t' {
                for i in 0..20 {
                    assert!(ic.pick(&ctx, &at(d, &format!("{i}.exe")), false).is_none());
                    assert!(ic.pick(&ctx, &at(d, &format!("{i}.lnk")), false).is_none());
                }
            }
            let lanes: std::collections::HashSet<_> = ic.reading.iter().map(|r| r.lane.clone()).collect();
            assert_eq!(lanes.len(), 20, "차례가 가지 않은 드라이브가 있음");
            assert!(ic.reading.len() <= 24 + lanes.len(), "{}개", ic.reading.len());
            let mut ok = at('c', "ok.exe");
            ok.size = round;
            assert!(until(&mut ic, &ctx, &ok), "{round}번째: 멀쩡한 드라이브가 막힘");
            for r in &mut ic.reading {
                r.since -= std::time::Duration::from_secs(6);
            }
        }
    }

    /// 새로 고치기 전에 시작한 읽기는, 이미 끝나 결과만 기다리고 있었어도 새로 고친 뒤에 쓰이지 않는다
    #[test]
    fn refresh_drops_older_reads() {
        // 파일 내용의 첫 글자를 그림의 너비로 돌려준다. '3' 은 느리게 읽는다
        fn read(p: &Path, _: bool) -> Option<Rgba> {
            let w = usize::from(std::fs::read(p).ok()?[0] - b'0');
            if w == 3 {
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            Some((w, 1, vec![255; w * 4]))
        }
        let ctx = egui::Context::default();
        let mut ic = Icons {
            read: Some(read),
            ..Icons::default()
        };
        let p = std::env::temp_dir().join(format!("ndir-refresh-{}.exe", std::process::id()));
        let e = exe(&p); // 크기와 수정 시각은 끝까지 그대로
        let width = |ic: &mut Icons| {
            let id = (0..100).find_map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(20));
                ic.pick(&ctx, &e, false)
            });
            ctx.tex_manager().read().meta(id.expect("아이콘이 나오지 않음")).unwrap().resolution[0]
        };
        // ① 다 읽어 결과가 기다리는 동안 파일이 바뀌고 새로 고침
        std::fs::write(&p, b"1").unwrap();
        assert!(ic.pick(&ctx, &e, false).is_none());
        std::thread::sleep(std::time::Duration::from_millis(200));
        std::fs::write(&p, b"3").unwrap();
        ic.forget_own();
        assert_eq!(width(&mut ic), 3);
        // ② 읽는 도중에 파일이 바뀌고 새로 고침
        ic.forget_own();
        assert!(ic.pick(&ctx, &e, false).is_none());
        std::thread::sleep(std::time::Duration::from_millis(100));
        std::fs::write(&p, b"2").unwrap();
        ic.forget_own();
        assert_eq!(width(&mut ic), 2);
        assert!(ic.reading.is_empty());
        let _ = std::fs::remove_file(&p);
    }

    /// 실제 Windows 에서 다른 스레드로 읽은 아이콘이 나오는지
    #[cfg(windows)]
    #[test]
    fn windows_gives_own_icon() {
        let ctx = egui::Context::default();
        let mut ic = Icons::new();
        let p = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("explorer.exe");
        let r = own_icon(&p, false).expect("아이콘을 읽지 못함");
        assert_eq!(r.2.len(), r.0 * r.1 * 4);
        assert!(ic.pick_own(&ctx, &exe(&p), false).is_none());
        assert!((0..200).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            ic.pick_own(&ctx, &exe(&p), false).is_some()
        }));
    }
}
