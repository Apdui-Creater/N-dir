//! 조건으로 파일 고르기와, 글자를 쳐서 파일로 가기.
use crate::fsx::{self, Entry};
use crate::index;

#[derive(Clone, Copy, PartialEq)]
pub enum When {
    Any,
    Today,
    Days(i64),
    Range,
}
#[derive(Clone)]
pub struct Cond {
    pub name: String,
    pub regex: bool,
    pub min: String,
    pub max: String,
    pub when: When,
    pub from: String,
    pub to: String,
    pub dirs: bool,
}
impl Default for Cond {
    fn default() -> Self {
        Cond {
            name: String::new(),
            regex: false,
            min: String::new(),
            max: String::new(),
            when: When::Any,
            from: String::new(),
            to: String::new(),
            dirs: false,
        }
    }
}
/// 읽어 낸 조건
pub struct Rule {
    name: String,
    re: Option<regex_lite::Regex>,
    min: Option<u64>,
    max: Option<u64>,
    /// 수정한 때 (부터, 까지 — 끝은 넣지 않음)
    from: Option<i64>,
    to: Option<i64>,
    dirs: bool,
}

fn midnight(d: chrono::NaiveDate) -> Option<i64> {
    let t = d.and_hms_opt(0, 0, 0)?;
    // 여름 시간 때문에 0시가 없는 날은 한 시간 뒤로
    t.and_local_timezone(chrono::Local)
        .earliest()
        .or_else(|| (t + chrono::TimeDelta::hours(1)).and_local_timezone(chrono::Local).earliest())
        .map(|x| x.timestamp())
}
fn day(s: &str) -> Option<chrono::NaiveDate> {
    let s: String = s.trim().trim_end_matches('.').replace(['.', '/'], "-").replace(' ', "");
    chrono::NaiveDate::parse_from_str(&s, "%Y-%m-%d")
        .or_else(|_| chrono::NaiveDate::parse_from_str(&s, "%Y%m%d"))
        .ok()
}
/// "10" = 10 MB. 비어 있으면 조건 없음
fn mb(s: &str, what: &str) -> Result<Option<u64>, String> {
    let s = s.trim().replace(',', "");
    if s.is_empty() {
        return Ok(None);
    }
    match s.parse::<f64>() {
        Ok(v) if v >= 0.0 && v.is_finite() => Ok(Some((v * 1024.0 * 1024.0) as u64)),
        _ => Err(format!("{what} 크기는 숫자로 적어 주세요. 예: 10")),
    }
}
impl Cond {
    pub fn read(&self, today: chrono::NaiveDate) -> Result<Rule, String> {
        let name = self.name.trim().to_string();
        let re = if self.regex && !name.is_empty() {
            Some(
                regex_lite::RegexBuilder::new(&name)
                    .case_insensitive(true)
                    .build()
                    .map_err(|_| "정규식을 읽을 수 없습니다. 괄호나 기호를 확인해 주세요.".to_string())?,
            )
        } else {
            None
        };
        let (min, max) = (mb(&self.min, "가장 작은")?, mb(&self.max, "가장 큰")?);
        if let (Some(a), Some(b)) = (min, max) {
            if a > b {
                return Err("크기 범위의 앞이 뒤보다 큽니다.".into());
            }
        }
        let next = |d: chrono::NaiveDate| d.succ_opt().and_then(midnight);
        let (from, to) = match self.when {
            When::Any => (None, None),
            When::Today => (midnight(today), next(today)),
            // 오늘을 넣어 n 일
            When::Days(n) => (midnight(today - chrono::TimeDelta::days(n - 1)), next(today)),
            When::Range => {
                let get = |s: &str| -> Result<Option<chrono::NaiveDate>, String> {
                    if s.trim().is_empty() {
                        return Ok(None);
                    }
                    day(s).map(Some).ok_or("날짜는 2026-12-28 처럼 적어 주세요.".to_string())
                };
                let (a, b) = (get(&self.from)?, get(&self.to)?);
                if let (Some(a), Some(b)) = (a, b) {
                    if a > b {
                        return Err("날짜 범위의 앞이 뒤보다 늦습니다.".into());
                    }
                }
                (a.and_then(midnight), b.and_then(next))
            }
        };
        if name.is_empty() && min.is_none() && max.is_none() && from.is_none() && to.is_none() {
            return Err("조건을 하나 이상 적어 주세요.".into());
        }
        Ok(Rule {
            name,
            re,
            min,
            max,
            from,
            to,
            dirs: self.dirs,
        })
    }
}
impl Rule {
    pub fn hit(&self, e: &Entry) -> bool {
        if e.dir && !self.dirs {
            return false;
        }
        // 폴더는 크기를 모르므로 크기 조건이 있으면 맞지 않는 것으로 본다
        if (self.min.is_some() || self.max.is_some()) && e.dir {
            return false;
        }
        if self.min.is_some_and(|m| e.size < m) || self.max.is_some_and(|m| e.size > m) {
            return false;
        }
        if self.from.is_some() || self.to.is_some() {
            let Some(t) = e.mtime.map(|t| crate::walk::secs(Ok(t))) else {
                return false;
            };
            if self.from.is_some_and(|f| t < f) || self.to.is_some_and(|x| t >= x) {
                return false;
            }
        }
        match &self.re {
            Some(r) => r.is_match(&e.name),
            None => fsx::matches(&e.name, &self.name),
        }
    }
}

/// 글자를 쳐서 파일로 가기: 지금까지 친 글자
#[derive(Default)]
pub struct Typed {
    buf: String,
    at: Option<std::time::Instant>,
}
/// 이만큼 쉬었다 치면 새 낱말로 본다
const PAUSE: f32 = 1.0;

impl Typed {
    pub fn clear(&mut self) {
        *self = Typed::default();
    }
    /// 글자를 받아 갈 자리를 돌려준다. names = 목록에 보이는 차례의 이름, cur = 지금 줄
    pub fn push(&mut self, s: &str, names: &[&str], cur: Option<usize>, now: std::time::Instant) -> Option<usize> {
        if self.at.is_none_or(|t| (now - t).as_secs_f32() > PAUSE) {
            self.buf.clear();
        }
        // 첫 글자가 빈칸인 것은 이름을 치는 것이 아니다
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        if s.is_empty() || (self.buf.is_empty() && s.trim().is_empty()) {
            return None;
        }
        self.buf += &s;
        self.at = Some(now);
        seek(&self.buf, names, cur)
    }
}
/// 이름이 친 글자로 시작하는가: 0 = 그대로, 1 = 한/영 상태와 상관없이 같은 글쇠, 2 = 초성
fn starts(name: &str, typed: &str, how: u8) -> bool {
    match how {
        0 => name.to_lowercase().starts_with(&typed.to_lowercase()),
        1 => index::han_to_eng(name)
            .to_lowercase()
            .starts_with(&index::han_to_eng(typed).to_lowercase()),
        _ => {
            // 영문 상태에서 친 xt 도 ㅌㅅ 으로
            let cho: Vec<char> = typed
                .chars()
                .flat_map(|c| index::eng_to_han(&c.to_string()).chars().collect::<Vec<_>>())
                .collect();
            cho.iter().any(|c| index::is_cho(*c))
                && name.chars().count() >= cho.len()
                && cho
                    .iter()
                    .zip(name.chars())
                    .all(|(&p, c)| p == c || (index::is_cho(p) && index::cho_of(c) == Some(p)))
        }
    }
}
fn seek(typed: &str, names: &[&str], cur: Option<usize>) -> Option<usize> {
    let n = names.len();
    if n == 0 {
        return None;
    }
    let first: char = typed.chars().next()?;
    let one = typed.chars().count() == 1;
    let find = |from: usize, f: &dyn Fn(&str) -> bool| (0..n).map(|k| (from + k) % n).find(|&i| f(names[i]));
    let after = cur.map_or(0, |c| c + 1);
    if !one {
        // 이어 치는 중: 지금 줄부터 찾아, 아직 맞으면 그 자리에 있는다
        for how in 0..3 {
            if let Some(i) = find(cur.unwrap_or(0).min(n - 1), &|x| starts(x, typed, how)) {
                return Some(i);
            }
        }
        if !typed.chars().all(|c| c == first) {
            return None;
        }
    }
    // 한 글자, 또는 같은 글자를 거듭 침: 그 글자로 시작하는 다음 파일로
    let t = first.to_string();
    find(after, &|x| (0..3).any(|how| starts(x, &t, how)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant, UNIX_EPOCH};
    fn e(name: &str, size: u64, t: i64, dir: bool) -> Entry {
        Entry {
            name: name.into(),
            path: name.into(),
            dir,
            size,
            mtime: Some(UNIX_EPOCH + Duration::from_secs(t as u64)),
            ext: String::new(),
            hidden: false,
        }
    }
    #[test]
    fn conditions() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 22).unwrap();
        let noon = midnight(today).unwrap() + 12 * 3600;
        let m = 1024 * 1024;
        let v = [
            e("보고서.pdf", 5 * m, noon, false),
            e("사진.JPG", 20 * m, noon - 3 * 86400, false),
            e("old.pdf", 100, noon - 40 * 86400, false),
            e("폴더.pdf", 0, noon, true),
        ];
        let run = |c: Cond| -> Vec<usize> {
            let r = c.read(today).unwrap();
            (0..v.len()).filter(|&i| r.hit(&v[i])).collect()
        };
        let c = |f: &dyn Fn(&mut Cond)| {
            let mut c = Cond::default();
            f(&mut c);
            c
        };
        assert_eq!(run(c(&|c| c.name = "*.pdf".into())), [0, 2]);
        assert_eq!(run(c(&|c| c.name = "*.jpg;*.pdf".into())), [0, 1, 2]);
        assert_eq!(
            run(c(&|c| {
                c.name = "*.pdf".into();
                c.dirs = true
            })),
            [0, 2, 3]
        );
        assert_eq!(
            run(c(&|c| {
                c.name = "^(보고|old)".into();
                c.regex = true
            })),
            [0, 2]
        );
        assert_eq!(run(c(&|c| c.min = "5".into())), [0, 1]);
        assert_eq!(run(c(&|c| c.max = "5".into())), [0, 2]);
        assert_eq!(run(c(&|c| c.when = When::Today)), [0]);
        assert_eq!(run(c(&|c| c.when = When::Days(7))), [0, 1]);
        assert_eq!(
            run(c(&|c| {
                c.when = When::Range;
                c.from = "2026.12.1".into();
                c.to = "2026-12-19".into()
            })),
            [1],
            "끝 날짜도 넣는다"
        );
        for bad in [
            c(&|_| {}),
            c(&|c| c.min = "가".into()),
            c(&|c| {
                c.min = "5".into();
                c.max = "1".into()
            }),
            c(&|c| {
                c.name = "(".into();
                c.regex = true
            }),
            c(&|c| {
                c.when = When::Range;
                c.from = "어제".into()
            }),
            c(&|c| c.when = When::Range),
        ] {
            assert!(bad.read(today).is_err());
        }
    }
    #[test]
    fn typing_moves() {
        let v = ["alpha", "apple", "Banana", "마감", "투심 보고서", "투자 계획", "xt.txt"];
        let mut t = Typed::default();
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        assert_eq!(t.push("a", &v, None, at(0)), Some(0));
        assert_eq!(t.push("p", &v, Some(0), at(100)), Some(1), "이어 치면 앞글자가 더해진다");
        assert_eq!(
            t.push("b", &v, Some(1), at(2000)),
            Some(2),
            "쉬었다 치면 새로 시작하고 대소문자는 가리지 않는다"
        );
        // 같은 글자를 거듭 치면 다음으로. 영문 상태의 a 는 ㅁ 글쇠이기도 하다
        assert_eq!(t.push("a", &v, Some(2), at(4000)), Some(3));
        assert_eq!(t.push("a", &v, Some(3), at(4100)), Some(0));
        assert_eq!(t.push("a", &v, Some(0), at(4200)), Some(1));
        // 영문 상태에서 한글 이름을 침 (투심 = xntla)
        let mut cur = Some(0);
        for (i, k) in ["x", "n", "t", "l"].iter().enumerate() {
            cur = t.push(k, &v, cur, at(6000 + i as u64 * 50)).or(cur);
        }
        assert_eq!(cur, Some(4));
        assert_eq!(seek("ㅌㅈ", &v, None), Some(5), "초성");
        assert_eq!(seek("xw", &v, None), Some(5), "영문 상태의 초성");
        assert_eq!(seek("xt", &v, None), Some(6), "그대로 맞는 이름이 먼저");
        assert_eq!(seek("투", &v, Some(4)), Some(5));
        assert_eq!(seek("없다", &v, None), None);
        assert_eq!(t.push(" ", &v, None, at(9000)), None);
        assert_eq!(t.push("a", &[], None, at(9100)), None);
    }
}
