//! 찾기와 폴더 크기 계산 (다른 스레드에서 실행). 접근하지 못한 폴더를 빠뜨리지 않고 알려 준다.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

pub enum FindMsg {
    /// 찾은 파일과 수정 시각(1970년부터의 초)
    Hits(Vec<(PathBuf, i64)>),
    Skip(PathBuf),
    /// 폴더는 열었지만 읽지 못한 항목 수 (항목을 읽다 오류가 났거나 종류를 알 수 없었던 것)
    Missed(usize),
    /// 맞는 파일의 전체 수 (색인에서 찾았을 때)
    Total(usize),
    /// 색인에는 있었지만 지금은 없는 파일 (색인을 만든 뒤에 지워짐): 결과에서 뺀다
    Gone(Vec<PathBuf>),
    Done,
}

/// roots 아래에서 이름이 query 에 맞는 **파일**을 찾음 (폴더는 결과에 넣지 않음). 여러 스레드가 폴더를 나눠 훑는다.
/// skip_system 이면 드라이브 맨 위의 시스템 폴더(Windows, 휴지통 등)는 건너뜀 — 디스크 전체를 찾을 때 쓴다.
/// 연결 폴더(심볼릭 링크·정션)는 따라가지 않으므로 돌고 도는 구조에서도 끝난다. 찾는 대로 묶음으로 보내고, 다 끝나면 Done
pub fn find(
    roots: Vec<PathBuf>,
    query: String,
    cancel: Arc<AtomicBool>,
    skip_system: bool,
    tx: Sender<FindMsg>,
    wake: impl Fn() + Sync,
) {
    use std::sync::{Condvar, Mutex};
    struct Queue {
        dirs: Vec<PathBuf>,
        busy: usize, // 지금 폴더를 읽고 있는 스레드 수 (0 이고 dirs 도 비면 끝)
    }
    let q = (Mutex::new(Queue { dirs: roots, busy: 0 }), Condvar::new());
    let t0 = std::time::Instant::now();
    let last_wake = std::sync::atomic::AtomicU64::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let dir = {
                        let mut g = q.0.lock().unwrap();
                        loop {
                            if cancel.load(Ordering::Relaxed) {
                                q.1.notify_all();
                                return;
                            }
                            if let Some(d) = g.dirs.pop() {
                                g.busy += 1;
                                break d;
                            }
                            if g.busy == 0 {
                                q.1.notify_all();
                                return;
                            }
                            g = q.1.wait(g).unwrap();
                        }
                    };
                    let at_root = dir.parent().is_none();
                    let (mut subs, mut hits) = (vec![], vec![]);
                    match std::fs::read_dir(&dir) {
                        Err(_) => {
                            let _ = tx.send(FindMsg::Skip(dir));
                        }
                        Ok(rd) => {
                            let mut missed = 0;
                            for (k, e) in rd.enumerate() {
                                // 항목이 아주 많은 폴더(네트워크 등)에서도 [중지]가 바로 먹도록 가끔 확인
                                if k % 256 == 255 && cancel.load(Ordering::Relaxed) {
                                    break;
                                }
                                // 항목을 읽다 오류가 나거나 종류를 알 수 없으면 조용히 버리지 않고 센다
                                let Some((e, ft)) = e.ok().and_then(|e| crate::index::file_type(&e).map(|t| (e, t))) else {
                                    missed += 1;
                                    continue;
                                };
                                let name = e.file_name();
                                let name = name.to_string_lossy();
                                // 색인과 같은 기준: 숨김·시스템 파일, 문서를 열 때 생기는 ~$ 임시 파일, 숨김 폴더는 뺀다
                                if crate::index::hidden(&e, &name, ft.is_dir()) {
                                    continue;
                                }
                                if ft.is_dir() {
                                    if !(skip_system && at_root && system_dir(&name)) {
                                        subs.push(e.path());
                                    }
                                } else if ft.is_file() && crate::fsx::matches(&name, &query) {
                                    let when = e
                                        .metadata()
                                        .ok()
                                        .and_then(|m| m.modified().ok())
                                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                        .map_or(0, |d| d.as_secs() as i64);
                                    hits.push((e.path(), when));
                                }
                            }
                            if missed > 0 {
                                let _ = tx.send(FindMsg::Missed(missed));
                            }
                        }
                    }
                    if !hits.is_empty() {
                        let _ = tx.send(FindMsg::Hits(hits));
                        // 화면을 깨우는 것은 0.15초에 한 번만 (찾은 묶음마다 깨우면 화면 그리기가 찾기를 방해한다)
                        let now = t0.elapsed().as_millis() as u64;
                        if now.saturating_sub(last_wake.load(Ordering::Relaxed)) > 150 {
                            last_wake.store(now, Ordering::Relaxed);
                            wake();
                        }
                    }
                    let mut g = q.0.lock().unwrap();
                    g.dirs.extend(subs);
                    g.busy -= 1;
                    q.1.notify_all();
                }
            });
        }
    });
    let _ = tx.send(FindMsg::Done);
    wake();
}

/// 드라이브 맨 위에 있는 시스템 폴더인가 (디스크 전체를 찾을 때 건너뜀)
fn system_dir(name: &str) -> bool {
    name.starts_with('$')
        || ["windows", "system volume information", "recovery", "perflogs"]
            .iter()
            .any(|s| name.eq_ignore_ascii_case(s))
}

/// 폴더 전체 크기. 읽지 못한 하위 폴더 수를 skipped 에 더함.
/// 연결 폴더(심볼릭 링크·정션)는 따라가지 않음: 항목 자신의 정보(e.metadata)로 보면 폴더가 아니라 링크로 나오므로 그 안으로 들어가지 않는다 → 돌고 도는 구조에서도 끝남
pub fn dir_size(root: &Path, skipped: &mut usize, cancel: &AtomicBool) -> u64 {
    let (mut stack, mut total) = (vec![root.to_path_buf()], 0u64);
    while let Some(d) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let rd = match std::fs::read_dir(&d) {
            Ok(r) => r,
            Err(_) => {
                *skipped += 1;
                continue;
            }
        };
        for e in rd.flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => stack.push(e.path()),
                Ok(m) => total += m.len(),
                Err(_) => *skipped += 1,
            }
        }
    }
    total
}

/// 파일 목록을 글자로 만듦. kind: 0 = TXT(탭으로 구분), 1 = CSV(엑셀용), 2 = HTML(인쇄용)
pub fn list_text(title: &str, rows: &[[String; 4]], kind: u8) -> String {
    let head = ["이름", "수정한 날짜", "크기", "유형"];
    match kind {
        0 => {
            let mut o = format!("{title}\r\n{}\r\n", head.join("\t"));
            for r in rows {
                o += &r.join("\t");
                o += "\r\n";
            }
            o
        }
        1 => {
            let q = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
            let mut o = String::from("\u{feff}");
            o += &head.iter().map(|h| q(h)).collect::<Vec<_>>().join(",");
            o += "\r\n";
            for r in rows {
                o += &r.iter().map(|c| q(c)).collect::<Vec<_>>().join(",");
                o += "\r\n";
            }
            o
        }
        _ => {
            let e = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            let mut o = format!(
                "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><title>{t}</title><style>body{{font-family:'Malgun Gothic',sans-serif;font-size:12px}}table{{border-collapse:collapse;width:100%}}th,td{{border:1px solid #bbb;padding:3px 6px;text-align:left}}th{{background:#eee}}td:nth-child(3){{text-align:right}}</style></head><body><h3>{t}</h3><p>{n}개 항목</p><table><tr>",
                t = e(title),
                n = rows.len()
            );
            for h in head {
                o += &format!("<th>{h}</th>");
            }
            o += "</tr>";
            for r in rows {
                o += "<tr>";
                for c in r {
                    o += &format!("<td>{}</td>", e(c));
                }
                o += "</tr>";
            }
            o + "</table></body></html>"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn find_and_size() {
        let d = std::env::temp_dir().join(format!("ndir_x_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        for (p, n) in [("x1.pdf", 10), ("a/x2.pdf", 20), ("a/b/x3.pdf", 30), ("a/b/y.txt", 5)] {
            std::fs::write(d.join(p), vec![0u8; n]).unwrap();
        }
        let run = |q: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            find(vec![d.clone()], q.into(), Arc::new(AtomicBool::new(false)), false, tx, || {});
            let (mut hits, mut done) = (vec![], false);
            for m in rx.try_iter() {
                match m {
                    FindMsg::Hits(v) => hits.extend(v),
                    FindMsg::Done => done = true,
                    _ => {}
                }
            }
            assert!(hits.iter().all(|h| h.1 > 0), "수정 시각이 함께 온다");
            (hits.len(), done)
        };
        assert_eq!(run("*.pdf"), (3, true));
        assert_eq!(run("y"), (1, true));
        assert_eq!(run("b"), (0, true), "폴더(a/b)는 결과에 넣지 않는다");
        assert!(system_dir("$Recycle.Bin") && system_dir("WINDOWS") && !system_dir("Users"));
        let rows = vec![[
            "a,b \"x\".txt".to_string(),
            "2026-12-17 10:00".into(),
            "1 KB".into(),
            "TXT 파일".into(),
        ]];
        assert!(list_text("t", &rows, 1).contains("\"a,b \"\"x\"\".txt\",\"2026-12-17 10:00\""));
        assert!(list_text("<t>", &rows, 2).contains("&lt;t&gt;"));
        assert!(list_text("t", &rows, 0).contains("이름\t수정한 날짜\t크기\t유형"));
        let mut sk = 0;
        assert_eq!(dir_size(&d, &mut sk, &AtomicBool::new(false)), 65);
        assert_eq!(sk, 0);
        assert_eq!(dir_size(&d.join("없음"), &mut sk, &AtomicBool::new(false)), 0);
        assert_eq!(sk, 1);
    }
}
