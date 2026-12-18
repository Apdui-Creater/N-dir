#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod extra;
mod fsx;
mod layout;
mod ops;
mod setup;
#[cfg(windows)]
mod win;

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Key, Layout, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, UiBuilder, vec2,
};
use fsx::{Entry, Sort};
use layout::{Div, Node, PaneId, R};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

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
const COLW: [f32; 3] = [122.0, 84.0, 72.0]; // 수정한 날짜, 종류, 크기 열의 기본 너비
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
    want: Option<usize>,   // 화면에 보이게 스크롤할 줄
    scroll_off: f32,
    view_h: f32,
    dsized: BTreeSet<PathBuf>,     // 크기를 계산해 둔 폴더
    select_after: Option<PathBuf>, // 폴더를 다 읽은 뒤 선택할 항목(찾기 결과로 이동)
    unread: usize,                 // 읽지 못해 목록에서 빠진 항목 수
}
impl Tab {
    fn new(id: u64, path: PathBuf, sort: Sort) -> Self {
        Tab {
            unread: 0,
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
            want: None,
            scroll_off: 0.0,
            view_h: 200.0,
            dsized: BTreeSet::new(),
            select_after: None,
        }
    }
    fn name(&self) -> String {
        self.path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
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
struct Notice {
    text: String,
    bad: bool,
    retry: Option<(Vec<PathBuf>, PathBuf, bool)>,
}
pub struct Rename {
    path: PathBuf,
    text: String,
    focus: bool,
}
/// 파일 아이콘 보관함. 폴더·확장자별로 한 번만 가져오고, 실행 파일·바로가기처럼 파일마다 다른 것은 경로별로 가져옴
#[derive(Default)]
pub struct Icons {
    map: HashMap<String, Option<egui::TextureHandle>>,
    budget: usize,
    thumbs: HashMap<PathBuf, Option<egui::TextureHandle>>,
    busy: usize,
    chan: Option<(
        Sender<(PathBuf, Option<(usize, usize, Vec<u8>)>)>,
        Receiver<(PathBuf, Option<(usize, usize, Vec<u8>)>)>,
    )>,
}
impl Icons {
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
        let key = format!(
            "{}{}",
            if large { "L|" } else { "" },
            if own {
                e.path.to_string_lossy().into_owned()
            } else if e.dir {
                "<dir>".to_string()
            } else {
                format!(".{}", e.ext)
            }
        );
        if let Some(t) = self.map.get(&key) {
            return t.as_ref().map(|t| t.id());
        }
        if self.budget == 0 {
            ctx.request_repaint();
            return None;
        } // 한 화면에 몇 개씩만 가져와 멈춤을 막음
        self.budget -= 1;
        if self.map.len() > 4000 {
            self.map.clear();
        }
        let t = load_icon(ctx, &key, e, own, large);
        let id = t.as_ref().map(|t| t.id());
        self.map.insert(key, t);
        id
    }
}
#[cfg(windows)]
fn load_icon(ctx: &egui::Context, key: &str, e: &Entry, own: bool, large: bool) -> Option<egui::TextureHandle> {
    let target = if own {
        e.path.clone()
    } else if e.dir {
        PathBuf::from("folder")
    } else {
        PathBuf::from(format!("x.{}", e.ext))
    };
    let (w, h, px) = win::icon_rgba(&target, !own, e.dir, large)?;
    Some(ctx.load_texture(
        key,
        egui::ColorImage::from_rgba_unmultiplied([w, h], &px),
        egui::TextureOptions::LINEAR,
    ))
}
#[cfg(not(windows))]
fn load_icon(_ctx: &egui::Context, _key: &str, _e: &Entry, _own: bool, _large: bool) -> Option<egui::TextureHandle> {
    None
}

struct ScanMsg {
    tab: u64,
    seq: u64,
    path: PathBuf,
    record: bool,
    res: Result<Vec<Entry>, String>,
    unread: usize,
}

enum Act {
    ShellMenu,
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
    ColorsOpen,
    Props,
    SelectOnly(PaneId, PathBuf),
    Move(u8, bool),
    NextTab(i32),
    NextPane(i32),
    FavAdd,
    FavDel(usize),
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
    undo: Vec<(Node, Vec<PaneId>, PaneId)>,
    active: PaneId,
    next_pane: PaneId,
    next_tab: u64,
    show_hidden: bool,
    tx: Sender<ScanMsg>,
    rx: Receiver<ScanMsg>,
    drag: Option<Vec<usize>>,                    // 끌고 있는 구분선 묶음
    pane_drag: Option<PaneId>,                   // 손잡이로 끌고 있는 창
    tabs_in: Vec<(bool, bool)>,                  // 가로챈 Tab 키 (Shift, Ctrl)
    watcher: Option<notify::RecommendedWatcher>, // 열려 있는 폴더의 변경 감시 (자동 새로 고침)
    watch_rx: Option<std::sync::mpsc::Receiver<PathBuf>>,
    watched: std::collections::HashSet<PathBuf>,
    dirty: HashMap<PathBuf, (f64, f64)>, // 바뀐 폴더 → (처음 알림 시각, 마지막 알림 시각)
    alt_menu: Option<char>,              // Alt+글자로 열 메뉴
    icons: Icons,
    favorites: Vec<PathBuf>,
    show_tree: bool,
    tree_w: f32,
    tree_open: BTreeSet<PathBuf>,
    tree_kids: HashMap<PathBuf, Vec<(String, PathBuf)>>,
    tree_wait: BTreeSet<PathBuf>,
    tree_tx: Sender<(PathBuf, Vec<(String, PathBuf)>)>,
    tree_rx: Receiver<(PathBuf, Vec<(String, PathBuf)>)>,
    find: Option<Find>,
    size_tx: Sender<(u64, PathBuf, u64, usize)>,
    size_rx: Receiver<(u64, PathBuf, u64, usize)>,
    size_cancel: Arc<AtomicBool>,
    focus: Option<(PaneId, u8)>,
    ctl: Option<Arc<ops::Ctl>>,                 // 가장 최근에 시작한 작업 (진행 표시용)
    ctls: Vec<Arc<ops::Ctl>>,                   // 진행 중인 모든 작업 (취소는 전부에 전달)
    file_drag: Option<Vec<PathBuf>>,            // 끌고 있는 파일들
    color_edit: Option<Vec<(String, Color32)>>, // 확장자 색상 편집 창
    preview: bool,
    pv_ready: Option<Result<Loaded, String>>,
    pv: Option<Preview>,
    pv_tx: Sender<(PathBuf, Result<Loaded, String>)>,
    pv_rx: Receiver<(PathBuf, Result<Loaded, String>)>,
    layouts: Vec<PathBuf>,       // 저장해 둔 배치 파일들
    name_input: Option<String>,  // 배치 이름 입력 창
    batch: Option<Batch>,        // 이름 일괄 바꾸기 창
    keep_dirs: bool,             // 필터를 걸어도 폴더는 보이기
    hide_temp: bool,             // 임시 파일 숨기기
    filters: Vec<String>,        // 저장해 둔 필터
    sync: bool,                  // 창 연동 이동
    purge: Option<Vec<PathBuf>>, // 완전 삭제 확인 창
    show_cols: [bool; 3],        // 수정한 날짜, 종류, 크기 열을 보일지
    statusbar: bool,
    ontop: bool,
    start: i8, // 시작할 때 배치: -1 = 마지막 상태 그대로, 0~5 = 항상 그 배치
    about: bool,
    lic: bool,
    sendto: Option<(bool, String)>, // 폴더로 복사/이동 창 (이동인지, 입력한 경로)
    title: String,
    notice_seen: (String, std::time::Instant),
    disk: Option<(PathBuf, std::time::Instant, Option<(u64, u64)>)>, // 맨 아래 줄에 보일 드라이브 여유 공간
    skip_drop: Option<std::time::Instant>, // 우리가 직접 처리한 끌어다 놓기: 곧이어 운영체제가 알려 주는 같은 파일 목록은 무시
    zones: Vec<(Rect, PathBuf)>,           // 지난 화면에서 각 창의 목록 자리와 폴더 (밖에서 끌어다 놓을 때 어느 창인지 알기 위해)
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
    inject: Vec<egui::Event>,   // 시험용: 가짜 마우스 입력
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
}
enum PvBody {
    Loading,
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
    let mut c = std::process::Command::new("reg");
    c.args(["query", RUN_KEY, "/v", "N-dir"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    c.output().map(|o| o.status.success()).unwrap_or(false)
}
/// 메뉴 한 줄: 왼쪽에 이름, 오른쪽에 단축키(회색). 누르면 메뉴를 닫고 true
fn menu_item(ui: &mut egui::Ui, label: &str, key: &str) -> bool {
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
    let mid = ui.scope_id().with("menu-metrics");
    let (pw, pchk): (f32, bool) = ui.data(|d| d.get_temp(mid)).unwrap_or((0.0, false));
    let ind = if pchk || on || off { 18.0 } else { 0.0 };
    let own = gl.size().x + ind + if key.is_empty() { 14.0 } else { gk.size().x + 36.0 };
    let w = own.max(pw).max(110.0);
    if own > pw + 0.5 || ((on || off) && !pchk) {
        ui.data_mut(|d| d.insert_temp(mid, (own.max(pw), pchk || on || off)));
        ui.ctx().request_repaint();
    }
    // 방향키로 고르기: 이 메뉴가 맨 위에 떠 있을 때만. (지난 화면 번호, 이번 차례, 커서, 지난 화면 항목 수)
    let cid = ui.scope_id().with("menu-cursor");
    let fr = ui.ctx().cumulative_frame_nr();
    let (lf, mut idx, mut cur, mut total): (u64, usize, i32, usize) = ui.data(|d| d.get_temp(cid)).unwrap_or((0, 0, -1, 0));
    if lf != fr {
        total = idx;
        idx = 0;
        if lf + 1 < fr {
            cur = -1;
        }
        if total > 0 && {
            let l = ui.layer_id();
            ui.ctx().memory(|m| m.areas().top_layer_id(l.order)) == Some(l)
        } {
            let (dn, up) = ui.input_mut(|i| {
                (
                    i.consume_key(Modifiers::NONE, Key::ArrowDown),
                    i.consume_key(Modifiers::NONE, Key::ArrowUp),
                )
            });
            if dn {
                cur = (cur + 1).rem_euclid(total as i32);
            }
            if up {
                cur = if cur < 0 {
                    total as i32 - 1
                } else {
                    (cur - 1).rem_euclid(total as i32)
                };
            }
        }
    }
    let mine = cur == idx as i32;
    ui.data_mut(|d| d.insert_temp(cid, (fr, idx + 1, cur, total)));
    let (r, resp) = ui.allocate_exact_size(vec2(w, 21.0), Sense::click());
    let entered =
        mine && {
            let l = ui.layer_id();
            ui.ctx().memory(|m| m.areas().top_layer_id(l.order)) == Some(l)
        } && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    if resp.hovered() || mine {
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
    if resp.clicked() || entered {
        ui.close();
    }
    resp.clicked() || entered
}
/// 손 모양 커서 (펼친 손 / 끄는 동안은 움켜쥔 손). Windows 기본 커서에 없는 모양이라 화살표를 숨기고
/// 도형(둥근 네모·굵은 선)으로 직접 그림 — 그림 파일이 아니라서 화면 배율이 달라도 깨지지 않음
fn hand_cursor(ctx: &egui::Context, closed: bool) {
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
fn crisp_plus(p: &egui::Painter, c: Pos2, arm: f32, col: Color32) {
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
    let (ok, aborted) = win::shell_transfer(srcs, dest, cut, !cut && same);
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
/// 따로 떨어진 창: N-dir 창 밖으로 옮겨 둘 수 있음. 닫기 단추나 Esc 로 닫음
fn subwin(ctx: &egui::Context, id: &str, title: &str, size: [f32; 2], open: &mut bool, add: impl FnOnce(&mut egui::Ui)) {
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
/// 정렬 메뉴 (2.5 와 같은 구성): 기준 열 → 방향 → (날짜일 때) 폴더 위치 → 다른 탭·창에 적용
fn sort_menu(ui: &mut egui::Ui, pid: PaneId, so: Sort, acts: &mut Vec<Act>) {
    for (col, name) in [(0u8, "이름"), (3, "수정한 날짜"), (2, "종류"), (1, "크기")] {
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
fn split_picker(ui: &mut egui::Ui, pid: PaneId, acts: &mut Vec<Act>) {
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
fn chk(on: bool, label: &str) -> String {
    format!("{} {label}", if on { "✔" } else { "    " })
}

struct Batch {
    items: Vec<(PathBuf, bool)>,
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
    let d = home().join("Documents");
    if d.is_dir() { d.join("N-dir") } else { data_dir().join("out") }
}

struct Find {
    limit_n: usize,
    again: bool,
    query: String,
    root: PathBuf,
    results: Vec<PathBuf>,
    skipped: Vec<PathBuf>,
    running: bool,
    limit: bool,
    cancel: Arc<AtomicBool>,
    rx: Option<Receiver<extra::FindMsg>>,
    open: bool,
    focus: bool,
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
    ["Desktop", "Documents", "Downloads"]
        .iter()
        .map(|d| h.join(d))
        .map(|p| if p.is_dir() { p } else { h.clone() })
        .chain(std::iter::once(PathBuf::from(fsx::PC)))
        .collect()
}

impl App {
    fn new() -> Self {
        let (tx, rx) = channel();
        let (op_tx, op_rx) = channel();
        let (tree_tx, tree_rx) = channel();
        let (size_tx, size_rx) = channel();
        let (pv_tx, pv_rx) = channel();
        let mut a = App {
            tree: Node::Pane(0),
            panes: HashMap::new(),
            hidden: vec![],
            saved_tree: None,
            undo: vec![],
            active: 0,
            next_pane: 0,
            next_tab: 0,
            show_hidden: false,
            tx,
            rx,
            ctls: vec![],
            drag: None,
            pane_drag: None,
            tabs_in: vec![],
            watcher: None,
            watch_rx: None,
            watched: Default::default(),
            dirty: HashMap::new(),
            alt_menu: None,
            icons: Icons::default(),
            favorites: vec![],
            show_tree: false,
            tree_w: 220.0,
            tree_open: BTreeSet::new(),
            tree_kids: HashMap::new(),
            tree_wait: BTreeSet::new(),
            tree_tx,
            tree_rx,
            find: None,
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
            lic: false,
            sendto: None,
            title: String::new(),
            notice_seen: (String::new(), std::time::Instant::now()),
            disk: None,
            skip_drop: None,
            zones: vec![],
            preview: false,
            pv_ready: None,
            pv: None,
            pv_tx,
            pv_rx,
            layouts: vec![],
            name_input: None,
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
            inject: vec![],
            script: vec![],
            t0: std::time::Instant::now(),
        };
        if !a.load() {
            a.import_old(); // 2.5 를 쓰던 사람은 즐겨찾기·색상을 이어받음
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
        if a.start >= 0 {
            let k = a.start as usize;
            a.preset(k);
            a.undo.clear();
        } // '항상 이 배치로 시작'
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
    fn import_old(&mut self) {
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
    fn new_pane(&mut self, tabs: Vec<(PathBuf, Sort)>, cur: usize) -> PaneId {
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
    fn load(&mut self) -> bool {
        let Ok(t) = std::fs::read_to_string(data_dir().join("state3.json")) else {
            return false;
        };
        let Ok(s) = serde_json::from_str::<Saved>(&t) else {
            return false;
        };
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
    fn set_layout(&mut self, s: Saved) -> bool {
        let mut map = HashMap::new();
        for p in s.panes {
            if p.tabs.is_empty() {
                continue;
            }
            let id = self.new_pane(p.tabs, p.cur);
            if let Some(pp) = self.panes.get_mut(&id) {
                if let Some(c) = p.colw {
                    pp.colw = c;
                }
                pp.filter = p.filter;
                pp.view = p.view;
                pp.tree = p.tree;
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
    fn vo(&self) -> Vo {
        Vo {
            hidden: self.show_hidden,
            keep_dirs: self.keep_dirs,
            hide_temp: self.hide_temp,
        }
    }
    fn snapshot(&self) -> Saved {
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
    fn scan_layouts(&mut self) {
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
    fn load_layout_file(&mut self, p: &Path) {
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
    fn sync_others(&mut self, ctx: &egui::Context, p: PaneId, old: &Path, new: &Path) {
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
    fn save_state(&self) {
        let s = self.snapshot();
        let d = data_dir();
        let _ = std::fs::create_dir_all(&d);
        if let Ok(t) = serde_json::to_string_pretty(&s) {
            let tmp = d.join("state3.json.tmp");
            if std::fs::write(&tmp, t).is_ok() {
                let _ = std::fs::rename(tmp, d.join("state3.json"));
            }
        }
    }

    /// 폴더 읽기를 다른 스레드에 맡김. 결과는 세대 번호가 맞을 때만 반영됨
    fn nav(&mut self, ctx: &egui::Context, pid: PaneId, path: PathBuf, record: bool) {
        let path = fsx::clean(&path);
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
            let _ = tx.send(ScanMsg {
                tab,
                seq,
                path,
                record,
                res,
                unread,
            });
            ctx.request_repaint();
        });
    }
    fn receive(&mut self) {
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
                        }
                        t.path = m.path.clone();
                        t.entries = v;
                        t.loaded = true;
                        t.unread = m.unread;
                        t.refresh(&filter, show_hidden);
                        let live: BTreeSet<&PathBuf> = t.entries.iter().map(|e| &e.path).collect();
                        t.sel = t.sel.iter().filter(|s| live.contains(s)).cloned().collect();
                        t.dsized.clear();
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

    fn cur_dir(&self, p: PaneId) -> Option<PathBuf> {
        self.panes
            .get(&p)
            .map(|pp| pp.tabs[pp.cur.min(pp.tabs.len() - 1)].path.clone())
    }
    fn selection(&self, p: PaneId) -> Vec<PathBuf> {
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
    /// 파일 작업은 다른 스레드에서. 끝나면 항목별 결과가 돌아온다
    fn run_transfer(&mut self, ctx: &egui::Context, srcs: Vec<PathBuf>, dest: PathBuf, cut: bool, clip_seq: Option<u64>) {
        let (tx, ctx) = (self.op_tx.clone(), ctx.clone());
        self.running += 1;
        let ctl = Arc::new(ops::Ctl::default());
        self.ctl = Some(ctl.clone());
        self.ctls.push(ctl.clone());
        std::thread::spawn(move || {
            let out = transfer_os(&srcs, &dest, cut, &ctl);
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
    fn ops_done(&mut self, ctx: &egui::Context) {
        while let Ok(d) = self.op_rx.try_recv() {
            self.running = self.running.saturating_sub(1);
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
            for p in d.out.done.iter().chain(d.out.failed.iter().map(|f| &f.0)) {
                if let Some(par) = p.parent() {
                    if !dirs.contains(&par.to_path_buf()) {
                        dirs.push(par.to_path_buf());
                    }
                }
            }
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
                    text: format!("{ok}개 {} 완료", d.what),
                    bad: false,
                    retry: None,
                }
            } else {
                let why = &d.out.failed[0];
                let name = why.0.file_name().unwrap_or_default().to_string_lossy();
                Notice {
                    text: format!(
                        "{} {ok}개 완료, {ng}개 실패 — {name}: {}{}",
                        d.what,
                        why.1,
                        if ng > 1 { " 외" } else { "" }
                    ),
                    bad: true,
                    retry: again(&d),
                }
            });
        }
    }
    /// 바뀐 폴더를 보고 있는 탭만 다시 읽음. select 가 있으면 새로 생긴 항목을 선택
    /// 자동 새로 고침: 각 창에 지금 열려 있는 폴더를 감시하다가, 안에서 무언가 생기거나 바뀌면 그 폴더를 다시 읽는다.
    /// 알림이 몰려올 때(큰 복사 등)는 잠잠해질 때까지 0.4초 기다리되 2초를 넘기지는 않는다.
    fn auto_refresh(&mut self, ctx: &egui::Context) {
        use notify::Watcher;
        if self.watcher.is_none() && self.watch_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel::<PathBuf>();
            let c2 = ctx.clone();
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
            .map(|pp| pp.tabs[pp.cur.min(pp.tabs.len() - 1)].path.clone())
            .filter(|d| d != Path::new(fsx::PC) && d.is_dir())
            .collect();
        for d in self.watched.difference(&want).cloned().collect::<Vec<_>>() {
            let _ = w.unwatch(&d);
            self.watched.remove(&d);
            self.dirty.remove(&d);
        }
        for d in want.difference(&self.watched).cloned().collect::<Vec<_>>() {
            let _ = w.watch(&d, notify::RecursiveMode::NonRecursive);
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
        if self.dirty.is_empty() || self.rename.is_some() {
            return;
        } // 이름을 고치는 중에는 목록을 건드리지 않음
        let due: Vec<PathBuf> = self
            .dirty
            .iter()
            .filter(|(_, t)| now - t.1 >= 0.4 || now - t.0 >= 2.0)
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
    fn reload_dirs(&mut self, ctx: &egui::Context, dirs: &[PathBuf], select: &[PathBuf]) {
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
                        go = Some(t.path.clone());
                        if active && !select.is_empty() {
                            t.sel = select.iter().cloned().collect();
                        }
                    } else {
                        t.loaded = false;
                    }
                }
            }
            if let Some(path) = go {
                self.nav(ctx, id, path, false);
            }
        }
    }

    fn apply(&mut self, ctx: &egui::Context, a: Act) {
        match a {
            Act::Run(k) => {
                let dir = self.cur_dir(self.active).filter(|d| d.is_dir()).unwrap_or_else(home);
                let exe = std::env::current_exe().ok();
                let spawn = |c: &mut std::process::Command| {
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        c.creation_flags(0x08000000);
                    }
                    let _ = c.spawn();
                };
                match k {
                    0 => {
                        if let Some(e) = exe {
                            let _ = std::process::Command::new(e).spawn();
                        }
                    }
                    1 => {
                        if cfg!(windows) {
                            spawn(
                                std::process::Command::new("cmd")
                                    .args(["/c", "start", "cmd"])
                                    .current_dir(&dir),
                            );
                        } else if cfg!(target_os = "macos") {
                            let _ = std::process::Command::new("open").args(["-a", "Terminal"]).arg(&dir).spawn();
                        }
                    }
                    2 => {
                        spawn(
                            std::process::Command::new("cmd")
                                .args(["/c", "start", "powershell"])
                                .current_dir(&dir),
                        );
                    }
                    3 => {
                        spawn(std::process::Command::new("rundll32.exe").arg("shell32.dll,#61"));
                    }
                    4 | 5 => {
                        self.save_state();
                        if let Some(e) = exe {
                            if k == 5 {
                                spawn(std::process::Command::new("powershell").args([
                                    "-NoProfile",
                                    "-Command",
                                    &format!("Start-Process -FilePath '{}' -Verb RunAs", e.display()),
                                ]));
                            } else {
                                let _ = std::process::Command::new(e).spawn();
                            }
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    6 => {
                        spawn(
                            std::process::Command::new("rundll32.exe")
                                .arg("shell32.dll,SHHelpShortcuts_RunDLL")
                                .arg("Connect"),
                        );
                    }
                    7 => {
                        self.save_state();
                        let _ = open::that_detached(data_dir().join("state3.json"));
                    }
                    8 => {
                        let v = self.selection(self.active);
                        let t = v.first().cloned().unwrap_or(dir.clone());
                        if cfg!(windows) {
                            let _ = std::process::Command::new("explorer")
                                .arg(format!("/select,{}", t.display()))
                                .spawn();
                        } else if cfg!(target_os = "macos") {
                            let _ = std::process::Command::new("open").arg("-R").arg(&t).spawn();
                        } else {
                            let _ = open::that_detached(&dir);
                        }
                    }
                    _ => {
                        if let Some(e) = exe {
                            let on = autostart_on();
                            if on {
                                spawn(std::process::Command::new("reg").args(["delete", RUN_KEY, "/v", "N-dir", "/f"]));
                            } else {
                                spawn(std::process::Command::new("reg").args([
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
                            self.reload_dirs(ctx, &[dir], &[f.clone()]);
                            self.rename = Some(Rename {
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
                let _ = open::that_detached(format!(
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
                    let _ = std::process::Command::new("magnify.exe").spawn();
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
                let v = self.selection(self.active);
                if let (Some(dir), false) = (self.cur_dir(self.active).filter(|d| d != Path::new(fsx::PC)), v.is_empty()) {
                    let (tx, c2) = (self.op_tx.clone(), ctx.clone());
                    self.running += 1;
                    let ctl = Arc::new(ops::Ctl::default());
                    self.ctl = Some(ctl.clone());
                    self.ctls.push(ctl.clone());
                    std::thread::spawn(move || {
                        let mut out = ops::Outcome::default();
                        if unzip {
                            for z in v
                                .iter()
                                .filter(|p| p.extension().map_or(false, |x| x.to_string_lossy().to_lowercase() == "zip"))
                            {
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
                let _ = trash::delete(&p);
                self.scan_layouts();
            }
            Act::LayoutFolder => {
                let d = layout_dir();
                let _ = std::fs::create_dir_all(&d);
                let _ = open::that_detached(d);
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
                    self.batch = Some(Batch {
                        items: v
                            .into_iter()
                            .map(|p| {
                                let d = p.is_dir();
                                (p, d)
                            })
                            .collect(),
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
                if let Some(b) = self.batch.take() {
                    let (mut ok, mut bad, mut dirs, mut made) = (0, vec![], vec![], vec![]);
                    for (i, (p, d)) in b.items.iter().enumerate() {
                        let old = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        let new = ops::batch_name(&old, *d, i, &b.find, &b.rep, &b.pattern, b.start, b.digits);
                        if new == old {
                            continue;
                        }
                        match ops::rename(p, &new) {
                            Ok(to) => {
                                ok += 1;
                                made.push(to);
                            }
                            Err(e) => bad.push(format!("{old}: {e}")),
                        }
                        if let Some(par) = p.parent() {
                            if !dirs.contains(&par.to_path_buf()) {
                                dirs.push(par.to_path_buf());
                            }
                        }
                    }
                    self.reload_dirs(ctx, &dirs, &made);
                    self.notice = Some(if bad.is_empty() {
                        Notice {
                            text: format!("{ok}개 이름 바꿈"),
                            bad: false,
                            retry: None,
                        }
                    } else {
                        Notice {
                            text: format!("{ok}개 이름 바꿈, {}개 실패 — {}", bad.len(), bad[0]),
                            bad: true,
                            retry: None,
                        }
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
                                if e.dir {
                                    "파일 폴더".into()
                                } else if e.ext.is_empty() {
                                    "파일".into()
                                } else {
                                    format!("{} 파일", e.ext.to_uppercase())
                                },
                                if e.dir && !t.dsized.contains(&e.path) {
                                    String::new()
                                } else {
                                    fsx::human(e.size)
                                },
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
                            let _ = open::that_detached(&f);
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
                self.active = p;
                let sel = self.selection(p);
                let files = if sel.contains(&path) { sel } else { vec![path] };
                // Windows: 운영체제의 끌어다 놓기로 넘김 → 탐색기·다른 프로그램에도, N-dir 의 다른 창에도 놓을 수 있음. 놓을 때까지 여기서 기다림
                #[cfg(windows)]
                {
                    let res = win::drag_out(&files);
                    let here = win::cursor_in_window().map(|(x, y)| Pos2::new(x, y) / ctx.pixels_per_point());
                    let dirs: Vec<PathBuf> = files
                        .iter()
                        .filter_map(|f| f.parent().map(Path::to_path_buf))
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    match (res, here) {
                        (Ok(0), Some(_)) => {
                            self.notice = Some(Notice {
                                text: "끌어다 놓기가 취소되었거나 받아들여지지 않았습니다 (결과 0)".into(),
                                bad: false,
                                retry: None,
                            })
                        }
                        (Ok(0), None) => {} // 놓지 않고 취소
                        (Ok(_), Some(pos)) => {
                            // 우리 창 위에 놓음: 그 자리의 창 폴더로 직접 옮김
                            self.skip_drop = Some(std::time::Instant::now());
                            match self.zones.iter().find(|(r, _)| r.contains(pos)).map(|z| z.1.clone()) {
                                Some(t) => {
                                    let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_os_string());
                                    let list: Vec<PathBuf> = files
                                        .iter()
                                        .filter(|f| f.parent() != Some(t.as_path()) && !t.starts_with(f))
                                        .cloned()
                                        .collect();
                                    let copy = win::ctrl_down() || list.first().map_or(true, |f| root(f) != root(&t));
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
                #[cfg(not(windows))]
                {
                    self.file_drag = Some(files);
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
            Act::ShellMenu => {
                // Windows 기본 우클릭 메뉴: 고른 항목이 없으면 지금 폴더 자체에 대해
                let v = self.selection(self.active);
                let v = if v.is_empty() {
                    self.cur_dir(self.active).into_iter().collect()
                } else {
                    v
                };
                let v: Vec<PathBuf> = v.into_iter().filter(|p| p != Path::new(fsx::PC) && p.exists()).collect();
                #[cfg(windows)]
                if !v.is_empty() && !win::shell_menu(&v) {
                    self.notice = Some(Notice {
                        text: "Windows 메뉴를 열지 못했습니다".into(),
                        bad: true,
                        retry: None,
                    });
                }
                #[cfg(not(windows))]
                let _ = v;
            }
            Act::Props => {
                let v = self.selection(self.active);
                let t = v.first().cloned().or_else(|| self.cur_dir(self.active));
                if let Some(_p) = t.filter(|d| d != Path::new(fsx::PC)) {
                    #[cfg(windows)]
                    win::properties(&_p);
                    #[cfg(not(windows))]
                    {
                        self.notice = Some(Notice {
                            text: "속성 창은 Windows 에서만 됩니다".into(),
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
            Act::FindOpen => {
                let root = self.cur_dir(self.active).unwrap_or_else(home);
                match &mut self.find {
                    Some(f) => {
                        f.open = true;
                        f.focus = true;
                        if !f.running {
                            f.root = root;
                        }
                    }
                    None => {
                        self.find = Some(Find {
                            limit_n: FIND_LIMIT,
                            again: false,
                            query: String::new(),
                            root,
                            results: vec![],
                            skipped: vec![],
                            running: false,
                            limit: false,
                            cancel: Arc::new(AtomicBool::new(false)),
                            rx: None,
                            open: true,
                            focus: true,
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
                let d = v.iter().find(|p| p.is_dir()).cloned().or_else(|| self.cur_dir(self.active));
                if let Some(d) = d.filter(|d| d != Path::new(fsx::PC)) {
                    let _ = open::that_detached(d);
                }
            }
            Act::NewTabAt => {
                let v = self.selection(self.active);
                for d in v.into_iter().filter(|p| p.is_dir()).take(10) {
                    self.next_tab += 1;
                    let id = self.next_tab;
                    if let Some(pp) = self.panes.get_mut(&self.active) {
                        pp.tabs.push(Tab::new(id, d, Sort::default()));
                        pp.cur = pp.tabs.len() - 1;
                    }
                }
            }
            Act::Mail => {
                let _ = open::that_detached(format!("mailto:{CONTACT}?subject=N-dir%20{VERSION}"));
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
                }) = self.notice.take().filter(|n| n.retry.is_some())
                {
                    let seq = self.clip.as_ref().map(|c| c.seq);
                    self.run_transfer(ctx, srcs, dest, cut, seq);
                }
            }
            #[cfg(windows)]
            Act::Delete => {
                let v = self.selection(self.active);
                if !v.is_empty() {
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
                        path: p.clone(),
                        text,
                        focus: true,
                    });
                }
            }
            Act::CommitRename(path, name) => {
                self.rename = None;
                match ops::rename(&path, &name) {
                    Ok(to) => {
                        if let Some(par) = to.parent() {
                            self.reload_dirs(ctx, &[par.to_path_buf()], &[to.clone()]);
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
            Act::NewFolder => {
                if let Some(dir) = self.cur_dir(self.active).filter(|d| d != Path::new(fsx::PC)) {
                    match ops::new_folder(&dir) {
                        Ok(p) => {
                            self.reload_dirs(ctx, &[dir], &[p.clone()]);
                            self.rename = Some(Rename {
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
                } else {
                    for p in v.into_iter().take(10) {
                        let _ = open::that_detached(p);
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
                if path
                    .extension()
                    .map_or(false, |x| x.to_string_lossy().to_lowercase() == "zip")
                    && path.is_file()
                {
                    let a = self.active;
                    self.nav(ctx, a, path, true);
                }
                // ZIP 은 폴더처럼 들어감
                else if !path.exists() && fsx::split_zip(&path).is_some() {
                    match fsx::zip_extract_one(&path) {
                        Ok(tmp) => {
                            let _ = open::that_detached(tmp);
                        }
                        Err(e) => {
                            self.notice = Some(Notice {
                                text: format!("ZIP 안의 파일을 열지 못했습니다: {e}"),
                                bad: true,
                                retry: None,
                            })
                        }
                    }
                } else {
                    let _ = open::that_detached(path);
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
            Act::Undo => {
                if let Some((t, h, a)) = self.undo.pop() {
                    self.tree = t;
                    self.hidden = h;
                    self.active = a;
                }
            }
        }
    }
    fn tree_load(&mut self, ctx: &egui::Context, p: PathBuf) {
        if self.tree_kids.contains_key(&p) || !self.tree_wait.insert(p.clone()) {
            return;
        }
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
    fn background(&mut self) {
        while let Ok((p, r)) = self.pv_rx.try_recv() {
            if let Some(pv) = &mut self.pv {
                if pv.path == p {
                    pv.body = match r {
                        Ok(Loaded::Image(..)) | Ok(Loaded::Text(..)) => {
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
        if let Some(f) = &mut self.find {
            if let Some(rx) = &f.rx {
                for m in rx.try_iter() {
                    match m {
                        extra::FindMsg::Hits(v) => f.results.extend(v),
                        extra::FindMsg::Skip(p) => f.skipped.push(p),
                        extra::FindMsg::Done { limit } => {
                            f.running = false;
                            f.limit = limit;
                            f.results
                                .sort_by(|a, b| fsx::natural(&a.to_string_lossy(), &b.to_string_lossy()));
                        }
                    }
                }
            }
        }
    }
    fn push_undo(&mut self) {
        self.undo.push((self.tree.clone(), self.hidden.clone(), self.active));
        if self.undo.len() > 20 {
            self.undo.remove(0);
        }
    }
    fn preset(&mut self, kind: usize) {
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

    fn keys(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        #[cfg(windows)]
        {
            let down = ctx.input(|i| i.focused) && win::ctrl_v_down();
            if down && !self.v_down && !ctx.memory(|m| m.focused().is_some()) {
                acts.push(Act::Paste);
            }
            self.v_down = down;
        }
        let a = self.active;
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
            if i.consume_key(ctrl, Key::Z) && !typing {
                acts.push(Act::Undo);
            }
            for (k, n) in [(Key::Num1, 0), (Key::Num2, 1), (Key::Num3, 3), (Key::Num4, 5)] {
                if i.consume_key(ctrl, k) {
                    acts.push(Act::Preset(n));
                }
            }
            if i.consume_key(Modifiers::ALT, Key::ArrowLeft) {
                acts.push(Act::Back(a));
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
    ("Ctrl+Z", "배치 되돌리기"),
    ("손잡이 끌기", "창을 다른 자리로 옮기기"),
    ("구분선 끌기 / Shift+끌기", "맞춰진 구분선 함께 / 그 줄만"),
    ("Alt+← / Alt+→ / Alt+↑", "뒤로 / 앞으로 / 위 폴더"),
    ("Backspace", "위 폴더"),
    ("Enter", "열기"),
    ("Ctrl+Enter", "기본 탐색기에서 열기"),
    ("Shift+Enter", "새 탭으로 열기"),
    ("↑ ↓ Home End PgUp PgDn", "줄 이동 (Shift 와 함께 범위 선택)"),
    ("Ctrl+A", "모두 선택"),
    ("Ctrl+C / X / V", "복사 / 잘라내기 / 붙여넣기"),
    ("Del", "삭제 (휴지통)"),
    ("F2", "이름 바꾸기"),
    ("Ctrl+N, Ctrl+Shift+N", "새 폴더"),
    ("Ctrl+Shift+C", "경로 복사"),
    ("Alt+Enter", "속성"),
    ("오른쪽 단추", "메뉴"),
    ("Ctrl+L, Alt+D, Alt+S", "주소 입력"),
    ("F4", "주소 입력 + 지나온 폴더 목록"),
    ("Alt+F / E / L / A / V / X / G / H", "위쪽 메뉴 열기 (↑ ↓ 로 고르고 Enter)"),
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

impl App {
    /// 왼쪽 폴더 트리: 즐겨찾기 + 내 PC 아래 폴더. 하위 폴더는 펼칠 때 다른 스레드에서 읽음
    fn tree_ui(&mut self, ui: &mut egui::Ui, rect: Rect, acts: &mut Vec<Act>, own: Option<PaneId>) {
        let target = own.unwrap_or(self.active); // own 이 있으면 그 창에 딸린 트리
        ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
        ui.painter()
            .rect_stroke(rect, 0.0, Stroke::new(1.0, LINE), StrokeKind::Inside);
        let pc = PathBuf::from(fsx::PC);
        self.tree_load(ui.ctx(), pc.clone());
        let cur = self.cur_dir(target);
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
        hu.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.label(egui::RichText::new("폴더").size(12.0));
        });
        let rect = Rect::from_min_max(Pos2::new(rect.min.x, head.max.y), rect.max);
        let mut tu = ui.new_child(UiBuilder::new().max_rect(rect.shrink(2.0)).id_salt(("tree", own)));
        tu.spacing_mut().item_spacing = vec2(0.0, 0.0);
        tu.set_clip_rect(rect.shrink(1.0));
        egui::ScrollArea::vertical()
            .id_salt(("tree", own))
            .auto_shrink([false, false])
            .show_rows(&mut tu, ROW_H, rows.len(), |ui, range| {
                for i in range {
                    let (depth, name, path, node) = &rows[i];
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                    if cur.as_ref() == Some(path) {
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
                        acts.push(Act::Nav(target, path.clone()));
                    }
                    if resp.double_clicked() && *node {
                        acts.push(Act::TreeToggle(path.clone()));
                    }
                }
            });
    }

    /// 맨 아래 줄: 고른 항목의 정보(없으면 지금 폴더 경로), 드라이브 여유 공간, 사용자 이름
    fn status_ui(&mut self, ui: &mut egui::Ui, rect: Rect) {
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
                        format!(
                            "항목 유형: {}  ·  {}  ·  {b}바이트",
                            if e.ext.is_empty() {
                                "파일".to_string()
                            } else {
                                format!("{} 파일", e.ext.to_uppercase())
                            },
                            e.name
                        )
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
                .map_or(true, |d| d.0 != root || d.1.elapsed().as_secs() > 5)
        {
            #[cfg(windows)]
            let v = win::disk_free(&root);
            #[cfg(not(windows))]
            let v: Option<(u64, u64)> = None;
            self.disk = Some((root.clone(), std::time::Instant::now(), v));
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
    fn preview_ui(&mut self, ui: &mut egui::Ui, rect: Rect) {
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
                if self.pv.as_ref().map_or(true, |v| v.path != e.path || v.mtime != e.mtime) {
                    let kind = !e.dir
                        && (e.ext == "pdf" || PV_IMG.contains(&e.ext.as_str()) || PV_TXT.contains(&e.ext.as_str()))
                        && (e.size <= 60 * 1024 * 1024 || e.ext == "pdf")
                        && e.path.exists();
                    self.pv = Some(Preview {
                        path: e.path.clone(),
                        size: e.size,
                        mtime: e.mtime,
                        body: if kind { PvBody::Loading } else { PvBody::Info },
                    });
                    self.pv_ready = None;
                    if kind {
                        let (tx, p, ext, c2) = (self.pv_tx.clone(), e.path.clone(), e.ext.clone(), ui.ctx().clone());
                        std::thread::spawn(move || {
                            let r = load_preview(&p, &ext);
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
            PvBody::Error(e) => {
                pu.colored_label(Color32::from_rgb(170, 50, 0), format!("미리 볼 수 없습니다: {e}"));
            }
            PvBody::Info => {
                pu.label(
                    egui::RichText::new("그림(PNG·JPG·GIF·BMP), PDF 첫 쪽, 글자 파일을 미리 볼 수 있습니다.")
                        .size(11.0)
                        .color(Color32::GRAY),
                );
            }
            PvBody::Image(t) => {
                let s = t.size_vec2();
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

    /// 찾기 창과 단축키 창
    fn windows_ui(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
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
        if self.about {
            let mut open = true;
            subwin(ctx, "ndir-about", "N-dir 정보", [400.0, 130.0], &mut open, |ui| {
                ui.label(egui::RichText::new(format!("N-dir {VERSION}")).strong());
                ui.label("탐색창을 원하는 만큼 이어 붙여 쓰는 파일 탐색 프로그램");
                ui.add_space(4.0);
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
                        let _ = open::that_detached(&f);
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
                        let r = ui.add(egui::TextEdit::singleline(text).hint_text("폴더 경로").desired_width(360.0));
                        if (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                            || ui.button(if mv { "이동" } else { "복사" }).clicked()
                        {
                            go = Some(PathBuf::from(text.trim().trim_matches('"')));
                        }
                    });
                    ui.separator();
                    ui.label(
                        egui::RichText::new("다른 창에 열려 있는 폴더와 즐겨찾기")
                            .size(11.0)
                            .color(Color32::GRAY),
                    );
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        for c in &cands {
                            if menu_item(ui, &c.to_string_lossy(), "") {
                                go = Some(c.clone());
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
                let r = ui.add(
                    egui::TextEdit::singleline(name)
                        .hint_text("예: 딜 검토용")
                        .desired_width(240.0),
                );
                r.request_focus();
                if (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) || ui.button("저장").clicked() {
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
        if let Some(b) = &mut self.batch {
            let (mut open, mut go) = (true, false);
            subwin(ctx, "ndir-batch", "이름 일괄 바꾸기", [620.0, 480.0], &mut open, |ui| {
                egui::Grid::new("batch").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label("찾을 글자");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut b.find).desired_width(150.0));
                        ui.label("→ 바꿀 글자");
                        ui.add(egui::TextEdit::singleline(&mut b.rep).desired_width(150.0));
                    });
                    ui.end_row();
                    ui.label("이름 틀");
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut b.pattern).desired_width(200.0));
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
                    .enumerate()
                    .map(|(i, (p, d))| {
                        let o = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                        let n = ops::batch_name(&o, *d, i, &b.find, &b.rep, &b.pattern, b.start, b.digits);
                        (o, n)
                    })
                    .collect();
                let dup = |n: &str| names.iter().filter(|x| x.1 == n).count() > 1;
                let (changed, clash) = (names.iter().filter(|x| x.0 != x.1).count(), names.iter().any(|x| dup(&x.1)));
                ui.horizontal(|ui| {
                    ui.label(format!("{}개 중 {changed}개가 바뀝니다", names.len()));
                    if clash {
                        ui.colored_label(Color32::from_rgb(190, 40, 0), "같은 이름이 생깁니다 (빨간 줄)");
                    }
                    if ui.add_enabled(changed > 0 && !clash, egui::Button::new("바꾸기")).clicked() {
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
                                if dup(n) {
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
                            changed |= ui.add(egui::TextEdit::singleline(exts).desired_width(260.0)).changed();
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
                .with_inner_size([600.0, 420.0]),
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
                            let r = ui.add(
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
                        ui.label(
                            egui::RichText::new(format!("찾는 곳: {}", f.root.display()))
                                .size(11.0)
                                .color(Color32::GRAY),
                        );
                        let mut status = format!("{}개 찾음", f.results.len());
                        if f.running {
                            status += " · 찾는 중…";
                        }
                        if f.limit {
                            status += &format!(" · {}개에서 멈췄습니다", f.limit_n);
                        }
                        ui.horizontal(|ui| {
                            ui.label(status);
                            if f.limit
                                && !f.running
                                && ui
                                    .button("이어서 더 찾기")
                                    .on_hover_text("한도를 늘려 처음부터 다시 찾습니다")
                                    .clicked()
                            {
                                acts.push(Act::FindMore);
                            }
                            if !f.skipped.is_empty() {
                                ui.colored_label(
                                    Color32::from_rgb(170, 50, 0),
                                    format!("접근하지 못한 폴더 {}개 (결과에서 빠짐)", f.skipped.len()),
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
                                    let p = &f.results[i];
                                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                                    if resp.hovered() {
                                        ui.painter().rect_filled(r, 0.0, Color32::from_rgb(240, 247, 255));
                                    }
                                    let name = p.file_name().unwrap_or_default().to_string_lossy();
                                    let wn = (r.width() * 0.4).max(120.0);
                                    text(
                                        ui,
                                        Rect::from_min_size(r.min, vec2(wn - 6.0, ROW_H)),
                                        Pos2::new(r.min.x + 4.0, r.center().y),
                                        Align2::LEFT_CENTER,
                                        &name,
                                        Color32::from_rgb(20, 20, 20),
                                    );
                                    text(
                                        ui,
                                        r,
                                        Pos2::new(r.min.x + wn, r.center().y),
                                        Align2::LEFT_CENTER,
                                        &p.parent().map(|q| q.to_string_lossy().into_owned()).unwrap_or_default(),
                                        Color32::GRAY,
                                    );
                                    if resp
                                        .on_hover_text("두 번 누르면 그 폴더로 이동해 이 항목을 선택")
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
        if start && !f.query.trim().is_empty() {
            f.cancel.store(true, Ordering::Relaxed);
            f.cancel = Arc::new(AtomicBool::new(false));
            f.results.clear();
            f.skipped.clear();
            f.limit = false;
            f.running = true;
            let (tx, rx) = channel();
            f.rx = Some(rx);
            let (root, q, cancel, c2, lim) = (f.root.clone(), f.query.clone(), f.cancel.clone(), ctx.clone(), f.limit_n);
            std::thread::spawn(move || extra::find(root, q, cancel, lim, tx, move || c2.request_repaint()));
        }
    }
}

const PRESET_NAMES: [&str; 6] = [
    "1창",
    "2창 (좌우)",
    "2창 (상하)",
    "3창 (좌 1 + 우 2)",
    "3창 (가로로 나란히)",
    "4창 (2×2)",
];
/// 배치 모양을 그린 단추
fn preset_icon(ui: &mut egui::Ui, kind: usize) -> egui::Response {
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

fn to_rect(r: R) -> Rect {
    Rect::from_min_size(Pos2::new(r.x, r.y), vec2(r.w, r.h))
}
fn text(ui: &egui::Ui, clip: Rect, pos: Pos2, anchor: Align2, s: &str, color: Color32) {
    ui.painter()
        .with_clip_rect(clip)
        .text(pos, anchor, s, FontId::proportional(FONT), color);
}
fn small_btn(ui: &mut egui::Ui, label: &str, tip: &str, on: bool) -> bool {
    ui.add_enabled(on, egui::Button::new(label).frame(false).min_size(vec2(20.0, 20.0)))
        .on_hover_text(tip)
        .clicked()
}

#[derive(Clone, Copy, PartialEq)]
enum Ic {
    Refresh,
    Rename,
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
/// 직접 그린 아이콘 단추 (글꼴에 없는 기호에 기대지 않음)
fn icon(ui: &mut egui::Ui, kind: Ic, tip: &str, sense: Sense) -> egui::Response {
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

impl eframe::App for App {
    fn on_exit(&mut self) {
        self.save_state();
    }
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        raw.events.append(&mut self.inject);
        if raw.viewport_id == egui::ViewportId::ROOT {
            let tabs = &mut self.tabs_in;
            raw.events.retain(|e| match e {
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
        self.receive();
        self.icons.budget = 8;
        self.ops_done(&ctx);
        self.background();
        self.auto_refresh(&ctx);
        let mut acts: Vec<Act> = vec![];
        self.keys(&ctx, &mut acts);

        // 맨 위 줄: 배치 단추
        let full = ui.available_rect_before_wrap();
        ui.painter().rect_filled(full, 0.0, Color32::from_rgb(205, 210, 216));
        let top = Rect::from_min_size(full.min, vec2(full.width(), 30.0));
        ui.painter().rect_filled(top, 0.0, Color32::from_rgb(243, 243, 243));
        let mut bar = ui.new_child(
            UiBuilder::new()
                .max_rect(top.shrink2(vec2(6.0, 1.0)))
                .layout(Layout::right_to_left(Align::Center))
                .id_salt("top"),
        );
        bar.spacing_mut().item_spacing.x = 2.0;
        for kind in (0..6usize).rev() {
            if preset_icon(&mut bar, kind).clicked() {
                acts.push(Act::Preset(kind));
            }
        }
        let mut left = ui.new_child(
            UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    top.min + vec2(4.0, 3.0),
                    Pos2::new(top.max.x - 190.0, top.max.y - 2.0),
                ))
                .layout(Layout::left_to_right(Align::Center))
                .id_salt("menu"),
        );
        {
            let ui = &mut left;
            let mi = menu_item;
            egui::MenuBar::new().ui(ui, |ui| {
                let a = self.active;
                let mr = ui
                    .menu_button("파일(F)", |ui| {
                        if mi(ui, "창 복제 (N-dir 를 하나 더 열기)", "") {
                            acts.push(Act::Run(0));
                        }
                        ui.menu_button("상태 열기 (*.ndir)", |ui| {
                            if self.layouts.is_empty() {
                                ui.label("저장한 상태가 없습니다");
                            }
                            for f in &self.layouts {
                                if mi(ui, &f.file_stem().unwrap_or_default().to_string_lossy(), "") {
                                    acts.push(Act::LayoutLoad(f.clone()));
                                }
                            }
                            if mi(ui, "상태 파일 폴더 열기 (다른 PC 로 옮길 때)", "") {
                                acts.push(Act::LayoutFolder);
                            }
                        });
                        if mi(ui, "현재 상태 저장… (*.ndir)", "") {
                            acts.push(Act::LayoutAsk);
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
                        ui.menu_button("목록 내보내기", |ui| {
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
                if self.alt_menu == Some('F') {
                    self.alt_menu = None;
                    egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&mr));
                }
                let mr = ui
                    .menu_button("편집(E)", |ui| {
                        if mi(ui, "창 옮기기·창 닫기 되돌리기", "Ctrl+Z") {
                            acts.push(Act::Undo);
                        }
                        ui.separator();
                        if mi(ui, "모두 선택", "Ctrl+A") {
                            acts.push(Act::SelectAll);
                        }
                        if mi(ui, "선택 반전", "Ctrl+Shift+A") {
                            acts.push(Act::InvertSel);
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
                if self.alt_menu == Some('E') {
                    self.alt_menu = None;
                    egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&mr));
                }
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
                        ui.menu_button("저장한 배치 불러오기", |ui| {
                            if self.layouts.is_empty() {
                                ui.label("저장한 배치가 없습니다");
                            }
                            for f in &self.layouts {
                                if mi(ui, &f.file_stem().unwrap_or_default().to_string_lossy(), "") {
                                    acts.push(Act::LayoutLoad(f.clone()));
                                }
                            }
                        });
                        ui.menu_button("저장한 배치 삭제", |ui| {
                            if self.layouts.is_empty() {
                                ui.label("저장한 배치가 없습니다");
                            }
                            for f in &self.layouts {
                                if mi(ui, &f.file_stem().unwrap_or_default().to_string_lossy(), "") {
                                    acts.push(Act::LayoutDel(f.clone()));
                                }
                            }
                        });
                    })
                    .response;
                if self.alt_menu == Some('L') {
                    self.alt_menu = None;
                    egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&mr));
                }
                let mr = ui
                    .menu_button("즐겨찾기(A)", |ui| {
                        if mi(ui, "지금 폴더를 즐겨찾기에 추가", "Ctrl+D") {
                            acts.push(Act::FavAdd);
                        }
                        ui.add_enabled_ui(!self.favorites.is_empty(), |ui| {
                            ui.menu_button("즐겨찾기에서 빼기", |ui| {
                                for (i, f) in self.favorites.iter().enumerate() {
                                    if mi(ui, &f.to_string_lossy(), "") {
                                        acts.push(Act::FavDel(i));
                                    }
                                }
                            });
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
                if self.alt_menu == Some('A') {
                    self.alt_menu = None;
                    egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&mr));
                }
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
                            ui.menu_button("       정렬 기준 (지금 쓰는 창)", |ui| {
                                sort_menu(ui, a, so, &mut acts);
                            });
                            ui.menu_button("       보기 방식 (지금 쓰는 창)", |ui| {
                                for (v, l) in [(0u8, "자세히"), (1, "큰 아이콘")] {
                                    if mi(ui, &chk(view == v, l), "") {
                                        acts.push(Act::ViewMode(a, v));
                                    }
                                }
                            });
                        }
                        ui.menu_button("       열 표시", |ui| {
                            for (k, l) in ["수정한 날짜", "종류", "크기"].iter().enumerate() {
                                if mi(ui, &chk(self.show_cols[k], l), "") {
                                    acts.push(Act::ToggleCol(k));
                                }
                            }
                        });
                        if mi(ui, "폴더 크기 계산 (지금 쓰는 창)", "Ctrl+F9") {
                            acts.push(Act::FolderSizes);
                        }
                        ui.menu_button("       필터", |ui| {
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
                                ui.menu_button("저장한 필터 지우기", |ui| {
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
                        ui.menu_button("       새로 만들기", |ui| {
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
                if self.alt_menu == Some('V') {
                    self.alt_menu = None;
                    egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&mr));
                }
                let mr = ui
                    .menu_button("추가 기능(X)", |ui| {
                        if mi(ui, &chk(self.ontop, "N-dir 를 항상 위에"), "") {
                            acts.push(Act::OnTop);
                        }
                        ui.menu_button("       시작할 때 창 배치", |ui| {
                            if mi(ui, &chk(self.start < 0, "마지막으로 쓰던 상태 그대로"), "") {
                                acts.push(Act::StartMode(-1));
                            }
                            for k in 0..6i8 {
                                if mi(ui, &chk(self.start == k, &format!("항상 {}", PRESET_NAMES[k as usize])), "") {
                                    acts.push(Act::StartMode(k));
                                }
                            }
                        });
                        ui.menu_button("       글자 크기", |ui| {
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
                if self.alt_menu == Some('X') {
                    self.alt_menu = None;
                    egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&mr));
                }
                let mr = ui
                    .menu_button("이동(G)", |ui| {
                        let h = home();
                        for (label, p) in [
                            ("바탕화면", h.join("Desktop")),
                            ("문서", h.join("Documents")),
                            ("다운로드", h.join("Downloads")),
                        ] {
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
                if self.alt_menu == Some('G') {
                    self.alt_menu = None;
                    egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&mr));
                }
                let mr = ui
                    .menu_button("정보(H)", |ui| {
                        if mi(ui, "단축키 보기", "F1") {
                            acts.push(Act::Help);
                        }
                        if mi(ui, "N-dir 정보", "") {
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
                if self.alt_menu == Some('H') {
                    self.alt_menu = None;
                    egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&mr));
                }
            });
            if self.running > 0 {
                let prog = self
                    .ctl
                    .as_ref()
                    .map(|c| (c.done.load(Ordering::Relaxed), c.total.load(Ordering::Relaxed)))
                    .filter(|p| p.1 > 0);
                ui.label(match prog {
                    Some((d, t)) => format!("작업 중… {d}/{t}"),
                    None => "작업 중…".to_string(),
                });
                if self.ctl.is_some()
                    && ui
                        .small_button("취소")
                        .on_hover_text("지금 하던 항목까지만 하고 멈춥니다. 남은 것은 원래 자리에 그대로 있습니다")
                        .clicked()
                {
                    acts.push(Act::CancelOp);
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            }
            if let Some(n) = &self.notice {
                if n.retry.is_some() && ui.small_button("남은 것만 다시 시도").clicked() {
                    acts.push(Act::Retry);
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
        if self.preview {
            self.preview_ui(ui, Rect::from_min_max(Pos2::new(outer.max.x - pv_w, outer.min.y), outer.max));
        }
        if self.show_tree {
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
        for (pid, r) in rects {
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
                self.tree_ui(ui, r, &mut acts, Some(pid));
            }
        }

        // 파일을 끌어다 놓기: 폴더 줄 위면 그 폴더로, 아니면 그 창의 폴더로. Ctrl 을 누르면 복사, 다른 드라이브면 복사, 그 밖에는 이동
        if let Some(files) = self.file_drag.clone() {
            let (pos, down, ctrl) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.modifiers.command));
            let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_os_string());
            let target = drop_to.clone().filter(|t| {
                files.iter().all(|f| f.parent() != Some(t.as_path()) || ctrl) && !files.iter().any(|f| t.starts_with(f))
            });
            let copy = ctrl
                || target
                    .as_ref()
                    .map_or(false, |t| files.first().map_or(false, |f| root(f) != root(t)));
            if down {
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
        // 탐색기에서 끌어다 놓은 파일: 마우스가 있는 창(없으면 활성 창)의 폴더로 복사
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        let (lay, dropped): (Vec<PathBuf>, Vec<PathBuf>) = dropped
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
        if self.skip_drop.map_or(false, |t| t.elapsed().as_secs_f32() < 2.0) && !dropped.is_empty() {
            self.skip_drop = None;
        } else if !dropped.is_empty() {
            // 어느 창에 놓았는지: Windows 는 끄는 동안 마우스 위치가 전달되지 않아 직접 물어봄
            #[cfg(windows)]
            let at = win::cursor_in_window().map(|(x, y)| Pos2::new(x, y) / ctx.pixels_per_point());
            #[cfg(not(windows))]
            let at: Option<Pos2> = None;
            let target = at
                .and_then(|p| self.zones.iter().find(|(r, _)| r.contains(p)).map(|z| z.1.clone()))
                .or_else(|| drop_to.clone())
                .or_else(|| self.cur_dir(self.active))
                .filter(|d| d != Path::new(fsx::PC));
            if let Some(t) = target {
                let root = |p: &Path| p.components().next().map(|c| c.as_os_str().to_os_string());
                let files: Vec<PathBuf> = dropped
                    .into_iter()
                    .filter(|f| f.parent() != Some(t.as_path()) && !t.starts_with(f))
                    .collect();
                // 탐색기와 같은 규칙: 같은 드라이브면 이동, 다른 드라이브면 복사 (Ctrl 을 누르고 있으면 복사)
                let copy = ctx.input(|i| i.modifiers.command) || files.first().map_or(true, |f| root(f) != root(&t));
                if !files.is_empty() {
                    self.run_transfer(&ctx, files, t, !copy, None);
                }
            }
        }
        self.zones = zones;
        self.windows_ui(&ctx, &mut acts);
        for a in acts {
            let a = match a {
                Act::CloseTab(p, usize::MAX) => Act::CloseTab(p, self.panes.get(&p).map_or(0, |pp| pp.cur)),
                Act::DupTab(p, usize::MAX) => Act::DupTab(p, self.panes.get(&p).map_or(0, |pp| pp.cur)),
                x => x,
            };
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
                    "sizes" => self.apply(&ctx, Act::FolderSizes),
                    "help" => self.apply(&ctx, Act::Help),
                    "find" => {
                        self.apply(&ctx, Act::FindOpen);
                        if let Some(f) = &mut self.find {
                            f.query = arg.to_string();
                            f.running = true;
                            let (tx, rx) = channel();
                            f.rx = Some(rx);
                            let (root, q, cancel, c2) = (f.root.clone(), f.query.clone(), f.cancel.clone(), ctx.clone());
                            std::thread::spawn(move || {
                                extra::find(root, q, cancel, FIND_LIMIT, tx, move || c2.request_repaint())
                            });
                        }
                    }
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
                    "panetree" => self.apply(&ctx, Act::PaneTree(a)),
                    "open" => self.apply(&ctx, Act::Open(home().join(arg))),
                    "colors" => self.apply(&ctx, Act::ColorsOpen),
                    "nexttab" => self.apply(&ctx, Act::NextTab(1)),
                    "nextpane" => self.apply(&ctx, Act::NextPane(1)),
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
                    self.notice.as_ref().map_or("", |n| n.text.as_str())
                );
            }
        }
    }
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

fn pane_ui(ui: &mut egui::Ui, pid: PaneId, rect: Rect, pane: &mut Pane, active: bool, acts: &mut Vec<Act>, px: Px) {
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
                let hm = home();
                for (label, d) in [
                    ("바탕화면", hm.join("Desktop")),
                    ("문서", hm.join("Documents")),
                    ("다운로드", hm.join("Downloads")),
                ] {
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
    let mut x = tabs.min.x;
    for i in 0..pane.tabs.len() {
        let cur = i == pane.cur;
        let show_x = !tight || cur;
        let w = match (cap2, tight) {
            (None, _) => nat[i],
            (Some(c), false) => nat[i].min(c),
            (Some(c), true) => {
                if cur {
                    nat[i].min(c + xw)
                } else {
                    (nat[i] - xw).min(c)
                }
            }
        };
        let r = Rect::from_min_size(Pos2::new(x, tabs.min.y), vec2(w, tabs.height()));
        x += w;
        if r.min.x > tabs.max.x - 28.0 {
            break;
        }
        let resp = ui
            .interact(r, ui.scope_id().with((pid, "tab", pane.tabs[i].id)), Sense::click())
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
        }
        resp.context_menu(|ui| {
            if ui.button("탭 복제").clicked() {
                acts.push(Act::DupTab(pid, i));
                ui.close();
            }
            if ui.button("탭 닫기").clicked() {
                acts.push(Act::CloseTab(pid, i));
                ui.close();
            }
            if ui.button("다른 탭 모두 닫기").clicked() {
                acts.push(Act::CloseOthers(pid, i));
                ui.close();
            }
            if ui.button("닫은 탭 다시 열기").clicked() {
                acts.push(Act::Activate(pid));
                acts.push(Act::ReopenTab(pid));
                ui.close();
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
    // 이 창에 딸린 폴더 트리를 켜 두었으면 목록 왼쪽을 내어 줌 (그리는 것은 바깥에서)
    let tw = if pane.tree && inner.width() > 260.0 {
        (inner.width() * 0.4).min(200.0)
    } else {
        0.0
    };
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
    // 열: 이름 | 수정한 날짜 | 종류 | 크기 — 좁으면 종류, 날짜, 크기 순으로 숨김
    let wd = inner.width() - tw - 14.0;
    let mut cols: Vec<(u8, &str, f32)> = vec![
        (0, "이름", 0.0),
        (3, "수정한 날짜", pane.colw[0]),
        (2, "종류", pane.colw[1]),
        (1, "크기", pane.colw[2]),
    ];
    for (k, c) in [(0usize, 3u8), (1, 2), (2, 1)] {
        if !cols_on[k] {
            cols.retain(|x| x.0 != c);
        }
    }
    for drop in [2u8, 3, 1] {
        if wd - cols.iter().map(|c| c.2).sum::<f32>() < 130.0 {
            cols.retain(|c| c.0 != drop);
        }
    }
    cols[0].2 = (wd - cols.iter().map(|c| c.2).sum::<f32>()).max(60.0);
    let sort = pane.tab().sort;
    p.rect_filled(hdr, 0.0, Color32::from_rgb(247, 247, 247));
    p.hline(
        hdr.x_range(),
        hdr.max.y - 0.5,
        Stroke::new(1.0, Color32::from_rgb(220, 220, 220)),
    );
    let mut cx = hdr.min.x;
    for (col, title, w) in &cols {
        let cr = Rect::from_min_size(Pos2::new(cx, hdr.min.y), vec2(*w, hdr.height()));
        cx += w;
        let resp = ui.interact(cr, ui.scope_id().with((pid, "col", *col)), Sense::click());
        if resp.hovered() {
            p.rect_filled(cr, 0.0, Color32::from_rgb(232, 240, 248));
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
            ui,
            cr,
            Pos2::new(cr.min.x + 5.0, cr.center().y),
            Align2::LEFT_CENTER,
            &format!("{title}{mark}"),
            Color32::from_rgb(60, 60, 60),
        );
        p.vline(
            cr.max.x - 0.5,
            cr.y_range(),
            Stroke::new(1.0, Color32::from_rgb(225, 225, 225)),
        );
        if resp.clicked() {
            acts.push(Act::SortBy(pid, *col));
        }
        if *col != 0 {
            // 열 왼쪽 경계를 끌어 너비 조절 (창마다 따로 기억)
            let k = match *col {
                3 => 0,
                2 => 1,
                _ => 2,
            };
            let gr = Rect::from_min_max(Pos2::new(cr.min.x - 3.0, cr.min.y), Pos2::new(cr.min.x + 3.0, cr.max.y));
            let g = ui.interact(gr, ui.scope_id().with((pid, "colw", k)), Sense::drag());
            if g.hovered() || g.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if g.dragged() {
                pane.colw[k] = (pane.colw[k] - g.drag_delta().x).clamp(46.0, 320.0);
            }
            if g.double_clicked() {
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
    let mut sa = egui::ScrollArea::vertical()
        .id_salt((pid, tab_id))
        .auto_shrink([false, false]);
    // 보기 방식: 자세히(한 줄에 하나) 또는 큰 아이콘(한 줄에 여러 칸)
    let tile = pane.view == 1;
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
    let out = sa.show_rows(&mut lu, th, nrows, |ui, range| {
        let t = pane.tab();
        for row in range {
            let (rr, _) = ui.allocate_exact_size(vec2(ui.available_width(), th), Sense::hover());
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
                let resp = ui.interact(r, ui.scope_id().with((pid, tab_id, "it", vi)), Sense::click_and_drag());
                let resp = if tile { resp.on_hover_text(&e.name) } else { resp };
                let selected = t.sel.contains(&e.path);
                if resp.drag_started() && rename.is_none() {
                    acts.push(Act::DragFiles(pid, e.path.clone()));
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
                                .font(FontId::proportional(FONT))
                                .margin(vec2(2.0, 1.0)),
                        );
                        if rn.focus {
                            resp.request_focus();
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
                for (col, _, w) in cols.iter().filter(|_| !tile) {
                    let cr = Rect::from_min_size(Pos2::new(cx, r.min.y), vec2(*w - 4.0, ROW_H));
                    cx += w;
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
                            let editing = active && rename.as_ref().map_or(false, |r| r.path == e.path);
                            if editing {
                                let rn = rename.as_mut().unwrap();
                                let er = Rect::from_min_max(Pos2::new(cr.min.x + 20.0, cr.min.y), cr.max);
                                let resp = ui.put(
                                    er,
                                    egui::TextEdit::singleline(&mut rn.text)
                                        .font(FontId::proportional(FONT))
                                        .margin(vec2(3.0, 1.0)),
                                );
                                if rn.focus {
                                    resp.request_focus();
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
                            let s = if e.dir {
                                "파일 폴더".to_string()
                            } else if e.ext.is_empty() {
                                "파일".to_string()
                            } else {
                                format!("{} 파일", e.ext.to_uppercase())
                            };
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
                }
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
                    it(ui, "삭제(휴지통)", "Del", Act::Delete);
                    ui.menu_button("새로 만들기", |ui| {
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
                        it(ui, "Windows 메뉴 더 보기…", "", Act::ShellMenu);
                    }
                });
            }
        }
        // 빈 곳을 오른쪽 단추로 눌렀을 때
        let rest = ui.allocate_response(vec2(ui.available_width(), ui.available_height().max(24.0)), Sense::click());
        if rest.clicked() || rest.secondary_clicked() {
            acts.push(Act::Activate(pid));
            t.sel.clear();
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
                it(ui, "Windows 메뉴 더 보기… (이 폴더)", "", Act::ShellMenu);
            }
            it(ui, "폴더 크기 계산", "Ctrl+F9", Act::FolderSizes);
            ui.separator();
            it(ui, "이 창에 폴더 트리 보이기 / 숨기기", "", Act::PaneTree(pid));
            it(ui, "이 폴더를 즐겨찾기에 추가", "Ctrl+D", Act::FavAdd);
            it(ui, "이 폴더의 속성", "", Act::Props);
        });
    });
    {
        let t = pane.tab();
        t.scroll_off = out.state.clamped_offset().y;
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
    // 2.5 와 같은 구성: 상태 · 필터 · 새 폴더 · 이름 바꾸기 · 잘라내기 · 복사 · 붙여넣기 · 삭제. 좁아지면 필터 → 이름 바꾸기 → 새 폴더 → 잘라내기 → 복사 → 붙여넣기 → 삭제 순으로 숨김
    let fw = foot.width();
    let filter_on = !pane.filter.is_empty() || *focus == Some((pid, 2));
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
    let order = [5usize, 4, 3, 2, 1, 0]; // 왼쪽부터: 새 폴더, 이름 바꾸기, 잘라내기, 복사, 붙여넣기, 삭제
    let mut vis = [false; 6];
    for (i, b) in btns.iter().enumerate() {
        if fw >= b.3 + 21.0 + 46.0 {
            vis[i] = true;
            shown += 21.0;
        }
    }
    for i in [0usize, 1, 2, 3, 4, 5] {
        let _ = order;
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
    if filter_on || fw >= shown + 110.0 + 70.0 {
        let fr = f
            .add(
                egui::TextEdit::singleline(&mut pane.filter)
                    .hint_text("필터")
                    .desired_width((fw - shown - 70.0).clamp(40.0, 104.0))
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
    let status = if busy {
        "읽는 중…".to_string()
    } else if nsel > 0 {
        format!("{total}개 항목 · {nsel}개 선택 ({})", fsx::human(size))
    } else {
        format!("{total}개 항목")
    };
    let status = if !busy && pane.tab().unread > 0 {
        format!("{status} · {}개는 읽지 못함", pane.tab().unread)
    } else {
        status
    };
    f.with_layout(Layout::left_to_right(Align::Center), |f| {
        f.add(egui::Label::new(egui::RichText::new(status).size(11.5).color(Color32::from_rgb(50, 50, 50))).truncate());
    });

    p.rect_stroke(
        rect,
        0.0,
        Stroke::new(if active { 2.0 } else { 1.0 }, if active { GREEN } else { LINE }),
        StrokeKind::Inside,
    );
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
    std::thread::spawn(fsx::clean_zip_temp);
    eframe::run_native(
        "N-dir",
        opt,
        Box::new(|cc| {
            fonts(&cc.egui_ctx);
            Ok(Box::new(App::new()))
        }),
    )
}
