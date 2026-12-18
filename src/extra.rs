//! 찾기와 폴더 크기 계산 (다른 스레드에서 실행). 접근하지 못한 폴더를 빠뜨리지 않고 알려 준다.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;

pub enum FindMsg {
    Hits(Vec<PathBuf>),
    Skip(PathBuf),
    Done { limit: bool },
}

/// root 아래에서 이름이 query 에 맞는 항목을 찾음. 한도는 항목 하나마다 검사해서 정확히 limit 개에서 멈춤
pub fn find(root: PathBuf, query: String, cancel: Arc<AtomicBool>, limit: usize, tx: Sender<FindMsg>, wake: impl Fn()) {
    let (mut stack, mut count, mut batch) = (vec![root], 0usize, Vec::new());
    let mut hit_limit = false;
    'walk: while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let rd = match std::fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => {
                let _ = tx.send(FindMsg::Skip(dir));
                continue;
            }
        };
        let mut subs = vec![];
        for e in rd.flatten() {
            let p = e.path();
            if crate::fsx::matches(&e.file_name().to_string_lossy(), &query) {
                batch.push(p.clone());
                count += 1;
                if count >= limit {
                    hit_limit = true;
                    break 'walk;
                }
            }
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                subs.push(p);
            }
        }
        subs.sort();
        subs.reverse();
        stack.extend(subs);
        if !batch.is_empty() {
            let _ = tx.send(FindMsg::Hits(std::mem::take(&mut batch)));
            wake();
        }
    }
    if !batch.is_empty() {
        let _ = tx.send(FindMsg::Hits(batch));
    }
    let _ = tx.send(FindMsg::Done { limit: hit_limit });
    wake();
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
    let head = ["이름", "수정한 날짜", "종류", "크기"];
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
                "<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><title>{t}</title><style>body{{font-family:'Malgun Gothic',sans-serif;font-size:12px}}table{{border-collapse:collapse;width:100%}}th,td{{border:1px solid #bbb;padding:3px 6px;text-align:left}}th{{background:#eee}}td:last-child{{text-align:right}}</style></head><body><h3>{t}</h3><p>{n}개 항목</p><table><tr>",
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
        let run = |q: &str, limit| {
            let (tx, rx) = std::sync::mpsc::channel();
            find(d.clone(), q.into(), Arc::new(AtomicBool::new(false)), limit, tx, || {});
            let (mut hits, mut lim) = (vec![], false);
            for m in rx.try_iter() {
                match m {
                    FindMsg::Hits(v) => hits.extend(v),
                    FindMsg::Done { limit } => lim = limit,
                    _ => {}
                }
            }
            (hits.len(), lim)
        };
        assert_eq!(run("*.pdf", 100), (3, false));
        assert_eq!(run("*.pdf", 2), (2, true), "한도는 정확히 그 수에서 멈춤");
        assert_eq!(run("b", 100), (1, false));
        let rows = vec![[
            "a,b \"x\".txt".to_string(),
            "2026-12-17 10:00".into(),
            "TXT 파일".into(),
            "1 KB".into(),
        ]];
        assert!(list_text("t", &rows, 1).contains("\"a,b \"\"x\"\".txt\",\"2026-12-17 10:00\""));
        assert!(list_text("<t>", &rows, 2).contains("&lt;t&gt;"));
        assert!(list_text("t", &rows, 0).contains("이름\t수정한 날짜"));
        let mut sk = 0;
        assert_eq!(dir_size(&d, &mut sk, &AtomicBool::new(false)), 65);
        assert_eq!(sk, 0);
        assert_eq!(dir_size(&d.join("없음"), &mut sk, &AtomicBool::new(false)), 0);
        assert_eq!(sk, 1);
    }
}
