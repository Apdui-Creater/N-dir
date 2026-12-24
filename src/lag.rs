//! 복사·이동이 왜 느렸는지 나중에 알아보기 위한 기록. 설정 폴더의 copy.log 에 남긴다.
//! 화면이 멈춘 것과 디스크가 느린 것을 가르는 데 쓴다. 파일 이름은 적지 않고, 도는 동안 USB 에는 아무것도 묻지 않는다
//! (쓴 양은 Windows 가 세어 둔 이 프로그램의 쓰기 양을 읽는다. 디스크 종류만 시작하기 전에 한 번, 작업 스레드에서 묻는다)
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// 이보다 오래 걸리면 멈춘 것으로 적는다
const SLOW: Duration = Duration::from_millis(100);

/// 화면 스레드가 지금 하는 일과 시작한 때, 이번 화면에서 가장 오래 걸린 일
struct Now {
    what: &'static str,
    since: Option<Instant>,
    worst: (Duration, &'static str),
    last: Option<Instant>, // 앞 화면을 그리기 시작한 때
    sum: Frames,
}
/// 화면을 몇 장 그렸고 얼마나 걸렸는지. 복사하기 전과 복사하는 동안을 견주려고 센다
#[derive(Clone, Copy, Default)]
struct Frames {
    count: u32,
    spent: Duration,
    slow: u32,
    longest: (Duration, &'static str),
    gap: Duration, // 화면과 화면 사이가 가장 길었던 것
    out: Duration, // 계산을 끝낸 화면을 화면 장치로 내보내는 데 걸린 시간 (Windows 만). 화면 장치가 느리면 이것이 길다
    outs: u32,
    out_slow: u32,
    out_max: Duration,
}
impl Frames {
    fn text(&self) -> String {
        if self.count == 0 {
            return "그린 화면 없음".into();
        }
        let mut t = format!(
            "화면 {}장, 평균 {:.1}ms, 가장 길게 {}ms",
            self.count,
            self.spent.as_secs_f64() * 1000.0 / f64::from(self.count),
            self.longest.0.as_millis()
        );
        if self.slow > 0 {
            t += &format!(" ({}), 100ms 넘은 것 {}번", self.longest.1, self.slow);
        }
        if self.outs > 0 {
            t += &format!(
                ", 화면 장치로 내보내기 평균 {:.1}ms, 가장 길게 {}ms, 100ms 넘은 것 {}번",
                self.out.as_secs_f64() * 1000.0 / f64::from(self.outs),
                self.out_max.as_millis(),
                self.out_slow
            );
        }
        t
    }
}
/// 화면을 그리는 장치 이름
static DEVICE: Mutex<String> = Mutex::new(String::new());
pub(crate) fn device(name: String) {
    if let Ok(mut d) = DEVICE.lock() {
        *d = name;
    }
}
static NOW: Mutex<Now> = Mutex::new(Now {
    what: "",
    since: None,
    worst: (Duration::ZERO, ""),
    last: None,
    sum: Frames {
        count: 0,
        spent: Duration::ZERO,
        slow: 0,
        longest: (Duration::ZERO, ""),
        gap: Duration::ZERO,
        out: Duration::ZERO,
        outs: 0,
        out_slow: 0,
        out_max: Duration::ZERO,
    },
});
/// 지금까지 센 것을 돌려주고 처음부터 다시 센다
fn take_frames() -> Frames {
    NOW.lock()
        .map(|mut n| {
            n.last = None;
            std::mem::take(&mut n.sum)
        })
        .unwrap_or_default()
}

pub(crate) const DRAG: &str = "창 밖으로 끌기";
/// 화면 한 장을 그리는 동안 살아 있는다. 오래 걸렸으면 무엇 때문이었는지 적는다
pub(crate) struct Frame(Instant);
pub(crate) fn frame() -> Frame {
    at("결과 받기");
    if let Ok(mut n) = NOW.lock() {
        let t = Instant::now();
        if let Some(l) = n.last.replace(t) {
            n.sum.gap = n.sum.gap.max(t - l);
        }
        n.worst = (Duration::ZERO, ""); // 앞 화면과 이 화면 사이에 쉰 시간은 치지 않는다
    }
    Frame(Instant::now())
}
/// 화면 스레드가 이제부터 하는 일
pub(crate) fn at(what: &'static str) {
    if let Ok(mut n) = NOW.lock() {
        let t = Instant::now();
        if let Some(d) = n.since.map(|s| t - s).filter(|d| *d > n.worst.0) {
            n.worst = (d, n.what);
        }
        n.what = what;
        n.since = Some(t);
    }
}
const OUT: &str = "화면 장치로 내보내기";
/// 계산한 화면을 다 내보냈다 (본 창이 알려 줌)
#[cfg(windows)]
pub(crate) fn shown() {
    let took = {
        let Ok(n) = NOW.lock() else { return };
        // 그사이 다음 화면을 시작했으면 셀 수 없다
        let Some(t) = n.since.filter(|_| n.what == OUT) else { return };
        t.elapsed()
    };
    at("쉬는 중");
    if let Ok(mut n) = NOW.lock() {
        let s = &mut n.sum;
        s.out += took;
        s.outs += 1;
        s.out_slow += u32::from(took >= SLOW);
        s.out_max = s.out_max.max(took);
    }
    if took >= Duration::from_millis(250) {
        write(format!("화면 멈춤 {:.1}초 ({OUT})", took.as_secs_f32()));
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        at(OUT);
        #[cfg(windows)]
        crate::win::post_shown();
        let took = self.0.elapsed();
        let Ok(mut n) = NOW.lock() else { return };
        let what = n.worst.1;
        // 끌기는 놓을 때까지 기다리는 것이 정상이라 세지 않는다. 놓은 뒤는 Dropped 가 적는다
        if what == DRAG {
            return;
        }
        let s = &mut n.sum;
        s.count += 1;
        s.spent += took;
        s.slow += u32::from(took >= SLOW);
        if took > s.longest.0 {
            s.longest = (took, what);
        }
        drop(n);
        if took < Duration::from_millis(250) {
            return;
        }
        write(format!("화면 멈춤 {:.1}초 ({what})", took.as_secs_f32()));
    }
}

/// 창 밖으로 끌어 놓은 뒤, 받는 프로그램이 일을 마치고 돌려줄 때까지 이 창이 기다린 시간을 잰다.
/// 탐색기 창에 놓으면 복사는 탐색기가 하므로 Job 에는 남지 않는다
#[cfg(windows)]
pub(crate) struct Dropped {
    stop: Arc<AtomicBool>,
    up: std::thread::JoinHandle<Option<Instant>>,
}
#[cfg(windows)]
impl Dropped {
    pub(crate) fn new() -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let up = std::thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                if !crate::win::mouse_held() {
                    return Some(Instant::now());
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            None
        });
        Dropped { stop, up }
    }
    /// effect = 받은 쪽이 한 일 (0 = 없음, 1 = 복사, 2 = 이동, 4 = 바로 가기)
    pub(crate) fn finish(self, files: usize, own: bool, effect: u32) {
        let end = Instant::now();
        self.stop.store(true, Ordering::Relaxed);
        let wait = match self.up.join() {
            Ok(Some(t)) => end.saturating_duration_since(t),
            _ => Duration::ZERO, // 놓자마자 돌아왔거나 Esc 로 그만둠
        };
        if effect == 0 && wait < SLOW {
            return;
        }
        let to = if own { "N-dir 창" } else { "다른 프로그램" };
        write(format!(
            "창 밖으로 끌기: {files}개를 {to}에 놓음(결과 {effect}), 놓은 뒤 N-dir 창이 기다린 시간 {:.2}초",
            wait.as_secs_f32()
        ));
    }
}

/// 끝날 때까지 지켜보다가 결과를 적는다. 작업 스레드에서 만들고, 작업이 끝나면 finish 를 부른다
pub(crate) struct Job {
    stop: Arc<AtomicBool>,
    seen: std::thread::JoinHandle<Seen>,
    start: Instant,
    bytes: u64,
}
#[derive(Default)]
struct Seen {
    mb: Vec<u64>, // 초마다 쓴 양
    pause: Duration,
    stalls: Vec<(Duration, &'static str)>,
    pinged: bool,
}
impl Job {
    pub(crate) fn start(what: &str, srcs: &[PathBuf], dest: &Path) -> Job {
        let m: Vec<_> = srcs.iter().filter_map(|s| std::fs::metadata(s).ok()).collect();
        let bytes = m.iter().filter(|m| m.is_file()).map(|m| m.len()).sum();
        let dirs = m.iter().filter(|m| m.is_dir()).count();
        let from = srcs.first().map(|s| disk(s)).unwrap_or_default();
        write(format!(
            "{what} 시작: 파일 {}개 {:.1}MB, 폴더 {dirs}개, {from} → {}",
            m.len() - dirs,
            mb(bytes),
            disk(dest)
        ));
        let dev = DEVICE.lock().map(|d| d.clone()).unwrap_or_default();
        write(format!("시작하기 전: {}, 화면 장치 {dev}", take_frames().text()));
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        Job {
            stop,
            seen: std::thread::spawn(move || watch(&s2)),
            start: Instant::now(),
            bytes,
        }
    }
    pub(crate) fn finish(self, how: &str) {
        let took = self.start.elapsed().as_secs_f64();
        self.stop.store(true, Ordering::Relaxed);
        let Ok(s) = self.seen.join() else { return };
        let mut t = format!("끝 ({how}): {took:.1}초");
        if self.bytes > 0 && took > 0.0 {
            t += &format!(", 평균 {:.1}MB/s", mb(self.bytes) / took);
        }
        if s.mb.iter().any(|&n| n > 0) {
            let v: Vec<String> = s.mb.iter().take(180).map(|&n| format!("{:.0}", mb(n))).collect();
            t += &format!(
                ", 쓰기가 가장 오래 멈춘 시간 {:.1}초, 초마다 쓴 MB: {}",
                s.pause.as_secs_f32(),
                v.join(" ")
            );
        }
        if s.pinged {
            t += &match s.stalls.iter().max_by_key(|x| x.0) {
                None => ", 창 응답 정상".to_string(),
                Some((d, what)) => format!(
                    ", 창 응답이 늦은 것 {}번, 가장 길게 {:.1}초 ({what})",
                    s.stalls.len(),
                    d.as_secs_f32()
                ),
            };
        }
        write(t);
        let f = take_frames();
        write(format!(
            "복사하는 동안: {}, 화면 사이 가장 긴 틈 {}ms",
            f.text(),
            f.gap.as_millis()
        ));
    }
}
fn mb(n: u64) -> f64 {
    n as f64 / 1048576.0
}
/// 작업이 도는 동안 0.1초마다: 창이 대답하는 데 걸린 시간과 지금까지 쓴 양
fn watch(stop: &AtomicBool) -> Seen {
    let mut s = Seen::default();
    let start = Instant::now();
    let (mut last, mut moved) = (written(), Instant::now());
    while !stop.load(Ordering::Relaxed) {
        let what = NOW.lock().map_or("", |n| n.what);
        if let Some(d) = ping() {
            s.pinged = true;
            if d >= SLOW {
                s.stalls.push((d, what));
            }
        }
        let n = written();
        if let (Some(a), Some(b)) = (last, n) {
            let i = start.elapsed().as_secs() as usize;
            if s.mb.len() <= i {
                s.mb.resize(i + 1, 0);
            }
            s.mb[i] += b.saturating_sub(a);
            // 기록 몇 줄을 쓴 것은 치지 않는다
            if b.saturating_sub(a) >= 4096 {
                moved = Instant::now();
            }
            s.pause = s.pause.max(moved.elapsed());
        }
        last = n;
        std::thread::sleep(Duration::from_millis(100));
    }
    s
}

#[cfg(windows)]
use crate::win::{disk_kind as disk, ping_window as ping, written_bytes as written};
#[cfg(not(windows))]
fn disk(_: &Path) -> String {
    "디스크".into()
}
#[cfg(not(windows))]
fn ping() -> Option<Duration> {
    None
}
#[cfg(not(windows))]
fn written() -> Option<u64> {
    None
}

/// 한 줄 적는다. 화면을 붙잡지 않도록 파일은 다른 스레드에서 쓴다
pub(crate) fn write(line: String) {
    static TX: Mutex<Option<mpsc::Sender<String>>> = Mutex::new(None);
    let line = format!(
        "{} N-dir {} {line}",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
        env!("CARGO_PKG_VERSION")
    );
    let Ok(mut tx) = TX.lock() else { return };
    let tx = tx.get_or_insert_with(|| {
        let (tx, rx) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            let dir = crate::data_dir();
            for l in rx {
                let _ = std::fs::create_dir_all(&dir);
                append(&dir.join("copy.log"), &l);
            }
        });
        tx
    });
    let _ = tx.send(line);
}
/// 커지면 비우고 다시 쓴다
fn append(p: &Path, line: &str) {
    use std::io::Write;
    let big = std::fs::metadata(p).is_ok_and(|m| m.len() > 128 * 1024);
    let mut o = std::fs::OpenOptions::new();
    if big {
        o.write(true).truncate(true);
    } else {
        o.append(true).create(true);
    }
    if let Ok(mut f) = o.open(p) {
        let _ = writeln!(f, "{line}");
    }
}
