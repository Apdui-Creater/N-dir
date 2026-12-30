//! ZIP 안의 이름과 시각, "인터넷에서 받음" 표시. 풀기와 묶기는 ops.rs, 목록 보기는 fsx.rs
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// ZIP 에 적힌 이름을 글자로. 한국어 Windows 의 탐색기나 예전 압축 프로그램은 UTF-8 이 아니라 CP949 로 적는다.
/// UTF-8 도 CP949 도 아니면 None (부품이 읽은 이름을 그대로 쓴다)
fn decode(raw: &[u8]) -> Option<String> {
    if let Ok(s) = std::str::from_utf8(raw) {
        return Some(s.to_string());
    }
    let (s, bad) = encoding_rs::EUC_KR.decode_without_bom_handling(raw);
    (!bad).then(|| s.into_owned())
}
/// 풀 폴더 안의 자리. 폴더 밖으로 나가거나(..) 드라이브·맨 위에서 시작하는 이름은 None.
/// 글자를 바꾼 뒤의 이름으로 본다: CP949 에서는 글자의 뒤쪽 바이트가 \ 와 같을 수 있어, 바꾸기 전에 보면 틀린다
fn inside(name: &str) -> Option<PathBuf> {
    let name = name.replace('\\', "/");
    if name.contains('\0') || name.starts_with('/') || (cfg!(windows) && name.contains(':')) {
        return None;
    }
    let mut out = PathBuf::new();
    for c in Path::new(&name).components() {
        match c {
            Component::Normal(x) => out.push(x),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}
/// 글자로 바꾼 이름
pub fn name_of<R: std::io::Read + ?Sized>(f: &zip::read::ZipFile<'_, R>) -> Option<String> {
    decode(f.name_raw()).or_else(|| f.name().ok().map(|n| n.into_owned()))
}
/// (풀 자리, 폴더인가)
pub fn place_of<R: std::io::Read + ?Sized>(f: &zip::read::ZipFile<'_, R>) -> Option<(PathBuf, bool)> {
    let name = name_of(f)?;
    let dir = name.ends_with(['/', '\\']);
    Some((inside(&name)?, dir))
}

/// ZIP 에 적을 시각 (PC 시각). ZIP 이 적을 수 없는 해(1980년 이전 등)면 None
pub fn stamp(t: SystemTime) -> Option<zip::DateTime> {
    use chrono::{Datelike, Timelike};
    let t = chrono::DateTime::<chrono::Local>::from(t);
    zip::DateTime::from_date_and_time(
        u16::try_from(t.year()).ok()?,
        t.month() as u8,
        t.day() as u8,
        t.hour() as u8,
        t.minute() as u8,
        t.second() as u8,
    )
    .ok()
}
/// ZIP 에 적힌 수정한 시각. 세계 시각으로 따로 적힌 것이 있으면 그것을 쓴다. 적지 않은 것(1980-01-01 0시)은 None
pub fn time_of<R: std::io::Read>(f: &zip::read::ZipFile<'_, R>) -> Option<SystemTime> {
    use chrono::TimeZone;
    for x in f.extra_data_fields() {
        if let zip::extra_fields::ExtraField::ExtendedTimestamp(x) = x {
            if let Some(s) = x.mod_time().filter(|s| *s > 0) {
                return Some(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s.into()));
            }
        }
    }
    let t = f.last_modified()?;
    if (t.year(), t.month(), t.day(), t.hour(), t.minute(), t.second()) == (1980, 1, 1, 0, 0, 0) {
        return None;
    }
    chrono::Local
        .with_ymd_and_hms(
            t.year().into(),
            t.month().into(),
            t.day().into(),
            t.hour().into(),
            t.minute().into(),
            t.second().into(),
        )
        .earliest()
        .map(SystemTime::from)
}

/// 파일에 붙은 "인터넷에서 받음" 표시. 이것이 있어야 Windows 가 받은 실행 파일을 열 때 경고하고 문서를 제한된 보기로 연다
#[cfg(windows)]
pub fn mark(p: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut v = vec![];
    std::fs::File::open(stream(p))
        .ok()?
        .take(64 * 1024)
        .read_to_end(&mut v)
        .ok()?;
    (!v.is_empty()).then_some(v)
}
/// 표시를 옮겨 적는다. 표시를 적을 수 없는 디스크(USB 의 FAT 등)에서는 그냥 넘어간다: 탐색기도 그렇다
#[cfg(windows)]
pub fn set_mark(p: &Path, mark: &[u8]) {
    let _ = std::fs::write(stream(p), mark);
}
#[cfg(windows)]
fn stream(p: &Path) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let mut s = std::ffi::OsString::from_wide(&crate::win::long_wide(p));
    s.push(":Zone.Identifier");
    s.into()
}
#[cfg(not(windows))]
pub fn mark(_p: &Path) -> Option<Vec<u8>> {
    None
}
#[cfg(not(windows))]
pub fn set_mark(_p: &Path, _mark: &[u8]) {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names() {
        let cp = |s: &str| encoding_rs::EUC_KR.encode(s).0.into_owned();
        assert_eq!(
            decode(&cp("계약서/보고서 최종.txt")).as_deref(),
            Some("계약서/보고서 최종.txt")
        );
        assert_eq!(decode("계약서/a.txt".as_bytes()).as_deref(), Some("계약서/a.txt"));
        assert_eq!(
            decode(&cp("똠방각하.txt")).as_deref(),
            Some("똠방각하.txt"),
            "CP949 에만 있는 글자"
        );
        assert_eq!(decode(b"caf\x82"), None);
        assert_eq!(inside("a/./b.txt"), Some(PathBuf::from("a/b.txt")));
        assert_eq!(inside("a\\b.txt"), Some(PathBuf::from("a/b.txt")));
        for bad in ["../a", "a/../../b", "/etc/a", "\\\\서버\\a", "a\0b", ""] {
            assert_eq!(inside(bad), None, "{bad:?}");
        }
        if cfg!(windows) {
            assert!(inside("C:/a").is_none() && inside("C:a").is_none() && inside("a.txt:x").is_none());
        }
    }
    #[test]
    fn times() {
        let t = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let z = stamp(t).unwrap();
        assert_eq!((z.year(), z.month()), (2023, 11));
        assert!(stamp(SystemTime::UNIX_EPOCH).is_none(), "1970년은 ZIP 에 적을 수 없다");
    }
    #[cfg(windows)]
    #[test]
    fn mark_moves() {
        let d = crate::walk::temp("zone_mark");
        let (a, b) = (d.join("a.txt"), d.join("b.txt"));
        std::fs::write(&a, "1").unwrap();
        std::fs::write(&b, "2").unwrap();
        assert_eq!(mark(&a), None);
        set_mark(&a, b"[ZoneTransfer]\r\nZoneId=3\r\n");
        set_mark(&b, &mark(&a).unwrap());
        assert_eq!(mark(&b).unwrap(), b"[ZoneTransfer]\r\nZoneId=3\r\n");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "2", "내용은 그대로");
    }
}
