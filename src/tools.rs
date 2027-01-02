//! 도구 창 넷: 조건으로 선택, 저장 공간 분석, 중복 파일 찾기, 폴더 비교. 오래 걸리는 일은 다른 스레드에서 한다
use super::*;
use crate::zone::{Why, Zone};
use std::collections::HashSet;
use std::sync::Mutex;

/// 다른 스레드에서 도는 일 하나
struct Job<T, P> {
    rx: Receiver<T>,
    cancel: Arc<AtomicBool>,
    prog: Arc<P>,
}
impl<T: Send + 'static, P: Default + Send + Sync + 'static> Job<T, P> {
    fn start(ctx: &egui::Context, f: impl FnOnce(&AtomicBool, &P) -> T + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let (cancel, prog) = (Arc::new(AtomicBool::new(false)), Arc::new(P::default()));
        let (c, p, ctx) = (cancel.clone(), prog.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(f(&c, &p));
            ctx.request_repaint();
        });
        Job { rx, cancel, prog }
    }
    fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
/// 끝났으면 결과를 꺼내고 자리를 비운다
fn take<T, P>(j: &mut Option<Job<T, P>>) -> Option<T> {
    let r = j.as_ref()?.rx.try_recv().ok()?;
    *j = None;
    Some(r)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum PickMode {
    New,
    Add,
    Sub,
}
pub(crate) struct PickWin {
    pub cond: pick::Cond,
    mode: PickMode,
    focus: bool,
}
pub(crate) struct UsageWin {
    pub root: Option<PathBuf>,
    pub tab: u8,
    pub at: usize, // 폴더별 용량에서 보고 있는 폴더
    old: usize,
    job: Option<Job<(usage::Usage, Option<&'static str>), usage::Prog>>,
    got: Option<usage::Usage>,
    space: Option<(u64, u64)>,
    began: std::time::Instant,
    /// 휴지통으로 보낼 수 없는 자리면 그 까닭
    only: Option<&'static str>,
    /// 삭제 추천에서 보고 있는 까닭과 고른 파일
    why: Option<Why>,
    pick: HashSet<PathBuf>,
    confirm: bool,
    since: Option<std::time::Instant>,
    del: Option<Sent>,
    msg: String,
}
pub(crate) struct DupWin {
    pub root: Option<PathBuf>,
    pub opt: dups::Opt,
    job: Option<Job<dups::Found, dups::Prog>>,
    got: Option<dups::Found>,
    rows: Vec<(usize, Option<usize>)>,
    pub confirm: bool,
    /// 확인 화면이 뜬 시각. 단추를 빠르게 두 번 눌러 확인을 건너뛰지 않도록 잠깐은 실행 단추를 막는다
    since: Option<std::time::Instant>,
    check: Option<Job<dups::Checked, dups::Prog>>,
    del: Option<Sent>, // 휴지통으로 보내는 중
    /// 지우지 않고 찾기만 하는 까닭
    only: Arc<Mutex<Option<&'static str>>>,
    msg: String,
}
pub(crate) struct CmpWin {
    left: Option<PathBuf>,
    right: Option<PathBuf>,
    deep: bool,
    job: Option<Job<diff::Diff, std::sync::atomic::AtomicUsize>>,
    got: Option<diff::Diff>,
    /// 결과를 낸 두 폴더 (그 뒤에 고르는 폴더를 바꿔도 복사는 이 폴더로)
    of: (PathBuf, PathBuf),
    pub tab: diff::Kind,
    pub confirm: bool,
    /// 확인 화면이 뜬 시각. 단추를 빠르게 두 번 눌러 확인을 건너뛰지 않도록 잠깐은 실행 단추를 막는다
    since: Option<std::time::Instant>,
    copying: Option<(Arc<ops::Ctl>, Arc<AtomicBool>)>,
    room: Option<u64>,
}
#[derive(Default)]
pub(crate) struct Tools {
    pub pick: Option<PickWin>,
    pub usage: Option<UsageWin>,
    pub dups: Option<DupWin>,
    pub cmp: Option<CmpWin>,
    pub typed: pick::Typed,
    drives: Arc<Mutex<Vec<PathBuf>>>,
}

const GRAY: Color32 = Color32::from_rgb(110, 110, 110);
const INK: Color32 = Color32::from_rgb(20, 20, 20);
const RED: Color32 = Color32::from_rgb(180, 40, 0);
const HOVER: Color32 = Color32::from_rgb(240, 247, 255);

fn note(ui: &mut egui::Ui, s: impl Into<String>) {
    ui.label(egui::RichText::new(s).size(11.5).color(GRAY));
}
fn date(t: i64) -> String {
    if t <= 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp(t, 0)
        .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}
/// 한 줄을 칸으로 나눠 씀. 너비가 0 이하인 칸은 남는 자리를 차지한다
fn cells(ui: &egui::Ui, r: Rect, cols: &[(f32, Align, &str, Color32)]) {
    let fixed: f32 = cols.iter().map(|c| c.0.max(0.0)).sum();
    let mut x = r.min.x;
    for (w, al, s, col) in cols {
        let w = if *w <= 0.0 { (r.width() - fixed).max(20.0) } else { *w };
        let c = Rect::from_min_size(Pos2::new(x, r.min.y), vec2((w - 8.0).max(0.0), r.height()));
        let (pos, an) = match al {
            Align::Max => (Pos2::new(c.max.x, c.center().y), Align2::RIGHT_CENTER),
            _ => (Pos2::new(c.min.x, c.center().y), Align2::LEFT_CENTER),
        };
        text(ui, c, pos, an, s, *col);
        x += w;
    }
}
/// 목록 줄 앞의 네모 칸. 줄 높이를 바꾸지 않도록 직접 그린다. 눌렸으면 true
fn tick(ui: &egui::Ui, r: Rect, n: usize, on: bool, live: bool) -> bool {
    let hit = Rect::from_min_size(r.min, vec2(20.0, r.height()));
    let sense = if live { Sense::click() } else { Sense::hover() };
    let resp = ui.interact(hit, ui.scope_id().with(("tick", n)), sense);
    let b = Rect::from_center_size(hit.center(), vec2(12.0, 12.0));
    let ink = Color32::from_gray(if live { 90 } else { 185 });
    let fill = if live && resp.hovered() {
        Color32::from_rgb(225, 236, 247)
    } else {
        Color32::WHITE
    };
    ui.painter().rect(b, 2.0, fill, Stroke::new(1.0, ink), StrokeKind::Inside);
    if on {
        let (c, st) = (b.center(), Stroke::new(1.6, Color32::from_rgb(0, 110, 90)));
        ui.painter().line_segment([c + vec2(-3.0, 0.0), c + vec2(-1.0, 2.8)], st);
        ui.painter().line_segment([c + vec2(-1.0, 2.8), c + vec2(3.4, -2.8)], st);
    }
    resp.clicked()
}
/// 목록의 한 줄. 마우스가 올라가면 옅게 칠함
fn row(ui: &mut egui::Ui) -> (Rect, egui::Response) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 0.0, HOVER);
    }
    (r.shrink2(vec2(4.0, 0.0)), resp)
}
fn list(ui: &mut egui::Ui, id: &str, n: usize, below: f32, add: impl FnMut(&mut egui::Ui, usize)) {
    let mut add = add;
    let h = (ui.available_height() - below).max(ROW_H * 3.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .max_height(h)
        .show_rows(ui, ROW_H, n, |ui, range| {
            for i in range {
                add(ui, i);
            }
        });
}
/// 어느 폴더를 볼지 고르는 줄: 지금 창의 폴더, 드라이브
fn place(
    ui: &mut egui::Ui,
    root: &Option<PathBuf>,
    here: &Option<PathBuf>,
    drives: &Mutex<Vec<PathBuf>>,
    on: bool,
) -> Option<PathBuf> {
    let mut go = None;
    ui.horizontal(|ui| {
        ui.add_enabled_ui(on, |ui| {
            if ui
                .add_enabled(here.is_some() && here != root, egui::Button::new("지금 창의 폴더로"))
                .clicked()
            {
                go = here.clone();
            }
            ui.menu_button("드라이브 고르기", |ui| {
                let v = drives.lock().map(|v| v.clone()).unwrap_or_default();
                if v.is_empty() {
                    menu_note(ui, "드라이브를 찾는 중입니다");
                }
                for d in v {
                    if menu_item(ui, &d.to_string_lossy(), "") {
                        go = Some(d);
                    }
                }
            });
        });
        let t = root.as_ref().map_or("폴더나 드라이브를 골라 주세요".into(), |r| {
            r.to_string_lossy().into_owned()
        });
        ui.add(egui::Label::new(egui::RichText::new(&t).strong()).truncate())
            .on_hover_text(t);
    });
    go
}
/// 읽지 못한 곳이 있으면 빨간 글씨로 알림
fn unread(ui: &mut egui::Ui, v: &[PathBuf], missed: usize) {
    if v.is_empty() && missed == 0 {
        return;
    }
    let s = if v.is_empty() {
        format!("읽지 못한 항목 {missed}개는 빠져 있습니다")
    } else {
        format!("읽을 수 없는 곳 {}개는 빠져 있습니다", v.len() + missed)
    };
    ui.colored_label(RED, s).on_hover_text(
        v.iter()
            .take(30)
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n"),
    );
}
fn real(p: Option<PathBuf>) -> Option<PathBuf> {
    p.filter(|d| d.as_path() != Path::new(fsx::PC))
}
#[cfg(target_os = "macos")]
const SYSTEM_ONLY: &str =
    "macOS나 앱이 쓰는 폴더(앱, 사진 보관함 등)라 찾기만 합니다. 여기 있는 파일을 지우면 앱이나 보관함이 안 열릴 수 있습니다.";
#[cfg(not(target_os = "macos"))]
const SYSTEM_ONLY: &str =
    "Windows나 프로그램이 쓰는 폴더라 찾기만 합니다. 여기 있는 파일을 지우면 프로그램이 안 열릴 수 있습니다.";
/// 이 폴더의 중복 파일을 지우지 않고 찾기만 하는 까닭 (지워도 되면 None)
#[cfg(windows)]
fn find_only(p: &Path) -> Option<&'static str> {
    let full = std::fs::canonicalize(p).unwrap_or(p.to_path_buf());
    if win::on_google_drive(p) || win::on_google_drive(&full) {
        Some("Google Drive의 파일은 내용을 확인하려면 모두 내려받아야 해서, 크기가 같은 파일만 보여 줍니다.")
    } else if win::is_remote(p) || win::is_remote(&full) || !win::is_fixed(p) || !win::is_fixed(&full) {
        Some("네트워크 드라이브와 USB 메모리에는 휴지통이 없어 찾기만 합니다.")
    } else if dups::in_system(p) || dups::in_system(&full) {
        Some(SYSTEM_ONLY)
    } else {
        None
    }
}
#[cfg(target_os = "macos")]
fn find_only(p: &Path) -> Option<&'static str> {
    let full = std::fs::canonicalize(p).unwrap_or(p.to_path_buf());
    let has = |s: &str| full.components().any(|c| c.as_os_str() == s);
    if has("CloudStorage") || has("Mobile Documents") {
        // 앞이 Google 이면 start() 가 내용을 읽지 않는다
        Some("Google Drive·iCloud 같은 클라우드의 파일은 내용을 확인하려면 모두 내려받아야 해서, 크기가 같은 파일만 보여 줍니다.")
    } else if full.starts_with("/Volumes") || !on_local_disk(&full) {
        Some("네트워크 드라이브와 외장 디스크·USB 메모리에서는 휴지통으로 가지 않고 바로 지워질 수 있어 찾기만 합니다.")
    } else if dups::in_system(p) || dups::in_system(&full) {
        Some(SYSTEM_ONLY)
    } else {
        None
    }
}
/// 네트워크로 연결한 폴더가 아닌가 (알 수 없으면 아니라고 본다)
#[cfg(target_os = "macos")]
fn on_local_disk(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
        return false;
    };
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    unsafe { libc::statfs(c.as_ptr(), &mut st) == 0 && st.f_flags & libc::MNT_LOCAL as u32 != 0 }
}
#[cfg(not(any(windows, target_os = "macos")))]
fn find_only(p: &Path) -> Option<&'static str> {
    dups::in_system(p).then_some(SYSTEM_ONLY)
}
#[cfg(windows)]
fn space(p: &Path) -> Option<(u64, u64)> {
    win::disk_free(p)
}
#[cfg(not(windows))]
fn space(_p: &Path) -> Option<(u64, u64)> {
    None
}

const HOLD: f32 = 0.7;
/// 확인 화면이 뜬 때를 적어 두고, 단추가 풀릴 때 화면을 다시 그리게 한다
fn hold(ctx: &egui::Context, on: bool, since: &mut Option<std::time::Instant>) {
    if !on {
        *since = None;
    } else if since.is_none() {
        *since = Some(std::time::Instant::now());
    }
    if on && !ready(*since) {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
}
fn ready(since: Option<std::time::Instant>) -> bool {
    since.is_some_and(|t| t.elapsed().as_secs_f32() >= HOLD)
}

impl UsageWin {
    fn new(root: Option<PathBuf>) -> Self {
        UsageWin {
            root,
            tab: SUM,
            at: 0,
            old: 0,
            job: None,
            got: None,
            space: None,
            began: std::time::Instant::now(),
            only: None,
            why: None,
            pick: Default::default(),
            confirm: false,
            since: None,
            del: None,
            msg: String::new(),
        }
    }
    fn start(&mut self, ctx: &egui::Context) {
        if let Some(j) = &self.job {
            j.stop();
        }
        let Some(r) = self.root.clone() else { return };
        (self.got, self.at) = (None, 0);
        (self.why, self.confirm) = (None, false);
        self.pick.clear();
        self.msg.clear();
        self.began = std::time::Instant::now();
        self.space = r.parent().is_none().then(|| space(&r)).flatten();
        self.job = Some(Job::start(ctx, move |c, p| {
            let u = usage::measure(&r, index::now(), c, p);
            (u, find_only(&r))
        }));
    }
}
impl UsageWin {
    fn picked(&self) -> Vec<dups::Stamp> {
        let v = self.got.iter().flat_map(|u| &u.tips).flat_map(|t| &t.items);
        v.filter(|x| self.pick.contains(&x.path))
            .map(|x| dups::Stamp {
                path: x.path.clone(),
                size: x.size,
                mtime: x.mtime,
            })
            .collect()
    }
    /// 고른 파일을 휴지통으로 보내기 시작한다
    fn send(&mut self, ctx: &egui::Context) {
        let v = self.picked();
        self.confirm = false;
        self.msg.clear();
        self.del = Some(send_to_bin(ctx, v));
    }
}
type Sent = Job<(HashSet<PathBuf>, String), dups::Prog>;
/// 휴지통이 있는 자리의 파일만 다른 스레드에서 휴지통으로 보낸다 → (없어진 파일, 남은 파일이 있으면 그 까닭)
fn send_to_bin(ctx: &egui::Context, v: Vec<dups::Stamp>) -> Sent {
    Job::start(ctx, move |stop, p: &dups::Prog| {
        p.heads.store(v.len(), Ordering::Relaxed);
        // 고른 폴더 안에 따로 연결해 둔 네트워크 폴더 등이 있을 수 있으므로 파일이 있는 폴더마다 한 번 더 본다
        let mut seen = std::collections::HashMap::new();
        let mut place = |f: &Path| {
            let d = f.parent().unwrap_or(f);
            *seen.entry(d.to_path_buf()).or_insert_with(|| find_only(d).is_none())
        };
        let (mut ok, mut nobin) = (vec![], 0);
        for s in &v {
            if !place(&s.path) {
                nobin += 1;
            } else {
                ok.push(s.clone());
            }
        }
        #[cfg(windows)]
        let (ok, big) = dups::within(ok, win::bin_room);
        #[cfg(not(windows))]
        let (ok, big) = dups::within(ok, |_| u64::MAX);
        #[cfg(windows)]
        let send = win::trash_only;
        #[cfg(not(windows))]
        let send = |v: &[PathBuf]| {
            ops::to_trash_all(v);
        };
        let gone = dups::trash(&ok, stop, p, send);
        let left = ok.len() - gone.len();
        let why = [
            (left, "쓰는 중이거나, 그사이 바뀌었거나, 휴지통에 넣을 수 없거나, 중지해서"),
            (nobin, "휴지통이 없는 곳에 있어서"),
        ];
        let why = why
            .iter()
            .filter(|x| x.0 > 0)
            .map(|(n, w)| format!(" {w} {n}개는 그대로 두었습니다."));
        let mut why: String = why.collect();
        if big > 0 {
            why += &format!(
                " 휴지통에 남은 자리가 모자라 {big}개는 그대로 두었습니다. 휴지통을 비우고 다시 해 보고, 그래도 남으면 파일창에서 직접 지워 주세요."
            );
        }
        (gone, why)
    })
}
/// 휴지통이나 Windows 저장소 설정을 연다
fn open_place(what: &str) {
    #[cfg(windows)]
    let _ = crate::sys::tool("explorer.exe").arg(what).spawn();
    #[cfg(target_os = "macos")]
    if let Some(h) = std::env::var_os("HOME") {
        let _ = what;
        let _ = std::process::Command::new("open").arg(Path::new(&h).join(".Trash")).spawn();
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = what;
}

impl DupWin {
    fn new(root: Option<PathBuf>) -> Self {
        DupWin {
            root,
            // 작은 파일은 수가 많아 오래 걸리고, 지워도 자리가 거의 나지 않는다
            opt: dups::Opt {
                min: 100 << 10,
                ..Default::default()
            },
            job: None,
            got: None,
            rows: vec![],
            confirm: false,
            since: None,
            check: None,
            del: None,
            only: Default::default(),
            msg: String::new(),
        }
    }
    pub(crate) fn start(&mut self, ctx: &egui::Context, ix: Option<Arc<index::Index>>) {
        let Some(r) = self.root.clone() else { return };
        self.got = None;
        self.rows.clear();
        self.msg.clear();
        self.confirm = false;
        let (opt, only) = (self.opt.clone(), self.only.clone());
        self.job = Some(Job::start(ctx, move |c, p| {
            let why = find_only(&r);
            if let Ok(mut o) = only.lock() {
                *o = why;
            }
            let opt = dups::Opt {
                all_cloud: opt.all_cloud || why.is_some_and(|w| w.starts_with("Google")),
                ..opt
            };
            dups::find(&r, &opt, ix.as_deref(), c, p)
        }));
    }
    fn flatten(&mut self) {
        self.rows.clear();
        for (g, x) in self.got.iter().flat_map(|f| f.groups.iter().enumerate()) {
            self.rows.push((g, None));
            self.rows.extend((0..x.items.len()).map(|i| (g, Some(i))));
        }
    }
    pub(crate) fn keep_one(&mut self, newest: bool) {
        for g in self.got.iter_mut().flat_map(|f| f.groups.iter_mut()) {
            g.keep_one(newest);
        }
    }
    /// 지우기 전 마지막 확인을 시작한다
    pub(crate) fn check(&mut self, ctx: &egui::Context) {
        let Some(f) = &self.got else { return };
        let jobs: Vec<(Vec<PathBuf>, Vec<PathBuf>)> = f
            .groups
            .iter()
            .filter(|g| g.sure && g.items.iter().any(|x| x.pick))
            .map(|g| {
                let part = |on: bool| g.items.iter().filter(|x| x.pick == on).map(|x| x.path.clone()).collect();
                (part(false), part(true))
            })
            .collect();
        let total: u64 = f
            .groups
            .iter()
            .map(|g| g.size * g.items.iter().filter(|x| x.pick).count() as u64)
            .sum();
        self.confirm = false;
        self.check = Some(Job::start(ctx, move |c, p: &dups::Prog| {
            p.total.store(total, Ordering::Relaxed);
            dups::verify(&jobs, c, p)
        }));
    }
}
impl CmpWin {
    fn new() -> Self {
        CmpWin {
            left: None,
            right: None,
            deep: true,
            job: None,
            got: None,
            of: Default::default(),
            tab: diff::Kind::Left,
            confirm: false,
            since: None,
            copying: None,
            room: None,
        }
    }
    pub(crate) fn start(&mut self, ctx: &egui::Context) {
        let (Some(a), Some(b)) = (self.left.clone(), self.right.clone()) else {
            return;
        };
        (self.got, self.confirm) = (None, false);
        self.of = (a.clone(), b.clone());
        let deep = self.deep;
        self.job = Some(Job::start(ctx, move |c, p| diff::compare(&a, &b, deep, c, p)));
    }
    /// 복사 방향: (보내는 폴더, 받는 폴더)
    fn way(&self) -> (PathBuf, PathBuf) {
        if self.tab == diff::Kind::Right {
            (self.of.1.clone(), self.of.0.clone())
        } else {
            (self.of.0.clone(), self.of.1.clone())
        }
    }
    pub(crate) fn mark(&mut self, on: bool) {
        for r in self.got.iter_mut().flat_map(|d| d.rows.iter_mut()) {
            if r.kind == self.tab {
                r.on = on;
            }
        }
    }
}

/// 도구 창에서 부르는 동작
pub(crate) enum ToolAct {
    PickOpen,
    PickGo,
    UsageOpen,
    UsageGone(HashSet<PathBuf>, String),
    DupsOpen,
    DupsDelete(Vec<dups::Stamp>),
    DupsGone(HashSet<PathBuf>, String), // 휴지통으로 보내기가 끝남 (없어진 파일, 남은 파일의 까닭)
    CmpOpen,
    CmpCopy,
    Type(String),
}

impl Tools {
    /// 드라이브 목록은 느릴 수 있어(끊긴 네트워크 드라이브) 다른 스레드에서 읽는다
    pub(crate) fn read_drives(&self, ctx: &egui::Context) {
        let (d, c) = (self.drives.clone(), ctx.clone());
        std::thread::spawn(move || {
            let v = crate::tasks::all_drives();
            if let Ok(mut g) = d.lock() {
                *g = v;
            }
            c.request_repaint();
        });
    }
}
impl App {
    /// 없어진 파일이 있던 폴더를 다시 읽는다
    fn reload_parents(&mut self, ctx: &egui::Context, gone: &HashSet<PathBuf>) {
        let dirs = gone.iter().filter_map(|f| f.parent().map(Path::to_path_buf));
        let dirs: Vec<PathBuf> = dirs.collect::<BTreeSet<_>>().into_iter().collect();
        self.reload_dirs(ctx, &dirs, &[]);
    }
    /// 도구 창의 단추와 메뉴가 부르는 동작
    pub(crate) fn tool_act(&mut self, ctx: &egui::Context, a: ToolAct) {
        let here = real(self.cur_dir(self.active));
        let front = |id: &str| ctx.send_viewport_cmd_to(egui::ViewportId::from_hash_of(id), egui::ViewportCommand::Focus);
        if matches!(a, ToolAct::UsageOpen | ToolAct::DupsOpen) {
            self.tools.read_drives(ctx);
        }
        match a {
            ToolAct::PickOpen => {
                match &mut self.tools.pick {
                    Some(p) => p.focus = true,
                    None => {
                        self.tools.pick = Some(PickWin {
                            cond: Default::default(),
                            mode: PickMode::New,
                            focus: true,
                        })
                    }
                }
                front("ndir-pick");
            }
            ToolAct::PickGo => {
                let hits = self.pick_hits();
                let Some(mode) = self.tools.pick.as_ref().map(|p| p.mode) else {
                    return;
                };
                if let (Ok(v), Some(pp)) = (hits, self.panes.get_mut(&self.active)) {
                    let t = pp.tab();
                    let paths = v.iter().map(|&i| t.entries[t.shown[i]].path.clone());
                    match mode {
                        PickMode::New => t.sel = paths.collect(),
                        PickMode::Add => t.sel.extend(paths.collect::<Vec<_>>()),
                        PickMode::Sub => {
                            for p in paths.collect::<Vec<_>>() {
                                t.sel.remove(&p);
                            }
                        }
                    }
                    if mode != PickMode::Sub {
                        if let Some(&i) = v.first() {
                            (t.anchor, t.cursor, t.want) = (Some(i), Some(i), Some(i));
                        }
                    }
                    self.notice = Some(Notice {
                        text: format!("{}개를 선택했습니다", t.sel.len()),
                        bad: false,
                        retry: None,
                    });
                }
                self.tools.pick = None;
            }
            ToolAct::UsageOpen => {
                if self.tools.usage.is_none() {
                    let mut u = UsageWin::new(here);
                    u.start(ctx);
                    self.tools.usage = Some(u);
                }
                front("ndir-usage");
            }
            ToolAct::DupsOpen => {
                if self.tools.dups.is_none() {
                    self.tools.dups = Some(DupWin::new(here));
                }
                front("ndir-dups");
            }
            ToolAct::DupsDelete(v) => {
                self.no_undo("휴지통으로 보내기");
                if let Some(d) = &mut self.tools.dups {
                    d.del = Some(send_to_bin(ctx, v));
                }
            }
            ToolAct::UsageGone(gone, left) => {
                self.no_undo("휴지통으로 보내기");
                if let Some(w) = &mut self.tools.usage {
                    let size = w.got.as_mut().map_or(0, |u| u.moved(&gone));
                    w.pick.retain(|p| !gone.contains(p));
                    w.msg = format!(
                        "{}개({})를 휴지통으로 옮겼습니다. 휴지통을 비우면 남은 공간이 늘어납니다.",
                        gone.len(),
                        fsx::human(size)
                    );
                    w.msg += &left;
                }
                self.reload_parents(ctx, &gone);
            }
            ToolAct::DupsGone(gone, left) => {
                if let Some(d) = &mut self.tools.dups {
                    let mut freed = 0;
                    if let Some(f) = &mut d.got {
                        for g in &mut f.groups {
                            let n = g.items.len();
                            g.items.retain(|x| !gone.contains(&x.path));
                            freed += g.size * (n - g.items.len()) as u64;
                        }
                        f.groups.retain(|g| g.items.len() > 1);
                    }
                    d.flatten();
                    let s = format!("{}개({})를 지웠습니다.", gone.len(), fsx::human(freed));
                    d.msg = format!("{s}{left} {}", d.msg);
                }
                self.reload_parents(ctx, &gone);
            }
            ToolAct::CmpOpen => {
                if self.tools.cmp.is_none() {
                    let mut c = CmpWin::new();
                    let v = self.cmp_places();
                    // 보이는 창 둘의 폴더를 먼저 고른다. 셋 이상이면 지금 쓰는 창과 그다음 창
                    let ids = self.tree.pane_list();
                    let k = ids.iter().position(|p| *p == self.active).unwrap_or(0);
                    let two = if ids.len() == 2 {
                        [Some(0), Some(1)]
                    } else {
                        [Some(k), (ids.len() > 2).then(|| (k + 1) % ids.len())]
                    };
                    let at = |i: Option<usize>| i.and_then(|i| real(self.cur_dir(ids[i])));
                    (c.left, c.right) = (at(two[0]), at(two[1]));
                    if c.right.is_none() || c.right == c.left {
                        c.right = v.into_iter().find(|p| Some(p) != c.left.as_ref());
                    }
                    if ids.len() == 2 && c.left.is_some() && c.right.is_some() {
                        c.start(ctx);
                    }
                    self.tools.cmp = Some(c);
                }
                front("ndir-cmp");
            }
            ToolAct::CmpCopy => {
                let Some(c) = &mut self.tools.cmp else { return };
                let Some(d) = &c.got else { return };
                let items: Vec<(PathBuf, bool)> = d
                    .rows
                    .iter()
                    .filter(|r| r.kind == c.tab && r.on)
                    .map(|r| (r.rel.clone(), r.dir))
                    .collect();
                if items.is_empty() || !matches!(c.tab, diff::Kind::Left | diff::Kind::Right) {
                    return;
                }
                let (from, to) = c.way();
                let ctl = Arc::new(ops::Ctl::default());
                let end = Arc::new(AtomicBool::new(false));
                c.confirm = false;
                c.copying = Some((ctl.clone(), end.clone()));
                self.running += 1;
                self.ctl = Some(ctl.clone());
                self.ctls.push(ctl.clone());
                let (tx, ctx) = (self.op_tx.clone(), ctx.clone());
                std::thread::spawn(move || {
                    let out = diff::copy(&from, &to, &items, &ctl);
                    let _ = tx.send(OpDone {
                        cut: None,
                        what: "복사(폴더 비교)",
                        dest: Some(to),
                        out,
                    });
                    end.store(true, Ordering::Relaxed);
                    ctx.request_repaint();
                });
            }
            ToolAct::Type(s) => {
                if let Some(pp) = self.panes.get_mut(&self.active) {
                    let t = pp.tab();
                    let names: Vec<&str> = t.shown.iter().map(|&i| t.entries[i].name.as_str()).collect();
                    if let Some(i) = self.tools.typed.push(&s, &names, t.cursor, std::time::Instant::now()) {
                        t.sel = [t.entries[t.shown[i]].path.clone()].into_iter().collect();
                        (t.anchor, t.cursor, t.want) = (Some(i), Some(i), Some(i));
                    }
                }
            }
        }
    }
    /// 비교할 수 있는 폴더: 열려 있는 모든 탭의 폴더 (보이는 창의 것 먼저)
    fn cmp_places(&self) -> Vec<PathBuf> {
        let ids = self.tree.pane_list();
        let mut v: Vec<PathBuf> = ids.iter().filter_map(|p| real(self.cur_dir(*p))).collect();
        for p in ids.iter().filter_map(|p| self.panes.get(p)) {
            v.extend(p.tabs.iter().filter_map(|t| real(Some(t.path.clone()))));
        }
        let mut seen = std::collections::HashSet::new();
        v.retain(|p| seen.insert(p.clone()));
        v
    }
    /// 조건에 맞는 줄 (지금 창에 보이는 것 가운데)
    fn pick_hits(&self) -> Result<Vec<usize>, String> {
        let Some(p) = &self.tools.pick else { return Ok(vec![]) };
        let r = p.cond.read(chrono::Local::now().date_naive())?;
        let Some(pp) = self.panes.get(&self.active) else {
            return Ok(vec![]);
        };
        let t = &pp.tabs[pp.cur.min(pp.tabs.len() - 1)];
        Ok((0..t.shown.len()).filter(|&i| r.hit(&t.entries[t.shown[i]])).collect())
    }

    pub(crate) fn tools_ui(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        self.pick_ui(ctx, acts);
        self.usage_ui(ctx, acts);
        self.dups_ui(ctx, acts);
        self.cmp_ui(ctx, acts);
    }

    fn pick_ui(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let hits = self.pick_hits();
        let (mut sum, mut n, mut now) = (0u64, 0usize, 0usize);
        let mut where_ = String::new();
        if let Some(pp) = self.panes.get(&self.active) {
            let t = &pp.tabs[pp.cur.min(pp.tabs.len() - 1)];
            where_ = t.path.to_string_lossy().into_owned();
            now = t.sel.len();
            if let Ok(v) = &hits {
                n = v.len();
                sum = v
                    .iter()
                    .map(|&i| &t.entries[t.shown[i]])
                    .filter(|e| !e.dir)
                    .map(|e| e.size)
                    .sum();
            }
        }
        let Some(p) = &mut self.tools.pick else { return };
        let (mut open, mut go, mut cancel) = (true, false, false);
        subwin(ctx, "ndir-pick", "조건으로 선택", [560.0, 270.0], &mut open, |ui| {
            ui.add(egui::Label::new(egui::RichText::new(format!("대상: {where_}")).size(11.5).color(GRAY)).truncate());
            ui.add_space(4.0);
            egui::Grid::new("pick").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                let c = &mut p.cond;
                ui.label("이름");
                ui.horizontal(|ui| {
                    let hint = if c.regex {
                        "예: ^2026.*보고"
                    } else {
                        "예: *.jpg;*.pdf  또는  보고서"
                    };
                    let r = field(ui, egui::TextEdit::singleline(&mut c.name).desired_width(280.0).hint_text(hint));
                    if std::mem::take(&mut p.focus) {
                        r.request_focus();
                    }
                    ui.checkbox(&mut c.regex, "정규식");
                });
                ui.end_row();
                ui.label("크기");
                ui.horizontal(|ui| {
                    field(ui, egui::TextEdit::singleline(&mut c.min).desired_width(70.0));
                    ui.label("MB 이상");
                    ui.add_space(8.0);
                    field(ui, egui::TextEdit::singleline(&mut c.max).desired_width(70.0));
                    ui.label("MB 이하");
                });
                ui.end_row();
                ui.label("수정한 날짜");
                ui.horizontal(|ui| {
                    for (w, l) in [
                        (pick::When::Any, "모두"),
                        (pick::When::Today, "오늘"),
                        (pick::When::Days(7), "최근 7일"),
                        (pick::When::Days(30), "최근 30일"),
                        (pick::When::Range, "직접 입력"),
                    ] {
                        ui.radio_value(&mut c.when, w, l);
                    }
                });
                ui.end_row();
                if c.when == pick::When::Range {
                    ui.label("");
                    ui.horizontal(|ui| {
                        field(
                            ui,
                            egui::TextEdit::singleline(&mut c.from)
                                .desired_width(90.0)
                                .hint_text("2026-12-01"),
                        );
                        ui.label("부터");
                        ui.add_space(8.0);
                        field(
                            ui,
                            egui::TextEdit::singleline(&mut c.to)
                                .desired_width(90.0)
                                .hint_text("2026-12-28"),
                        );
                        ui.label("까지");
                    });
                    ui.end_row();
                }
                ui.label("선택 방법");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut p.mode, PickMode::New, "새로 선택");
                    ui.radio_value(&mut p.mode, PickMode::Add, "지금 선택에 추가");
                    ui.radio_value(&mut p.mode, PickMode::Sub, "지금 선택에서 빼기");
                });
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut c.dirs, "폴더도 선택 (이름과 날짜 조건만)");
                ui.end_row();
            });
            ui.separator();
            ui.horizontal(|ui| {
                match &hits {
                    Ok(_) if n > 0 => {
                        ui.label(egui::RichText::new(format!("조건에 맞는 항목 {n}개, {}", fsx::human(sum))).strong());
                    }
                    Ok(_) => {
                        ui.label("조건에 맞는 항목이 없습니다");
                    }
                    Err(e) => {
                        ui.colored_label(GRAY, e);
                    }
                }
                if now > 0 {
                    note(ui, format!("(지금 {now}개 선택됨)"));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("취소").clicked() {
                        cancel = true;
                    }
                    let l = match p.mode {
                        PickMode::New => "선택",
                        PickMode::Add => "추가",
                        PickMode::Sub => "빼기",
                    };
                    go = ui.add_enabled(n > 0, egui::Button::new(l)).clicked()
                        || (n > 0 && ui.input(|i| i.key_pressed(Key::Enter)));
                });
            });
        });
        if go {
            acts.push(Act::Tool(ToolAct::PickGo));
        } else if !open || cancel {
            self.tools.pick = None;
        }
    }

    fn usage_ui(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let here = real(self.cur_dir(self.active));
        let drives = self.tools.drives.clone();
        let Some(w) = &mut self.tools.usage else { return };
        if let Some((u, only)) = take(&mut w.job) {
            w.only = only;
            w.space = u.root.parent().is_none().then(|| space(&u.root)).flatten();
            w.got = Some(u);
        }
        if let Some((gone, left)) = take(&mut w.del) {
            acts.push(Act::Tool(ToolAct::UsageGone(gone, left)));
        }
        hold(ctx, w.confirm, &mut w.since);
        if w.job.is_some() || w.del.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let (mut open, mut start, mut send) = (true, false, false);
        subwin(ctx, "ndir-usage", "저장 공간 분석", [820.0, 540.0], &mut open, |ui| {
            if w.confirm {
                usage_confirm(ui, w, &mut send);
                return;
            }
            if let Some(p) = place(ui, &w.root, &here, &drives, w.del.is_none()) {
                w.root = Some(p);
                start = true;
            }
            ui.horizontal(|ui| {
                if let Some(j) = &w.job {
                    if ui.button("중지").clicked() {
                        j.stop();
                    }
                    ui.spinner();
                    let done = j.prog.bytes.load(Ordering::Relaxed);
                    // 드라이브 전체를 볼 때는 쓴 공간을 알고 있어 얼마나 남았는지 어림할 수 있다
                    let rest = w.space.map_or(String::new(), |(free, all)| {
                        let used = all.saturating_sub(free);
                        let left = dups::left_text(w.began.elapsed().as_secs_f64(), done, used);
                        format!(" / {}{left}", fsx::human(used))
                    });
                    ui.label(format!(
                        "읽는 중… 파일 {}개, {}{rest}",
                        j.prog.files.load(Ordering::Relaxed),
                        fsx::human(done)
                    ));
                    return;
                }
                if ui
                    .add_enabled(w.root.is_some() && w.del.is_none(), egui::Button::new("다시 계산"))
                    .clicked()
                {
                    start = true;
                }
                if let Some(u) = &w.got {
                    ui.label(format!("파일 {}개, 모두 {}", u.nodes[0].files, fsx::human(u.nodes[0].size)));
                    if let Some((free, all)) = w.space {
                        note(ui, format!("드라이브 {} 중 남은 공간 {}", fsx::human(all), fsx::human(free)));
                    }
                    if u.stopped {
                        ui.colored_label(RED, "중지해서 일부만 계산했습니다");
                    }
                    if u.cloud > 0 {
                        note(ui, format!("온라인 전용 {}개는 제외", u.cloud))
                    }
                    unread(ui, &u.unread, u.missed);
                }
            });
            ui.separator();
            let Some(u) = &w.got else { return };
            ui.horizontal(|ui| {
                for (k, l) in [
                    (SUM, "요약"),
                    (TIP, "삭제 추천"),
                    (1, "내 큰 파일"),
                    (3, "오래된 파일"),
                    (2, "유형별 비중"),
                    (0, "폴더별 용량"),
                ] {
                    ui.selectable_value(&mut w.tab, k, l);
                }
            });
            ui.add_space(4.0);
            let bar = |ui: &egui::Ui, r: Rect, x: f32, share: f32| {
                let b = Rect::from_min_size(Pos2::new(r.min.x + x, r.min.y + 4.0), vec2(120.0, r.height() - 8.0));
                ui.painter().rect_filled(b, 2.0, Color32::from_rgb(232, 236, 240));
                let f = Rect::from_min_size(b.min, vec2(120.0 * share.clamp(0.0, 1.0), b.height()));
                ui.painter().rect_filled(f, 2.0, Color32::from_rgb(90, 150, 205));
            };
            let part = |a: u64, b: u64| if b == 0 { 0.0 } else { a as f32 / b as f32 };
            match w.tab {
                SUM => {
                    let mut to = None;
                    usage_sum(ui, u, w.space, &mut to);
                    if let Some(t) = to {
                        w.tab = t;
                    }
                }
                TIP => usage_tips(ui, u, &mut w.why, &mut w.pick, &mut w.confirm, &w.del, w.only, &w.msg, acts),
                0 => {
                    let n = &u.nodes[w.at.min(u.nodes.len() - 1)];
                    let mut to = None;
                    ui.horizontal(|ui| {
                        if ui.add_enabled(w.at != 0, egui::Button::new("상위 폴더")).clicked() {
                            to = Some(n.parent);
                        }
                        if ui.button("활성 창에서 열기").clicked() {
                            acts.push(Act::Nav(self.active, n.path.clone()));
                        }
                        ui.add(egui::Label::new(format!("{}  ({})", n.path.display(), fsx::human(n.size))).truncate());
                    });
                    ui.add_space(4.0);
                    let extra = (n.own_files > 0) as usize;
                    list(ui, "usage-dirs", n.kids.len() + extra, 22.0, |ui, i| {
                        let (r, resp) = row(ui);
                        let (name, size, files, bad, col) = match n.kids.get(i) {
                            Some(&k) => {
                                let c = &u.nodes[k];
                                let name = c.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                                match zone_name(c.zone) {
                                    Some(z) => (format!("{name}  ({z})"), c.size, c.files, c.bad, GRAY),
                                    None => (name, c.size, c.files, c.bad, INK),
                                }
                            }
                            None => ("(이 폴더 바로 아래 파일)".to_string(), n.own, n.own_files, false, GRAY),
                        };
                        let p = part(size, n.size);
                        let x = r.width() - 330.0;
                        bar(ui, r, x, p);
                        cells(
                            ui,
                            Rect::from_min_max(r.min, Pos2::new(r.min.x + x, r.max.y)),
                            &[(0.0, Align::Min, &name, col)],
                        );
                        cells(
                            ui,
                            Rect::from_min_max(Pos2::new(r.min.x + x + 124.0, r.min.y), r.max),
                            &[
                                (50.0, Align::Max, &format!("{:.1}%", p * 100.0), GRAY),
                                (74.0, Align::Max, &fsx::human(size), INK),
                                (0.0, Align::Max, &format!("{files}개{}", if bad { " +?" } else { "" }), GRAY),
                            ],
                        );
                        if let Some(&k) = n.kids.get(i) {
                            let resp = if bad {
                                resp.on_hover_text("읽을 수 없는 곳이 있어 실제로는 더 클 수 있습니다")
                            } else {
                                resp
                            };
                            if resp.clicked() {
                                to = Some(k);
                            }
                        }
                    });
                    if let Some(k) = to {
                        w.at = k;
                    }
                    note(
                        ui,
                        "폴더를 누르면 그 안을 보여 줍니다. 파일 크기를 더한 값이라 디스크 사용량과 조금 다를 수 있습니다.",
                    );
                }
                2 => {
                    list(ui, "usage-kinds", u.kinds.len(), 22.0, |ui, i| {
                        let k = &u.kinds[i];
                        let (r, resp) = row(ui);
                        let p = part(k.size, u.of(Zone::Mine));
                        bar(ui, r, 90.0, p);
                        let ex = |n: usize| {
                            k.exts
                                .iter()
                                .take(n)
                                .map(|(e, s)| format!("{} {}", if e.is_empty() { "확장자 없음" } else { e }, fsx::human(*s)))
                                .collect::<Vec<_>>()
                        };
                        cells(
                            ui,
                            r,
                            &[
                                (214.0, Align::Min, k.name, INK),
                                (50.0, Align::Max, &format!("{:.1}%", p * 100.0), GRAY),
                                (80.0, Align::Max, &fsx::human(k.size), INK),
                                (90.0, Align::Max, &format!("{}개", k.files), GRAY),
                                (0.0, Align::Min, &ex(6).join(", "), GRAY),
                            ],
                        );
                        resp.on_hover_text(ex(30).join("\n"));
                    });
                    note(
                        ui,
                        "내 파일만 센 값입니다. 줄에 마우스를 올리면 확장자별 크기를 볼 수 있습니다.",
                    );
                }
                t => {
                    let v = if t == 1 {
                        note(ui, format!("내 파일 가운데 가장 큰 {}개", u.big.len()));
                        &u.big
                    } else {
                        ui.horizontal(|ui| {
                            for k in 0..3 {
                                ui.radio_value(&mut w.old, k, format!("{}년 넘게 고치지 않음", k + 1));
                            }
                            let o = &u.old[w.old];
                            note(ui, format!("모두 {}개, {}", o.0, fsx::human(o.1)));
                        });
                        &u.old[w.old].2
                    };
                    files_ui(ui, "usage-files", v, &u.root, 22.0, acts);
                    note(
                        ui,
                        format!(
                            "두 번 누르면 활성 창에서 그 파일을 보여 줍니다. 큰 것부터 {}개까지 나오고, 시스템·프로그램 파일은 뺐습니다.",
                            usage::TOP
                        ),
                    );
                }
            }
        });
        if start {
            w.start(ctx);
        }
        if send {
            w.send(ctx);
        }
        if !open {
            if let Some(j) = &w.job {
                j.stop();
            }
            if let Some(j) = &w.del {
                j.stop();
            }
            self.tools.usage = None;
        }
    }

    fn dups_ui(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let here = real(self.cur_dir(self.active));
        let drives = self.tools.drives.clone();
        let Some(w) = &mut self.tools.dups else { return };
        if let Some(f) = take(&mut w.job) {
            w.got = Some(f);
            w.flatten();
        } else if let Some(groups) = w.job.as_ref().and_then(|j| j.prog.take_early()) {
            // 내용을 비교하는 동안 볼 후보. 끝나면 확인한 결과로 바뀐다
            w.got = Some(dups::Found {
                groups,
                guess: true,
                ..Default::default()
            });
            w.flatten();
        }
        // 확인이 막 끝난 순간에 누른 [중지]도 놓치지 않는다
        let halted = w.check.as_ref().is_some_and(|j| j.cancel.load(Ordering::Relaxed));
        if let Some(mut c) = take(&mut w.check) {
            if halted {
                c.ok.clear();
            }
            w.msg = match c.no.first() {
                _ if halted => "중지해서 아무것도 지우지 않았습니다.".into(),
                None => String::new(),
                Some((p, why)) => format!(
                    "확인에 걸려 남겨 둔 파일 {}개 ({}: {why})",
                    c.no.len(),
                    p.file_name().unwrap_or_default().to_string_lossy()
                ),
            };
            if !c.ok.is_empty() {
                acts.push(Act::Tool(ToolAct::DupsDelete(c.ok)));
            }
        }
        if let Some((gone, left)) = take(&mut w.del) {
            acts.push(Act::Tool(ToolAct::DupsGone(gone, left)));
        }
        hold(ctx, w.confirm, &mut w.since);
        if w.job.is_some() || w.check.is_some() || w.del.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let only = w.only.lock().ok().and_then(|o| *o);
        let busy = w.job.is_some() || w.check.is_some() || w.del.is_some();
        let (mut open, mut start, mut check) = (true, false, false);
        subwin(ctx, "ndir-dups", "중복 파일 찾기", [860.0, 560.0], &mut open, |ui| {
            if w.confirm {
                dups_confirm(ui, w, &mut check);
                return;
            }
            if let Some(p) = place(ui, &w.root, &here, &drives, !busy) {
                w.root = Some(p);
                w.got = None;
                w.rows.clear();
                w.msg.clear();
            }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    if ui.add_enabled(w.root.is_some(), egui::Button::new("찾기")).clicked() {
                        start = true;
                    }
                    ui.label("크기");
                    let names = [
                        (0u64, "모두"),
                        (100 << 10, "100 KB 이상"),
                        (1 << 20, "1 MB 이상"),
                        (10 << 20, "10 MB 이상"),
                        (100 << 20, "100 MB 이상"),
                    ];
                    let cur = names.iter().find(|x| x.0 == w.opt.min).map_or("모두", |x| x.1);
                    egui::ComboBox::from_id_salt("dup-min").selected_text(cur).show_ui(ui, |ui| {
                        for (v, l) in names {
                            ui.selectable_value(&mut w.opt.min, v, l);
                        }
                    });
                    ui.checkbox(&mut w.opt.same_name, "이름도 같은 것만");
                    ui.checkbox(&mut w.opt.dev, "개발 폴더도 찾기").on_hover_text(
                        "프로그램을 개발하는 폴더(package.json, .git 등이 있는 폴더)와 node_modules 같은 부품 폴더입니다.\n같은 파일이 자리마다 있어야 해서, 지우면 프로그램이 깨질 수 있습니다.",
                    );
                });
            });
            // 진행 상황은 길어질 수 있어 줄을 따로 쓴다
            ui.horizontal(|ui| {
                if let Some(j) = &w.del {
                    let halt = j.cancel.load(Ordering::Relaxed);
                    if ui.add_enabled(!halt, egui::Button::new("중지")).clicked() {
                        j.stop();
                    }
                    ui.spinner();
                    let n = |a: &std::sync::atomic::AtomicUsize| a.load(Ordering::Relaxed);
                    let (done, all) = (n(&j.prog.files), n(&j.prog.heads));
                    ui.label(format!(
                        "휴지통으로 보내는 중… {done} / {all}개{}",
                        j.prog.left(done as u64, all as u64)
                    ));
                }
                let j = w.job.as_ref().map(|j| (&j.cancel, &j.prog));
                if let Some((stop, p)) = j.or(w.check.as_ref().map(|j| (&j.cancel, &j.prog))) {
                    if ui.button("중지").clicked() {
                        stop.store(true, Ordering::Relaxed);
                    }
                    ui.spinner();
                    let (done, all) = (p.done.load(Ordering::Relaxed), p.total.load(Ordering::Relaxed));
                    ui.label(if w.check.is_some() {
                        format!(
                            "지우기 전에 다시 비교하는 중… {} / {}{}",
                            fsx::human(done),
                            fsx::human(all),
                            p.left(done, all)
                        )
                    } else if p.reading.load(Ordering::Relaxed) && all == 0 {
                        let n = |a: &std::sync::atomic::AtomicUsize| a.load(Ordering::Relaxed);
                        let (done, all) = (n(&p.headed), n(&p.heads));
                        format!(
                            "2/3 크기가 같은 파일을 비교하는 중… {done} / {all}개{}",
                            p.left(done as u64, all as u64)
                        )
                    } else if p.reading.load(Ordering::Relaxed) {
                        format!(
                            "3/3 내용을 끝까지 비교하는 중… {} / {}{}",
                            fsx::human(done),
                            fsx::human(all),
                            p.left(done, all)
                        )
                    } else {
                        // 전체 수는 색인에 있는 파일 수라 조금 다를 수 있다
                        let (done, all) = (p.files.load(Ordering::Relaxed), p.expect.load(Ordering::Relaxed));
                        if done < all {
                            format!(
                                "1/3 파일 목록을 읽는 중… {done} / 약 {all}개{}",
                                p.left(done as u64, all as u64)
                            )
                        } else {
                            format!("1/3 파일 목록을 읽는 중… {done}개")
                        }
                    });
                }
            });
            if let Some(s) = only {
                ui.colored_label(RED, s);
            }
            if !w.msg.is_empty() {
                ui.label(w.msg.trim());
            }
            ui.separator();
            let Some(f) = &mut w.got else {
                if !busy {
                    note(ui, "내용이 똑같은 파일을 찾아 묶음으로 보여 줍니다. 이름이 달라도 찾습니다.");
                    note(
                        ui,
                        if cfg!(target_os = "macos") {
                            "숨김 파일, 앱·사진 보관함, Library 같은 시스템 폴더는 찾지 않습니다."
                        } else {
                            "숨김 파일과 Windows·Program Files 같은 시스템 폴더는 찾지 않습니다."
                        },
                    );
                    note(
                        ui,
                        "크기를 '모두'로 바꾸면 100 KB보다 작은 파일도 찾지만, 파일이 많아 오래 걸립니다.",
                    );
                }
                return;
            };
            let sure = f.groups.iter().filter(|g| g.sure).count();
            let waste: u64 = f.groups.iter().map(dups::Group::waste).sum();
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(if f.guess {
                        format!("확인 전 후보 {}묶음", f.groups.len())
                    } else if sure == 0 {
                        format!("파일 {}개 가운데 내용이 같은 파일이 없습니다", f.files)
                    } else {
                        format!("{sure}묶음, 하나씩만 남기면 {} 확보", fsx::human(waste))
                    })
                    .strong(),
                );
                if f.guess {
                    note(ui, "크기가 같아 먼저 보여 줍니다. 내용까지 비교한 뒤에 고를 수 있습니다.");
                }
                if f.stopped {
                    ui.colored_label(RED, "중지해서 일부만 찾았습니다");
                }
                if f.cloud > 0 {
                    note(ui, format!("내용을 확인하지 못한 온라인 파일 {}개", f.cloud));
                }
                if !f.dev.is_empty() {
                    let t = format!("개발 폴더 {}곳 제외", f.dev.len());
                    ui.label(egui::RichText::new(t).size(11.5).color(GRAY)).on_hover_text(
                        f.dev
                            .iter()
                            .take(30)
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join("\n"),
                    );
                }
                unread(ui, &f.unread, f.missed);
            });
            let can = only.is_none() && !busy;
            if sure > 0 && only.is_none() {
                ui.add_enabled_ui(can, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("묶음마다 하나만 남기기:");
                        for (l, newest) in [("가장 최근 파일 남기기", true), ("가장 오래된 파일 남기기", false)]
                        {
                            if ui.button(l).clicked() {
                                f.groups.iter_mut().for_each(|g| g.keep_one(newest));
                            }
                        }
                        if ui.button("선택 모두 풀기").clicked() {
                            f.groups.iter_mut().flat_map(|g| &mut g.items).for_each(|x| x.pick = false);
                        }
                    });
                    note(ui, "수정한 날짜가 같으면 다운로드·임시 폴더가 아닌 곳의 파일을 남깁니다");
                });
            }
            ui.add_space(4.0);
            let mut full = false;
            let root = w.root.clone().unwrap_or_default();
            list(ui, "dups", w.rows.len(), 34.0, |ui, i| {
                let (g, it) = w.rows[i];
                let g = &mut f.groups[g];
                let Some(k) = it else {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
                    ui.painter().rect_filled(r, 0.0, Color32::from_rgb(232, 238, 244));
                    let s = if g.sure {
                        format!("같은 파일 {}개, 하나에 {}", g.items.len(), fsx::human(g.size))
                    } else if g.guess {
                        format!(
                            "크기가 같은 파일 {}개, 하나에 {} (확인 전)",
                            g.items.len(),
                            fsx::human(g.size)
                        )
                    } else {
                        format!(
                            "크기만 같음 {}개, 하나에 {} (온라인 전용 파일이 있어 내용은 확인 못 함)",
                            g.items.len(),
                            fsx::human(g.size)
                        )
                    };
                    let right = if g.sure {
                        format!("{} 확보 가능", fsx::human(g.waste()))
                    } else {
                        String::new()
                    };
                    cells(
                        ui,
                        r.shrink2(vec2(4.0, 0.0)),
                        &[(0.0, Align::Min, &s, INK), (130.0, Align::Max, &right, GRAY)],
                    );
                    return;
                };
                let (r, resp) = row(ui);
                let on = can && g.sure;
                let v = g.items[k].pick;
                if tick(ui, r, i, v, on) && !g.set(k, !v) {
                    full = true;
                }
                let x = &g.items[k];
                file_cells(
                    ui,
                    Rect::from_min_max(r.min + vec2(24.0, 0.0), r.max),
                    &x.path,
                    &root,
                    None,
                    x.mtime,
                );
                reveal(resp, &x.path, acts);
            });
            if full {
                w.msg = "한 묶음에서 하나는 남겨야 합니다.".into();
            }
            ui.add_space(6.0);
            let (n, sum) = f.groups.iter().fold((0, 0), |a, g| {
                let n = g.items.iter().filter(|x| x.pick).count();
                (a.0 + n, a.1 + n as u64 * g.size)
            });
            ui.horizontal(|ui| {
                if only.is_none() {
                    if ui
                        .add_enabled(can && n > 0, egui::Button::new("고른 파일을 휴지통으로…"))
                        .clicked()
                    {
                        w.confirm = true;
                    }
                    ui.label(format!("{n}개 선택, {}", fsx::human(sum)));
                }
                note(ui, "두 번 누르면 활성 창에서 그 파일을 보여 줍니다.");
            });
        });
        if start {
            w.start(ctx, self.index.clone());
        }
        if check {
            w.check(ctx);
        }
        if !open && w.del.is_none() {
            // 휴지통으로 보내는 중에는 닫지 않는다: 몇 개를 지웠는지 알려야 한다
            for c in [w.job.as_ref().map(|j| &j.cancel), w.check.as_ref().map(|j| &j.cancel)]
                .into_iter()
                .flatten()
            {
                c.store(true, Ordering::Relaxed);
            }
            self.tools.dups = None;
        }
    }

    fn cmp_ui(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        let places = self.cmp_places();
        let Some(w) = &mut self.tools.cmp else { return };
        if let Some(d) = take(&mut w.job) {
            // 처음 보여 줄 묶음: 내용이 있는 첫 묶음
            if !d.rows.iter().any(|r| r.kind == w.tab) {
                w.tab = diff::KINDS
                    .into_iter()
                    .find(|k| d.rows.iter().any(|r| r.kind == *k))
                    .unwrap_or(diff::Kind::Left);
            }
            w.got = Some(d);
        }
        hold(ctx, w.confirm, &mut w.since);
        let mut start = false;
        if w.copying.as_ref().is_some_and(|c| c.1.load(Ordering::Relaxed)) {
            w.copying = None;
            start = true; // 복사가 끝나면 다시 비교해 보여 준다
        }
        let busy = w.job.is_some() || w.copying.is_some();
        if busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let mut open = true;
        subwin(ctx, "ndir-cmp", "폴더 비교", [900.0, 580.0], &mut open, |ui| {
            if w.confirm {
                cmp_confirm(ui, w, acts);
                return;
            }
            let mut changed = false;
            ui.add_enabled_ui(!busy, |ui| {
                egui::Grid::new("cmp").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    for (l, p, id) in [("왼쪽", &mut w.left, "cmp-l"), ("오른쪽", &mut w.right, "cmp-r")] {
                        ui.label(l);
                        let t = p
                            .as_ref()
                            .map_or("폴더를 골라 주세요".into(), |p| p.to_string_lossy().into_owned());
                        egui::ComboBox::from_id_salt(id)
                            .width(ui.available_width().max(700.0).min(780.0))
                            .selected_text(t)
                            .truncate()
                            .show_ui(ui, |ui| {
                                for x in &places {
                                    let on = p.as_ref() == Some(x);
                                    if ui.selectable_label(on, x.to_string_lossy()).clicked() && !on {
                                        *p = Some(x.clone());
                                        changed = true;
                                    }
                                }
                            });
                        ui.end_row();
                    }
                });
            });
            if changed {
                w.got = None;
            }
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    let on = w.left.is_some() && w.right.is_some();
                    if ui.add_enabled(on, egui::Button::new("비교")).clicked() {
                        start = true;
                    }
                    if ui.checkbox(&mut w.deep, "하위 폴더까지").changed() {
                        w.got = None;
                    }
                });
                if let Some(j) = &w.job {
                    if ui.button("중지").clicked() {
                        j.stop();
                    }
                    ui.spinner();
                    ui.label(format!("비교하는 중… 파일 {}개", j.prog.load(Ordering::Relaxed)));
                } else if let Some((ctl, _)) = &w.copying {
                    if ui.button("복사 취소").clicked() {
                        ctl.cancel.store(true, Ordering::Relaxed);
                    }
                    ui.spinner();
                    ui.label(format!(
                        "복사하는 중… {} / {}개",
                        ctl.done.load(Ordering::Relaxed),
                        ctl.total.load(Ordering::Relaxed)
                    ));
                } else {
                    note(
                        ui,
                        "크기와 수정한 날짜만 비교하고 내용은 보지 않습니다. 비교할 폴더는 N-dir에 열려 있는 탭에서 고릅니다.",
                    );
                }
            });
            ui.separator();
            let Some(d) = &mut w.got else { return };
            if let Some(e) = &d.error {
                ui.colored_label(RED, e);
                return;
            }
            if d.stopped {
                ui.colored_label(RED, "비교를 중지했습니다. 다시 비교해 주세요.");
                return;
            }
            let count = |k| d.rows.iter().filter(|r| r.kind == k).count();
            ui.horizontal(|ui| {
                for k in diff::KINDS {
                    let l = match k {
                        diff::Kind::Left => "왼쪽에만",
                        diff::Kind::Right => "오른쪽에만",
                        diff::Kind::Differ => "크기·날짜 다름",
                        diff::Kind::Unknown => "확인 못 함",
                        diff::Kind::Same => "같음",
                    };
                    ui.selectable_value(&mut w.tab, k, format!("{l} {}", count(k)));
                }
                if d.temps > 0 {
                    note(ui, format!("임시 파일 {}개 제외", d.temps));
                }
            });
            ui.add_space(4.0);
            let one = matches!(w.tab, diff::Kind::Left | diff::Kind::Right);
            let v: Vec<usize> = (0..d.rows.len()).filter(|&i| d.rows[i].kind == w.tab).collect();
            if one && !v.is_empty() {
                let (mut on, mut off) = (false, false);
                ui.add_enabled_ui(!busy, |ui| {
                    ui.horizontal(|ui| {
                        on = ui.button("모두 고르기").clicked();
                        off = ui.button("모두 풀기").clicked();
                    });
                });
                if on || off {
                    v.iter().for_each(|&i| d.rows[i].on = on);
                }
                ui.add_space(4.0);
            }
            // 제목 줄
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
            ui.painter().rect_filled(r, 0.0, Color32::from_rgb(232, 238, 244));
            let r = r.shrink2(vec2(4.0, 0.0));
            if w.tab == diff::Kind::Unknown {
                cells(ui, r, &[(0.0, Align::Min, "이름", GRAY), (330.0, Align::Min, "까닭", GRAY)]);
            } else {
                cells(
                    ui,
                    r,
                    &[
                        (0.0, Align::Min, "이름", GRAY),
                        (72.0, Align::Max, "왼쪽 크기", GRAY),
                        (124.0, Align::Min, "  왼쪽 날짜", GRAY),
                        (76.0, Align::Max, "오른쪽 크기", GRAY),
                        (124.0, Align::Min, "  오른쪽 날짜", GRAY),
                    ],
                );
            }
            let (a, b) = w.of.clone();
            list(ui, "cmp", v.len(), 34.0, |ui, i| {
                let x = &mut d.rows[v[i]];
                let (r, resp) = row(ui);
                let mut left = r.min;
                if one {
                    if tick(ui, r, i, x.on, !busy) {
                        x.on = !x.on;
                    }
                    left.x += 24.0;
                }
                let r = Rect::from_min_max(left, r.max);
                let rel = x.rel.to_string_lossy();
                let name = match (x.dir && x.kind != diff::Kind::Unknown, rel.is_empty()) {
                    (true, _) => format!("{rel} (빈 폴더)"),
                    (_, true) => "(맨 위 폴더)".to_string(),
                    _ => rel.into_owned(),
                };
                if x.kind == diff::Kind::Unknown {
                    cells(ui, r, &[(0.0, Align::Min, &name, INK), (330.0, Align::Min, x.why, RED)]);
                } else {
                    let s = |i: Option<diff::Info>| {
                        i.map_or(Default::default(), |i| (fsx::human(i.size), format!("  {}", date(i.mtime))))
                    };
                    let (l, rr) = (s(x.left), s(x.right));
                    // 새것인 쪽을 진하게
                    let newer = match (x.left, x.right) {
                        (Some(a), Some(b)) if a.mtime > b.mtime + 2 => 1,
                        (Some(a), Some(b)) if b.mtime > a.mtime + 2 => 2,
                        _ => 0,
                    };
                    let blue = Color32::from_rgb(0, 90, 170);
                    let (lt, rt) = (
                        format!("{}{}", l.1, if newer == 1 { " ◀" } else { "" }),
                        format!("{}{}", rr.1, if newer == 2 { " ◀" } else { "" }),
                    );
                    cells(
                        ui,
                        r,
                        &[
                            (0.0, Align::Min, &name, INK),
                            (72.0, Align::Max, &l.0, INK),
                            (124.0, Align::Min, &lt, if newer == 1 { blue } else { GRAY }),
                            (76.0, Align::Max, &rr.0, INK),
                            (124.0, Align::Min, &rt, if newer == 2 { blue } else { GRAY }),
                        ],
                    );
                }
                let at = if x.left.is_none() && x.kind != diff::Kind::Left {
                    &b
                } else {
                    &a
                };
                reveal(resp, &at.join(&x.rel), acts);
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if one {
                    let on: Vec<&diff::Row> = v.iter().map(|&i| &d.rows[i]).filter(|r| r.on).collect();
                    let sum: u64 = on.iter().filter_map(|r| r.left.or(r.right)).map(|i| i.size).sum();
                    let to = if w.tab == diff::Kind::Left { "오른쪽" } else { "왼쪽" };
                    if ui
                        .add_enabled(
                            !busy && !on.is_empty(),
                            egui::Button::new(format!("고른 것을 {to}으로 복사…")),
                        )
                        .clicked()
                    {
                        w.confirm = true;
                    }
                    ui.label(format!("{}개 선택, {}", on.len(), fsx::human(sum)));
                } else if w.tab == diff::Kind::Differ {
                    note(
                        ui,
                        "◀ 표시가 더 최근에 고친 쪽입니다. 이 파일들은 보여 주기만 하고 복사하지 않습니다.",
                    );
                } else if w.tab == diff::Kind::Unknown {
                    note(ui, "읽지 못한 곳은 한쪽에 없는 것으로 치지 않습니다.");
                }
            });
        });
        if w.confirm && w.room.is_none() {
            w.room = Some(disk_free_of(&w.way().1).unwrap_or(u64::MAX));
        } else if !w.confirm {
            w.room = None;
        }
        if start {
            w.start(ctx);
        }
        if !open {
            // 창을 닫아도 시작한 복사는 끝까지 한다 (N-dir 아래쪽에서 취소할 수 있음)
            if let Some(j) = &w.job {
                j.stop();
            }
            self.tools.cmp = None;
        }
    }
}

/// 이름 | 폴더 | 크기 | 날짜. 폴더는 root 아래의 경로만
fn file_cells(ui: &egui::Ui, r: Rect, p: &Path, root: &Path, size: Option<u64>, mtime: i64) {
    let dir = p.parent().unwrap_or(p);
    let dir = match dir.strip_prefix(root) {
        Ok(d) if d.as_os_str().is_empty() => "(맨 위)".to_string(),
        Ok(d) => d.to_string_lossy().into_owned(),
        Err(_) => dir.to_string_lossy().into_owned(),
    };
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    let (s, d) = (size.map(fsx::human).unwrap_or_default(), date(mtime));
    let mut c = vec![
        (r.width() * 0.36, Align::Min, &*name, INK),
        (0.0, Align::Min, dir.as_str(), GRAY),
    ];
    if size.is_some() {
        c.push((80.0, Align::Max, &s, INK));
    }
    c.push((112.0, Align::Min, &d, GRAY));
    cells(ui, r, &c);
}
fn reveal(resp: egui::Response, p: &Path, acts: &mut Vec<Act>) {
    if resp.on_hover_text(p.to_string_lossy()).double_clicked() {
        acts.push(Act::Reveal(p.to_path_buf()));
    }
}
fn files_ui(ui: &mut egui::Ui, id: &str, v: &[usage::Big], root: &Path, below: f32, acts: &mut Vec<Act>) {
    list(ui, id, v.len(), below, |ui, i| {
        let (r, resp) = row(ui);
        file_cells(ui, r, &v[i].path, root, Some(v[i].size), v[i].mtime);
        reveal(resp, &v[i].path, acts);
    });
}

const SUM: u8 = 4;
const TIP: u8 = 5;
fn zone_name(z: Zone) -> Option<&'static str> {
    Some(match z {
        Zone::Mine => return None,
        Zone::System => "시스템",
        Zone::Memory => "절전·가상 메모리",
        Zone::Program => "프로그램",
        Zone::App => "앱 데이터",
        Zone::Dev => "개발 폴더",
        Zone::Older => "이전 Windows",
        Zone::Bin => "휴지통",
    })
}
fn why_text(w: Why) -> (&'static str, &'static str) {
    match w {
        Why::Temp => (
            "임시 파일",
            "프로그램이 쓰고 남긴 파일 가운데 일주일 넘게 그대로인 것입니다. 대부분 지워도 됩니다.",
        ),
        Why::Partial => ("받다 만 파일", "내려받다가 멈춘 뒤 일주일이 지난 파일입니다. 지워도 됩니다."),
        Why::Installer => (
            "설치 파일",
            "다운로드 폴더에 한 달 넘게 둔 설치 파일입니다. 설치를 마쳤다면 지워도 되고, 필요하면 다시 받을 수 있습니다.",
        ),
        Why::OldDown => (
            "오래된 다운로드",
            "다운로드 폴더에 6개월 넘게 둔 10 MB 이상 파일입니다. 필요한지 확인하고 고르세요.",
        ),
        Why::OldBig => (
            "오래된 큰 파일",
            "2년 넘게 고치지 않은 100 MB 이상 파일입니다. 필요한지 확인하고 고르세요.",
        ),
    }
}
/// 요약: 지우면 안 되는 것, 내 파일, 남은 공간을 한눈에
fn usage_sum(ui: &mut egui::Ui, u: &usage::Usage, space: Option<(u64, u64)>, to: &mut Option<u8>) {
    let c = Color32::from_rgb;
    let mut sys = u.of(Zone::System);
    let sum: u64 = u.zones.iter().map(|z| z.0).sum();
    let used = space.map(|(free, all)| all.saturating_sub(free));
    // Windows 폴더에는 이름이 여럿인 파일이 많아 더하면 실제보다 크다. 쓴 공간을 넘는 만큼은 거기서 뺀다
    let mut hidden = 0;
    if let Some(d) = used.filter(|_| !u.stopped) {
        sys = sys.saturating_sub(sum.saturating_sub(d));
        hidden = d.saturating_sub(sum);
    }
    #[cfg(target_os = "macos")]
    let os = ("macOS", "macOS가 쓰는 파일");
    #[cfg(not(target_os = "macos"))]
    let os = ("Windows", "Windows가 쓰는 파일");
    let keep = [
        (os.0, os.1, sys, c(88, 104, 124)),
        (
            "절전·가상 메모리",
            "Windows가 크기를 정하는 파일",
            u.of(Zone::Memory),
            c(118, 134, 154),
        ),
        ("프로그램", "설치한 프로그램과 그 부품", u.of(Zone::Program), c(146, 160, 178)),
        (
            "앱 데이터",
            "프로그램의 설정과 기록 (임시 파일은 삭제 추천에서 지울 수 있음)",
            u.of(Zone::App),
            c(172, 184, 198),
        ),
        (
            "개발 폴더",
            "프로그램을 만드는 데 쓰는 부품",
            u.of(Zone::Dev),
            c(192, 202, 214),
        ),
        (
            "확인하지 못한 공간",
            "권한이 없어 읽을 수 없는 시스템 파일 등",
            hidden,
            c(210, 217, 225),
        ),
    ];
    let tips: u64 = u.tips.iter().map(|t| t.size).sum();
    let mine = [
        ("내 파일", "문서, 사진, 영상 등", u.of(Zone::Mine), c(0, 131, 109)),
        ("휴지통", "비우면 바로 남은 공간이 됩니다", u.of(Zone::Bin), c(226, 150, 60)),
        (
            "이전 Windows",
            "Windows 저장소 설정에서 지울 수 있습니다",
            u.of(Zone::Older),
            c(200, 110, 70),
        ),
    ];
    let all = space.map(|s| s.1).filter(|_| !u.stopped).unwrap_or(sum).max(1);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
    ui.painter().rect_filled(r, 2.0, c(236, 239, 243));
    let mut x = r.min.x;
    for i in keep.iter().chain(&mine) {
        let w = r.width() * (i.2 as f64 / all as f64) as f32;
        let b = Rect::from_min_max(Pos2::new(x, r.min.y), Pos2::new((x + w).min(r.max.x), r.max.y));
        ui.painter().rect_filled(b, 0.0, i.3);
        x += w;
    }
    ui.add_space(6.0);
    ui.spacing_mut().item_spacing.y = 0.0;
    let line = |ui: &mut egui::Ui, (name, what, size, col): (&str, &str, u64, Color32)| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
        let r = r.shrink2(vec2(4.0, 0.0));
        let b = Rect::from_center_size(Pos2::new(r.min.x + 17.0, r.center().y), vec2(10.0, 10.0));
        ui.painter().rect_filled(b, 2.0, col);
        cells(
            ui,
            Rect::from_min_max(Pos2::new(r.min.x + 30.0, r.min.y), r.max),
            &[
                (130.0, Align::Min, name, INK),
                (0.0, Align::Min, what, GRAY),
                (90.0, Align::Max, &fsx::human(size), INK),
                (60.0, Align::Max, &format!("{:.1}%", size as f64 * 100.0 / all as f64), GRAY),
            ],
        );
    };
    let head = |ui: &mut egui::Ui, name: &str, size: u64| {
        ui.add_space(4.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        ui.painter().rect_filled(r, 0.0, c(232, 237, 245));
        cells(
            ui,
            r.shrink2(vec2(4.0, 0.0)),
            &[
                (0.0, Align::Min, name, INK),
                (90.0, Align::Max, &fsx::human(size), INK),
                (60.0, Align::Max, &format!("{:.1}%", size as f64 * 100.0 / all as f64), GRAY),
            ],
        );
    };
    head(ui, "지우면 안 되는 항목", keep.iter().map(|x| x.2).sum());
    for i in keep.into_iter().filter(|x| x.2 > 0) {
        line(ui, i);
    }
    head(ui, "내가 정리할 수 있는 항목", mine.iter().map(|x| x.2).sum());
    for i in mine.into_iter().enumerate().filter(|(k, x)| *k == 0 || x.2 > 0) {
        line(ui, i.1);
    }
    if let Some((free, _)) = space {
        head(ui, "남은 공간", free);
    }
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if ui
            .add_enabled(tips > 0, egui::Button::new(format!("삭제 추천 보기 ({})", fsx::human(tips))))
            .clicked()
        {
            *to = Some(TIP);
        }
        if ui.button("휴지통 열기").clicked() {
            open_place("shell:RecycleBinFolder");
        }
        #[cfg(windows)]
        if ui
            .button("Windows 저장소 설정 열기")
            .on_hover_text("Windows 업데이트가 남긴 파일처럼 시스템이 쓰던 파일은 여기서 안전하게 정리할 수 있습니다")
            .clicked()
        {
            open_place("ms-settings:storagesense");
        }
    });
    if u.shut > 0 {
        ui.add_space(6.0);
        note(
            ui,
            format!("시스템·프로그램 폴더 {}곳은 권한이 없어 일부를 읽지 못했습니다.", u.shut),
        );
    }
}
#[allow(clippy::too_many_arguments)]
fn usage_tips(
    ui: &mut egui::Ui,
    u: &usage::Usage,
    why: &mut Option<Why>,
    pick: &mut HashSet<PathBuf>,
    confirm: &mut bool,
    del: &Option<Sent>,
    only: Option<&'static str>,
    msg: &str,
    acts: &mut Vec<Act>,
) {
    if !msg.is_empty() {
        ui.label(msg);
    }
    let Some(t) = u.tips.iter().find(|t| Some(t.why) == *why).or(u.tips.first()) else {
        ui.label("지우도록 권할 만한 파일이 없습니다.");
        return;
    };
    ui.horizontal_wrapped(|ui| {
        for x in &u.tips {
            let l = format!("{} {}", why_text(x.why).0, fsx::human(x.size));
            if ui.radio(x.why == t.why, l).clicked() {
                *why = Some(x.why);
            }
        }
    });
    match only {
        Some(w) => ui.colored_label(RED, w),
        None => ui.label(egui::RichText::new(why_text(t.why).1).size(11.5).color(GRAY)),
    };
    let live = del.is_none() && only.is_none();
    ui.horizontal(|ui| {
        if ui.add_enabled(live, egui::Button::new("이 목록 모두 고르기")).clicked() {
            pick.extend(t.items.iter().map(|x| x.path.clone()));
        }
        if ui
            .add_enabled(live && !pick.is_empty(), egui::Button::new("선택 모두 풀기"))
            .clicked()
        {
            pick.clear();
        }
        note(
            ui,
            if t.files > t.items.len() {
                format!("모두 {}개 가운데 큰 것부터 {}개", t.files, t.items.len())
            } else {
                format!("{}개", t.files)
            },
        );
    });
    list(ui, "usage-tips", t.items.len(), 34.0, |ui, i| {
        let x = &t.items[i];
        let (r, resp) = row(ui);
        let on = pick.contains(&x.path);
        if tick(ui, r, i, on, live) {
            if on {
                pick.remove(&x.path);
            } else {
                pick.insert(x.path.clone());
            }
        }
        let c = Rect::from_min_max(Pos2::new(r.min.x + 24.0, r.min.y), r.max);
        file_cells(ui, c, &x.path, &u.root, Some(x.size), x.mtime);
        reveal(resp, &x.path, acts);
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if let Some(j) = del {
            if ui.button("중지").clicked() {
                j.stop();
            }
            ui.spinner();
            let (n, all) = (j.prog.files.load(Ordering::Relaxed), j.prog.heads.load(Ordering::Relaxed));
            ui.label(format!(
                "휴지통으로 보내는 중… {n} / {all}개{}",
                j.prog.left(n as u64, all as u64)
            ));
            return;
        }
        let ok = ui.add_enabled(!pick.is_empty(), egui::Button::new("고른 파일을 휴지통으로…"));
        *confirm |= ok.clicked();
        let v = u.tips.iter().flat_map(|t| &t.items).filter(|x| pick.contains(&x.path));
        let (n, s) = v.fold((0, 0), |a, x| (a.0 + 1, a.1 + x.size));
        ui.label(format!("{n}개 선택, {}", fsx::human(s)));
        note(ui, "두 번 누르면 활성 창에서 그 파일을 보여 줍니다.");
    });
}
fn usage_confirm(ui: &mut egui::Ui, w: &mut UsageWin, send: &mut bool) {
    let v = w.picked();
    let sum: u64 = v.iter().map(|x| x.size).sum();
    ui.label(
        egui::RichText::new(format!("아래 {}개({})를 휴지통으로 보냅니다", v.len(), fsx::human(sum)))
            .strong()
            .size(14.0),
    );
    note(
        ui,
        "그사이 바뀐 파일은 지우지 않습니다. OneDrive처럼 동기화하는 폴더의 파일은 다른 기기에서도 사라집니다.",
    );
    ui.add_space(4.0);
    let root = w.root.clone().unwrap_or_default();
    list(ui, "usage-confirm", v.len(), 34.0, |ui, i| {
        let (r, resp) = row(ui);
        file_cells(ui, r, &v[i].path, &root, Some(v[i].size), v[i].mtime);
        resp.on_hover_text(v[i].path.to_string_lossy());
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        *send = ui
            .add_enabled(!v.is_empty() && ready(w.since), egui::Button::new("휴지통으로 보내기"))
            .clicked();
        if ui.button("돌아가기").clicked() {
            w.confirm = false;
        }
    });
}

fn dups_confirm(ui: &mut egui::Ui, w: &mut DupWin, check: &mut bool) {
    let v: Vec<(&Path, u64, i64)> = w
        .got
        .iter()
        .flat_map(|f| &f.groups)
        .flat_map(|g| g.items.iter().filter(|x| x.pick).map(|x| (x.path.as_path(), g.size, x.mtime)))
        .collect();
    let sum: u64 = v.iter().map(|x| x.1).sum();
    ui.label(
        egui::RichText::new(format!("아래 {}개({})를 휴지통으로 보냅니다", v.len(), fsx::human(sum)))
            .strong()
            .size(14.0),
    );
    note(
        ui,
        "묶음마다 고르지 않은 파일은 그대로 남습니다. 보내기 직전에 내용을 다시 비교해, 달라진 파일은 지우지 않습니다.",
    );
    if w.got.as_ref().is_some_and(|f| f.with_dev) {
        ui.colored_label(
            RED,
            "개발 폴더까지 찾은 결과입니다. 개발 폴더의 파일을 지우면 그 프로그램이 실행되지 않을 수 있습니다.",
        );
    }
    ui.add_space(4.0);
    let root = w.root.clone().unwrap_or_default();
    list(ui, "dups-confirm", v.len(), 34.0, |ui, i| {
        let (r, resp) = row(ui);
        file_cells(ui, r, v[i].0, &root, Some(v[i].1), v[i].2);
        resp.on_hover_text(v[i].0.to_string_lossy());
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        *check = ui
            .add_enabled(!v.is_empty() && ready(w.since), egui::Button::new("휴지통으로 보내기"))
            .clicked();
        if ui.button("돌아가기").clicked() {
            w.confirm = false;
        }
    });
}

fn cmp_confirm(ui: &mut egui::Ui, w: &mut CmpWin, acts: &mut Vec<Act>) {
    let (from, to) = w.way();
    let v: Vec<&diff::Row> = w
        .got
        .iter()
        .flat_map(|d| &d.rows)
        .filter(|r| r.kind == w.tab && r.on)
        .collect();
    let sum: u64 = v.iter().filter_map(|r| r.left.or(r.right)).map(|i| i.size).sum();
    ui.label(
        egui::RichText::new(format!("아래 {}개({})를 복사합니다", v.len(), fsx::human(sum)))
            .strong()
            .size(14.0),
    );
    ui.add(egui::Label::new(format!("보내는 폴더: {}", from.display())).truncate());
    ui.add(egui::Label::new(format!("받는 폴더: {}", to.display())).truncate());
    let room = w.room.unwrap_or(u64::MAX);
    if sum > room {
        ui.colored_label(
            RED,
            format!("받는 드라이브의 남은 공간({})이 모자라 복사할 수 없습니다.", fsx::human(room)),
        );
    }
    note(
        ui,
        "받는 폴더의 파일은 덮어쓰거나 지우지 않습니다. 같은 이름이 있으면 건너뛰고 알려 드립니다.",
    );
    ui.add_space(4.0);
    list(ui, "cmp-confirm", v.len(), 34.0, |ui, i| {
        let (r, _) = row(ui);
        let x = v[i];
        let s = x.left.or(x.right).map_or("빈 폴더".into(), |i| fsx::human(i.size));
        cells(
            ui,
            r,
            &[(0.0, Align::Min, &x.rel.to_string_lossy(), INK), (90.0, Align::Max, &s, INK)],
        );
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!v.is_empty() && sum <= room && ready(w.since), egui::Button::new("복사 실행"))
            .clicked()
        {
            acts.push(Act::Tool(ToolAct::CmpCopy));
        }
        if ui.button("돌아가기").clicked() {
            w.confirm = false;
        }
    });
}

/// 시험용 명령 (NDIR_SCRIPT 의 tool …)
impl App {
    pub(crate) fn tool_test(&mut self, ctx: &egui::Context, arg: &str) {
        let (op, v) = arg.split_once(' ').unwrap_or((arg, ""));
        match op {
            "pick" => {
                self.tool_act(ctx, ToolAct::PickOpen);
                if let Some(p) = &mut self.tools.pick {
                    p.cond.name = v.into();
                }
            }
            "pickgo" => self.tool_act(ctx, ToolAct::PickGo),
            "usage" => {
                self.tool_act(ctx, ToolAct::UsageOpen);
                if let Some(u) = &mut self.tools.usage {
                    u.tab = v.parse().unwrap_or(SUM);
                }
            }
            "usagepick" | "usageask" | "usagego" => {
                if let Some(w) = &mut self.tools.usage {
                    match op {
                        "usagepick" => {
                            w.pick = w
                                .got
                                .iter()
                                .flat_map(|u| &u.tips)
                                .flat_map(|t| &t.items)
                                .map(|x| x.path.clone())
                                .collect()
                        }
                        "usageask" => w.confirm = true,
                        _ => w.send(ctx),
                    }
                }
            }
            "usageat" => {
                if let Some(u) = &mut self.tools.usage {
                    u.at = v.parse().unwrap_or(0);
                }
            }
            "dups" => {
                self.tool_act(ctx, ToolAct::DupsOpen);
                if let Some(d) = &mut self.tools.dups {
                    d.opt.all_cloud = v == "cloud";
                    d.opt.dev = v == "dev";
                    if v != "big" {
                        d.opt.min = 0;
                    }
                    d.start(ctx, self.index.clone());
                }
            }
            "dupskeep" | "dupsask" | "dupsgo" => {
                if let Some(d) = &mut self.tools.dups {
                    match op {
                        "dupskeep" => d.keep_one(v != "old"),
                        "dupsask" => d.confirm = true,
                        _ => d.check(ctx),
                    }
                }
            }
            "cmp" => self.tool_act(ctx, ToolAct::CmpOpen),
            "cmptab" | "cmpask" | "cmpmark" => {
                if let Some(c) = &mut self.tools.cmp {
                    if op == "cmptab" {
                        c.tab = diff::KINDS[v.parse::<usize>().unwrap_or(0).min(4)];
                    } else {
                        c.mark(true);
                        c.confirm = op == "cmpask";
                    }
                }
            }
            "cmpgo" => self.tool_act(ctx, ToolAct::CmpCopy),
            _ => {}
        }
    }
}
