//! 폴더 읽기와 정렬 (화면과 무관 — 단위 시험 대상)
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub dir: bool,
    pub size: u64,
    pub mtime: Option<SystemTime>,
    pub ext: String,
    pub hidden: bool,
}

/// 경로 정리: "." 과 ".." 을 풀어 냄 (디스크를 읽지 않음). "C:" 처럼 드라이브만 쓰면 "C:\\" 로
pub fn clean(p: &Path) -> PathBuf {
    use std::path::Component::*;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            CurDir => {}
            ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if cfg!(windows) {
        let s = out.to_string_lossy();
        if s.len() == 2 && s.ends_with(':') {
            return PathBuf::from(format!("{s}\\"));
        }
    }
    if out.as_os_str().is_empty() { p.to_path_buf() } else { out }
}

/// 경로가 ZIP 파일 자체이거나 그 안쪽이면 (ZIP 파일, 안쪽 경로)
pub fn split_zip(p: &Path) -> Option<(PathBuf, String)> {
    let mut cur = p;
    loop {
        if cur.extension().map_or(false, |x| x.to_string_lossy().to_lowercase() == "zip") && cur.is_file() {
            let inner = p
                .strip_prefix(cur)
                .ok()?
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            return Some((cur.to_path_buf(), inner));
        }
        cur = cur.parent()?;
    }
}
/// 경로를 / 로 이은 글자로
fn slashed(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}
/// ZIP 안의 한 폴더 목록 (읽기 전용)
fn scan_zip(zf: &Path, inner: &str, shown_as: &Path) -> Result<Vec<Entry>, String> {
    let mut za = zip::ZipArchive::new(std::fs::File::open(zf).map_err(|e| e.to_string())?)
        .map_err(|e| format!("ZIP 을 읽지 못함: {e}"))?;
    let prefix = if inner.is_empty() {
        String::new()
    } else {
        format!("{inner}/")
    };
    let mut seen: std::collections::BTreeMap<String, Entry> = Default::default();
    for i in 0..za.len() {
        let Ok(f) = za.by_index_raw(i) else { continue };
        let Some((rel, is_dir)) = crate::zips::place_of(&f) else {
            continue;
        };
        let full = slashed(&rel);
        let Some(rest) = full.strip_prefix(&prefix) else { continue };
        if rest.is_empty() {
            continue;
        }
        let (name, deeper) = match rest.split_once('/') {
            Some((n, more)) => (n.to_string(), !more.is_empty() || is_dir),
            None => (rest.to_string(), false),
        };
        let dir = deeper || is_dir;
        let ext = if dir {
            String::new()
        } else {
            Path::new(&name)
                .extension()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        seen.entry(name.clone()).or_insert(Entry {
            path: shown_as.join(&name),
            dir,
            size: if dir { 0 } else { f.size() },
            mtime: None,
            ext,
            hidden: false,
            name,
        });
    }
    Ok(seen.into_values().collect())
}
/// ZIP 안의 파일 하나를 임시 폴더에 풀어 그 경로를 돌려줌 (열어 보기용)
pub fn zip_extract_one(p: &Path, ctl: &crate::ops::Ctl) -> Result<PathBuf, String> {
    let (zf, inner) = split_zip(p).ok_or("ZIP 안의 파일이 아님")?;
    let mut za = zip::ZipArchive::new(std::fs::File::open(&zf).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    // 목록에 보인 이름(글자를 바꾼 이름)으로 찾는다. 같은 이름이 또 있으면 목록에 나온 앞의 것
    let at = (0..za.len())
        .find(|&i| {
            za.by_index_raw(i)
                .ok()
                .and_then(|f| crate::zips::place_of(&f))
                .is_some_and(|(rel, dir)| !dir && slashed(&rel) == inner)
        })
        .ok_or("ZIP 안에서 파일을 찾지 못함")?;
    let mut f = za.by_index(at).map_err(|e| e.to_string())?;
    let size = f.size();
    if size > 2 * 1024 * 1024 * 1024 {
        return Err("2GB 가 넘는 파일은 ZIP 안에서 바로 열 수 없습니다. 압축을 푼 뒤 여세요".into());
    }
    // ZIP 마다, 안쪽 경로마다 다른 임시 폴더: 이름이 같은 다른 파일과 섞이지 않게
    let tag = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        zf.hash(&mut h);
        inner.hash(&mut h);
        h.finish()
    };
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir()
        .join("N-dir_zip")
        .join(format!("{tag:016x}-{}-{stamp}", std::process::id())); // 열 때마다 다른 폴더: 같은 파일을 두 번 열어도 서로 덮어쓰지 않음
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join(p.file_name().unwrap_or_default());
    let mut o = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&out)
        .map_err(|e| e.to_string())?;
    let n = crate::ops::copy_cancel(&mut std::io::Read::take(&mut f, size.saturating_add(1)), &mut o, ctl);
    if !n.as_ref().is_ok_and(|n| *n == size) {
        drop(o);
        let _ = std::fs::remove_dir_all(&dir);
        return Err(match n {
            Ok(_) => "풀린 크기가 ZIP 에 적힌 크기와 달라 중단했습니다 (손상되었거나 비정상 ZIP)".into(),
            Err(e) => e.to_string(),
        });
    }
    if let Some(m) = crate::zips::mark(&zf) {
        crate::zips::set_mark(&out, &m);
    }
    if let Some(t) = crate::zips::time_of(&f) {
        let _ = o.set_modified(t);
    }
    Ok(out)
}

/// ZIP 안 파일을 열려고 풀어 둔 임시 폴더 가운데 하루 넘은 것을 지움 (프로그램을 켤 때 한 번)
pub fn clean_zip_temp() {
    // ZIP 안 파일을 열려고 풀어 둔 것(N-dir_zip), 끌어 넣은 메일 첨부를 잠시 받아 둔 것(N-dir_drop)
    for sub in ["N-dir_zip", "N-dir_drop"] {
        let Ok(rd) = std::fs::read_dir(std::env::temp_dir().join(sub)) else {
            continue;
        };
        for e in rd.flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map_or(false, |a| a.as_secs() > 24 * 3600);
            if old {
                let _ = if e.path().is_dir() {
                    std::fs::remove_dir_all(e.path())
                } else {
                    std::fs::remove_file(e.path())
                };
            }
        }
    }
}

/// 진단 기록: 설정 폴더의 diag.txt 에 한 줄 덧붙임 (같은 줄은 한 번만, 파일이 커지면 새로 시작)
#[cfg(windows)]
fn diag(line: &str) {
    use std::io::Write;
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    if let Ok(mut s) = SEEN.lock() {
        if s.iter().any(|x| x == line) {
            return;
        }
        s.push(line.to_string());
    }
    let Some(dir) = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("N-dir")) else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let f = dir.join("diag.txt");
    if std::fs::metadata(&f).map_or(false, |m| m.len() > 200_000) {
        let _ = std::fs::remove_file(&f);
    }
    if let Ok(mut o) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
        let _ = writeln!(o, "{line}");
    }
}

/// 드라이브 목록을 보여 주는 가상 폴더
pub const PC: &str = "내 PC";

fn drives() -> Vec<Entry> {
    let mk = |name: String, path: PathBuf| Entry {
        name,
        path,
        dir: true,
        size: 0,
        mtime: None,
        ext: String::new(),
        hidden: false,
    };
    #[cfg(windows)]
    {
        crate::win::drives().into_iter().map(|(n, p)| mk(n, p)).collect()
    }
    #[cfg(not(windows))]
    {
        let mut v = vec![mk("/".into(), PathBuf::from("/"))];
        for d in ["/Volumes", "/mnt", "/media"] {
            if let Ok(rd) = std::fs::read_dir(d) {
                for e in rd.flatten() {
                    if e.path().is_dir() {
                        v.push(mk(e.file_name().to_string_lossy().into_owned(), e.path()));
                    }
                }
            }
        }
        v
    }
}

pub fn scan(dir: &Path) -> Result<Vec<Entry>, String> {
    scan_counted(dir).map(|r| r.0)
}
/// (항목들, 읽지 못해 빠진 항목 수)
pub fn scan_counted(dir: &Path) -> Result<(Vec<Entry>, usize), String> {
    if dir == Path::new(PC) {
        return Ok((drives(), 0));
    }
    if let Some((zf, inner)) = split_zip(dir) {
        return scan_zip(&zf, &inner, dir).map(|v| (v, 0));
    }
    let mut unread = 0usize;
    let rd = std::fs::read_dir(dir).map_err(|e| e.to_string())?;
    let mut v = Vec::new();
    // 유령 폴더 검사는 로컬 드라이브(C:\ 처럼 드라이브 글자로 시작)에서만 — 네트워크 폴더에서는 항목마다 묻는 것이 느림
    #[cfg(windows)]
    let local = {
        let b = dir.as_os_str().as_encoded_bytes();
        b.len() >= 2 && b[1] == b':'
    };
    #[cfg(windows)]
    let dir_path = dir;
    #[cfg(windows)]
    let mut names: Option<(
        Option<std::collections::HashSet<String>>,
        Option<std::collections::HashSet<String>>,
    )> = None;
    for e in rd {
        let e = match e {
            Ok(e) => e,
            Err(_) => {
                unread += 1;
                continue;
            }
        };
        let name = e.file_name().to_string_lossy().into_owned();
        // 항목 자신의 정보: Windows 에서는 목록을 읽을 때 같이 받아 둔 것이라 디스크를 다시 읽지 않음
        let own = match e.metadata() {
            Ok(m) => m,
            Err(_) => {
                unread += 1;
                continue;
            }
        };
        // 연결 항목(심볼릭 링크·정션)만 한 번 따라가 폴더인지·크기를 알아냄. 끊어진 연결은 항목 자신의 정보로 보여 줌
        let link = own.file_type().is_symlink();
        let md = if link {
            std::fs::metadata(e.path()).unwrap_or_else(|_| own.clone())
        } else {
            own.clone()
        };
        let dir = md.is_dir();
        // 유령 폴더: 목록에는 나오는데 이름으로 직접 물으면 "없음"인 폴더(열 수도 지울 수도 없음. 사례: 내 문서의 "'6_H3S)").
        // 지금까지 본 것은 모두 기호로 시작하는 이름이라, 그런 폴더에만 한 번 더 물어봄
        #[cfg(windows)]
        if local && dir && !link && name.chars().next().map_or(false, |c| c.is_ascii_punctuation()) {
            // 이런 이름의 폴더가 있을 때만(대부분의 폴더에서는 건너뜀) 폴더 목록을 두 가지 조회 방식으로 한 번씩 더 읽어 비교
            let (basic, standard) = names.get_or_insert_with(|| crate::win::dir_names(dir_path));
            let (in_b, in_s) = (
                basic.as_ref().map(|h| h.contains(&name)),
                standard.as_ref().map(|h| h.contains(&name)),
            );
            let one_sided = matches!((in_b, in_s), (Some(x), Some(y)) if x != y);
            let gone = crate::win::missing_by_name(&e.path());
            let refused = crate::win::listing_refused(&e.path());
            let hide = one_sided || gone || refused;
            diag(&format!(
                "{} {} | 기본 방식={in_b:?} 표준 방식={in_s:?} 이름으로 물으면 없음={gone} 안을 훑으면 없음={refused}",
                if hide { "숨김" } else { "표시" },
                e.path().display()
            ));
            if hide {
                continue;
            }
        }
        let ext = if dir {
            String::new()
        } else {
            Path::new(&name)
                .extension()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        // 숨김 여부는 '항목 자신'의 속성으로 판단 (C:\\Documents and Settings 같은 숨은 연결 폴더는 따라가면 숨김이 아닌 것처럼 보임)
        v.push(Entry {
            hidden: is_hidden(&name, &own),
            path: e.path(),
            dir,
            size: if dir { 0 } else { md.len() },
            mtime: md.modified().ok(),
            ext,
            name,
        });
    }
    Ok((v, unread))
}

#[cfg(windows)]
fn is_hidden(_n: &str, md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    md.file_attributes() & 0x2 != 0
}
#[cfg(not(windows))]
fn is_hidden(n: &str, _md: &std::fs::Metadata) -> bool {
    n.starts_with('.')
}

/// 사람이 읽는 순서 비교: 숫자 덩어리는 수로(2 < 10), 글자는 대소문자 무시
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.peek().copied() {
                        if c.is_ascii_digit() {
                            s.push(c);
                            it.next();
                        } else {
                            break;
                        }
                    }
                    s
                };
                let (p, q) = (take(&mut x), take(&mut y));
                let (pt, qt) = (p.trim_start_matches('0'), q.trim_start_matches('0'));
                let o = pt.len().cmp(&qt.len()).then_with(|| pt.cmp(qt));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// col: 0 이름, 1 크기, 2 유형, 3 수정한 날짜. mix = 폴더와 파일을 섞음(날짜 정렬 2·4번째 단계)
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Sort {
    pub col: u8,
    pub desc: bool,
    pub mix: bool,
}
impl Default for Sort {
    fn default() -> Self {
        Sort {
            col: 0,
            desc: false,
            mix: false,
        }
    }
}
impl Sort {
    /// 열 제목을 눌렀을 때의 다음 정렬. 날짜 열은 4단계를 돈다
    pub fn click(self, col: u8) -> Sort {
        const STEPS: [(bool, bool); 4] = [(true, false), (true, true), (false, false), (false, true)];
        if col == 3 {
            let i = if self.col == 3 {
                STEPS
                    .iter()
                    .position(|s| *s == (self.desc, self.mix))
                    .map(|i| (i + 1) % 4)
                    .unwrap_or(0)
            } else {
                0
            };
            Sort {
                col,
                desc: STEPS[i].0,
                mix: STEPS[i].1,
            }
        } else if self.col == col {
            Sort {
                col,
                desc: !self.desc,
                mix: false,
            }
        } else {
            Sort {
                col,
                desc: false,
                mix: false,
            }
        }
    }
}

/// 유형 열에 보여 줄 이름. Windows 는 등록된 이름("Microsoft Word 문서" 등), 그 밖에는 "DOCX 파일" 꼴.
/// 파일을 열어 보지 않고 확장자만으로 정하며, 확장자마다 한 번만 물어본다
pub fn kind_name(dir: bool, ext: &str) -> String {
    if dir {
        return "파일 폴더".into();
    }
    if ext.is_empty() {
        return "파일".into();
    }
    static SEEN: std::sync::Mutex<std::collections::BTreeMap<String, String>> =
        std::sync::Mutex::new(std::collections::BTreeMap::new());
    if let Some(n) = SEEN.lock().unwrap_or_else(|e| e.into_inner()).get(ext) {
        return n.clone();
    }
    #[cfg(windows)]
    let known = crate::win::type_name(ext);
    #[cfg(not(windows))]
    let known: Option<String> = None;
    let n = known.unwrap_or_else(|| format!("{} 파일", ext.to_uppercase()));
    SEEN.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(ext.to_string(), n.clone());
    n
}

pub fn sort(v: &mut [Entry], s: Sort) {
    // 유형 정렬은 화면에 보이는 이름 순서로 (확장자마다 한 번만 이름을 구해 둔다)
    let mut kinds: std::collections::HashMap<String, String> = Default::default();
    if s.col == 2 {
        for e in v.iter() {
            if !kinds.contains_key(&e.ext) {
                kinds.insert(e.ext.clone(), kind_name(false, &e.ext));
            }
        }
    }
    v.sort_by(|a, b| {
        if !s.mix && a.dir != b.dir {
            return if a.dir { Ordering::Less } else { Ordering::Greater };
        }
        let o = match s.col {
            1 => a.size.cmp(&b.size),
            2 => kinds.get(&a.ext).cmp(&kinds.get(&b.ext)).then_with(|| a.ext.cmp(&b.ext)),
            3 => a.mtime.cmp(&b.mtime),
            _ => Ordering::Equal,
        };
        let o = if s.desc { o.reverse() } else { o };
        o.then_with(|| {
            let n = natural(&a.name, &b.name);
            if s.col == 0 && s.desc { n.reverse() } else { n }
        })
    });
}

/// 필터: 빈칸·세미콜론으로 나눈 조건 중 하나라도 맞으면 통과. * 와 ? 사용 가능, 없으면 "들어 있으면" 맞음
/// 필터: 빈칸·세미콜론으로 나눈 조건. 보통 조건은 하나라도 맞으면 통과, 앞에 - 나 ! 를 붙인 조건은 맞으면 제외.
/// * 와 ? 를 쓸 수 있고, 없으면 "들어 있으면" 맞음. 예: "*.pdf;*.docx -초안"
pub fn matches(name: &str, filter: &str) -> bool {
    let f = filter.trim();
    if f.is_empty() {
        return true;
    }
    let n = name.to_lowercase();
    let hit = |p: &str| {
        let p = p.to_lowercase();
        if p.contains('*') || p.contains('?') {
            glob(&p.chars().collect::<Vec<_>>(), &n.chars().collect::<Vec<_>>())
        } else {
            n.contains(&p)
        }
    };
    let (mut any_inc, mut inc_hit) = (false, false);
    for p in f.split(|c| c == ';' || c == ' ').filter(|p| !p.is_empty()) {
        match p.strip_prefix('-').or_else(|| p.strip_prefix('!')) {
            Some(x) if !x.is_empty() => {
                if hit(x) {
                    return false;
                }
            }
            _ => {
                any_inc = true;
                inc_hit |= hit(p);
            }
        }
    }
    !any_inc || inc_hit
}
/// 프로그램이 잠깐 만드는 임시 파일 (엑셀·워드의 ~$…, .tmp, Thumbs.db, desktop.ini)
pub fn is_temp(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("~$") || n.ends_with(".tmp") || n == "thumbs.db" || n == "desktop.ini"
}
/// * 와 ? 를 쓰는 이름 맞추기. 되돌아갈 자리 하나만 기억하는 방식이라 * 가 많아도 느려지지 않음
fn glob(p: &[char], s: &[char]) -> bool {
    let (mut pi, mut si, mut star, mut mark) = (0usize, 0usize, None::<usize>, 0usize);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn human(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let u = ["KB", "MB", "GB", "TB"];
    let mut f = n as f64 / 1024.0;
    let mut i = 0;
    while f >= 1024.0 && i < 3 {
        f /= 1024.0;
        i += 1;
    }
    if f >= 100.0 {
        format!("{f:.0} {}", u[i])
    } else {
        format!("{f:.1} {}", u[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn e(n: &str, dir: bool, t: u64) -> Entry {
        Entry {
            name: n.into(),
            path: n.into(),
            dir,
            size: t,
            mtime: Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(t)),
            ext: String::new(),
            hidden: false,
        }
    }
    fn names(v: &[Entry]) -> Vec<&str> {
        v.iter().map(|e| e.name.as_str()).collect()
    }
    #[test]
    fn natural_order() {
        let mut v = vec!["a10.txt", "A2.txt", "a1.txt", "1-10. x", "1-2. x", "가나.txt", "B.txt"];
        v.sort_by(|a, b| natural(a, b));
        assert_eq!(
            v,
            vec!["1-2. x", "1-10. x", "a1.txt", "A2.txt", "a10.txt", "B.txt", "가나.txt"]
        );
    }
    #[test]
    fn date_cycle() {
        let mut v = vec![
            e("f_old", false, 1),
            e("d_mid", true, 5),
            e("f_new", false, 9),
            e("d_old", true, 2),
        ];
        let s1 = Sort::default().click(3);
        assert_eq!((s1.desc, s1.mix), (true, false));
        sort(&mut v, s1);
        assert_eq!(names(&v), vec!["d_mid", "d_old", "f_new", "f_old"]);
        let s2 = s1.click(3);
        sort(&mut v, s2);
        assert_eq!(names(&v), vec!["f_new", "d_mid", "d_old", "f_old"]);
        let s3 = s2.click(3);
        sort(&mut v, s3);
        assert_eq!(names(&v), vec!["d_old", "d_mid", "f_old", "f_new"]);
        let s4 = s3.click(3);
        sort(&mut v, s4);
        assert_eq!(names(&v), vec!["f_old", "d_old", "d_mid", "f_new"]);
        assert_eq!(s4.click(3), s1);
        let n = s4.click(0);
        assert_eq!(n, Sort::default());
        assert!(n.click(0).desc);
    }
    #[test]
    fn filter() {
        assert!(matches("보고서.PDF", "*.pdf;*.docx"));
        assert!(matches("a.docx", "*.pdf *.docx"));
        assert!(!matches("a.xlsx", "*.pdf;*.docx"));
        assert!(!matches("보고서_초안.pdf", "*.pdf -초안"));
        assert!(matches("보고서_최종.pdf", "*.pdf -초안"));
        assert!(!matches("a.tmp", "!*.tmp"));
        assert!(matches("a.txt", "-*.tmp"));
        assert!(is_temp("~$보고서.xlsx") && is_temp("Thumbs.db") && !is_temp("a.txt"));
        assert!(matches("Term Sheet.xlsx", "term"));
        assert!(matches("x", ""));
        assert!(matches("a1.txt", "a?.txt"));
        assert_eq!(clean(Path::new("/a/b/../c/./d")), PathBuf::from("/a/c/d"));
        assert_eq!(clean(Path::new(PC)), PathBuf::from(PC));
        {
            use std::io::Write;
            let d = std::env::temp_dir().join(format!("ndir_z_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            let zf = d.join("묶음.zip");
            let mut zw = zip::ZipWriter::new(std::fs::File::create(&zf).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            zw.start_file("a.txt", o).unwrap();
            zw.write_all(b"A").unwrap();
            zw.start_file("안/b.txt", o).unwrap();
            zw.write_all(b"BB").unwrap();
            zw.finish().unwrap();
            let top = scan(&zf).unwrap();
            assert_eq!(
                top.iter().map(|e| (e.name.as_str(), e.dir)).collect::<Vec<_>>(),
                vec![("a.txt", false), ("안", true)]
            );
            let sub = scan(&zf.join("안")).unwrap();
            assert_eq!(sub.len(), 1);
            assert_eq!(sub[0].size, 2);
            assert_eq!(
                std::fs::read_to_string(zip_extract_one(&zf.join("안").join("b.txt"), &Default::default()).unwrap()).unwrap(),
                "BB"
            );
            assert!(split_zip(&d).is_none());
        }
        assert_eq!(human(500), "500 B");
        assert_eq!(human(1536), "1.5 KB");
    }
    #[test]
    fn glob_matches() {
        let g = |p: &str, s: &str| glob(&p.chars().collect::<Vec<_>>(), &s.chars().collect::<Vec<_>>());
        assert!(g("*.xlsx", "보고서.xlsx") && g("a*b*c", "aXXbYYc") && g("?bc", "abc") && g("*", "") && g("a**", "a"));
        assert!(!g("*.xlsx", "보고서.xls") && !g("?bc", "bc") && !g("a*b", "ac") && !g("", "a"));
        assert!(!g(&"*a".repeat(30), &"a".repeat(29)), "별표가 많아도 바로 끝나야 함");
    }

    #[test]
    fn kind_names() {
        assert_eq!(kind_name(true, ""), "파일 폴더");
        assert_eq!(kind_name(false, ""), "파일");
        // 등록되지 않은 확장자도 빈칸으로 두지 않는다 (Windows 는 PC 언어에 따라 "ZZQQ1 파일"/"ZZQQ1 File")
        assert!(kind_name(false, "zzqq1").to_uppercase().contains("ZZQQ1"));
        assert!(!kind_name(false, "txt").trim().is_empty());
    }
}
