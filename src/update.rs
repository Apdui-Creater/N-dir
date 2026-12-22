//! 최신 버전 확인. 켤 때와 그 뒤 여섯 시간마다, 그리고 정보 창을 열 때 뒤에서 묻는다. 인터넷이 없으면 조용히 넘어간다.
//! GitHub 의 "최신 릴리스" 주소가 넘겨주는 곳(…/releases/tag/v3.0.8)에서 버전만 읽는다. 시험판은 나오지 않고, 보내는 개인 정보는 없다.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PAGE: &str = "https://apdui-creater.github.io/N-dir/";
const HOST: &str = "github.com";
const PATH: &str = "/Apdui-Creater/N-dir/releases/latest";

/// 이 컴퓨터에 맞는 최신 정식판 파일의 주소. 누르면 바로 내려받기가 시작된다
pub fn file_url() -> String {
    let f = if cfg!(windows) {
        "N-dir_Setup.exe"
    } else if cfg!(target_os = "macos") {
        "N-dir_mac_intel.dmg"
    } else {
        return PAGE.into();
    };
    format!("https://{HOST}{PATH}/download/{f}")
}

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Asking,
    Latest(String), // 최신 정식 버전
    Failed,
}

#[derive(Default)]
struct Slot {
    asking: bool,
    failed: bool,
    latest: Option<String>, // 마지막으로 알아낸 최신 정식 버전 (다시 묻는 동안에도 남겨 둠)
    at: Option<Instant>,
}
/// 확인 결과. 켤 때와 그 뒤 여섯 시간마다 뒤에서 묻고(auto), 정보 창을 열 때도 묻는다(open)
#[derive(Clone, Default)]
pub struct Check(Arc<Mutex<Slot>>);
impl Check {
    pub fn state(&self) -> State {
        let g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match &g.latest {
            Some(v) if !g.failed => State::Latest(v.clone()),
            _ if g.failed && !g.asking => State::Failed,
            _ => State::Asking,
        }
    }
    /// 지금 버전보다 새로운 정식 버전이 나와 있으면 그 버전
    pub fn newer(&self) -> Option<String> {
        let g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.latest.clone().filter(|v| compare(crate::VERSION, v).is_lt())
    }
    /// 저절로 확인: 성공했으면 6시간, 실패했으면 30분 뒤에 다시
    pub fn auto(&self, ctx: &eframe::egui::Context) {
        self.start(6 * 3600, 1800, ctx);
    }
    /// 정보 창을 열 때: 방금(10분 안) 확인했으면 그대로 쓰고, 실패했으면 바로 다시
    pub fn open(&self, ctx: &eframe::egui::Context) {
        self.start(600, 0, ctx);
    }
    fn start(&self, ok_secs: u64, fail_secs: u64, ctx: &eframe::egui::Context) {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let wait = Duration::from_secs(if g.failed { fail_secs } else { ok_secs });
        if g.asking || g.at.is_some_and(|t| t.elapsed() < wait) {
            return;
        }
        g.asking = true;
        drop(g);
        let (slot, ctx) = (self.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = location().as_deref().and_then(tag_of);
            let mut g = slot.lock().unwrap_or_else(|e| e.into_inner());
            g.asking = false;
            g.failed = r.is_none();
            g.at = Some(Instant::now());
            g.latest = r.or(g.latest.take());
            drop(g);
            ctx.request_repaint();
        });
    }
}

/// "https://github.com/…/releases/tag/v3.0.8" → "3.0.8"
fn tag_of(url: &str) -> Option<String> {
    let v = url.trim().rsplit_once("/releases/tag/")?.1.trim_start_matches('v');
    key(v).map(|_| v.to_string())
}

/// 비교용 값: 숫자 셋, 그다음 정식판(1)이 시험판(0)보다 뒤, 시험판끼리는 이름(alpha < beta)과 번호 순
fn key(v: &str) -> Option<([u32; 3], u8, String, u32)> {
    let (num, pre) = v.split_once('-').map_or((v, None), |(a, b)| (a, Some(b)));
    let mut n = [0u32; 3];
    let parts: Vec<&str> = num.split('.').collect();
    if parts.len() > 3 {
        return None;
    }
    for (i, p) in parts.iter().enumerate() {
        n[i] = p.parse().ok()?;
    }
    Some(match pre {
        None => (n, 1, String::new(), 0),
        Some(p) => {
            let (name, no) = p.split_once('.').unwrap_or((p, "0"));
            (n, 0, name.to_string(), no.parse().unwrap_or(0))
        }
    })
}

/// 지금 버전(now)과 최신 정식 버전(latest) 비교: Less = 새 버전이 있음, Equal = 최신, Greater = 정식판보다 앞선 시험판
pub fn compare(now: &str, latest: &str) -> std::cmp::Ordering {
    key(now).cmp(&key(latest))
}

/// 최신 릴리스 주소가 넘겨주는 곳. 연결하지 못하면 None
#[cfg(not(windows))]
fn location() -> Option<String> {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("NDIR_LATEST") {
        return Some(format!("/releases/tag/v{v}")); // 화면 시험용
    }
    let o = std::process::Command::new("curl")
        .args(["-sI", "--max-time", "10", "-A", "N-dir", "-o", "/dev/null", "-w", "%{redirect_url}"])
        .arg(format!("https://{HOST}{PATH}"))
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}
/// Windows 에 든 통신 기능을 쓴다: 회사 PC 의 프록시·인증서 설정을 그대로 따른다
#[cfg(windows)]
fn location() -> Option<String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Networking::WinHttp::*;
    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            unsafe {
                WinHttpCloseHandle(self.0);
            }
        }
    }
    let own = |h: *mut core::ffi::c_void| (!h.is_null()).then_some(H(h));
    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    unsafe {
        let ses = own(WinHttpOpen(w("N-dir").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0))?;
        WinHttpSetTimeouts(ses.0, 10_000, 10_000, 10_000, 10_000);
        let con = own(WinHttpConnect(ses.0, w(HOST).as_ptr(), 443, 0))?;
        let req = own(WinHttpOpenRequest(
            con.0,
            w("HEAD").as_ptr(),
            w(PATH).as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        // 넘겨주는 주소만 읽으면 되므로 따라가지 않는다
        let off = WINHTTP_DISABLE_REDIRECTS;
        if WinHttpSetOption(req.0, WINHTTP_OPTION_DISABLE_FEATURE, (&raw const off).cast(), 4) == 0
            || WinHttpSendRequest(req.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(req.0, null_mut()) == 0
        {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut len = size_of_val(&buf) as u32; // 바이트 수
        if WinHttpQueryHeaders(req.0, WINHTTP_QUERY_LOCATION, null(), buf.as_mut_ptr().cast(), &mut len, null_mut()) == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..(len as usize / 2).min(buf.len())]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::*;
    #[test]
    fn versions() {
        assert_eq!(tag_of("https://github.com/a/b/releases/tag/v3.0.8").as_deref(), Some("3.0.8"));
        assert_eq!(tag_of("https://github.com/login"), None);
        assert_eq!(tag_of("https://github.com/a/b/releases/tag/vlatest"), None);
        for (a, b, r) in [
            ("3.0.8", "3.0.8", Equal),
            ("3.0.8", "3.0.10", Less),
            ("3.0", "3.0.0", Equal),
            ("3.0.9-beta.7", "3.0.8", Greater),
            ("3.0.9-beta.7", "3.0.9", Less),
            ("3.0.9-beta.10", "3.0.9-beta.9", Greater),
        ] {
            assert_eq!(compare(a, b), r, "{a} / {b}");
        }
    }
    /// 실제로 물어보기. 인터넷이 확실한 자동 시험(GitHub Actions)에서만
    #[test]
    fn asks_github() {
        if std::env::var_os("GITHUB_ACTIONS").is_none() {
            return;
        }
        let got = (0..3).find_map(|_| {
            let v = location().as_deref().and_then(tag_of);
            if v.is_none() {
                std::thread::sleep(Duration::from_secs(3));
            }
            v
        });
        assert!(got.is_some(), "최신 버전을 읽지 못함");
    }
}
