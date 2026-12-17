//! 찾기와 폴더 크기 계산 (다른 스레드에서 실행). 접근하지 못한 폴더를 빠뜨리지 않고 알려 준다.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

pub enum FindMsg { Hits(Vec<PathBuf>), Skip(PathBuf), Done { limit: bool } }

/// root 아래에서 이름이 query 에 맞는 항목을 찾음. 한도는 항목 하나마다 검사해서 정확히 limit 개에서 멈춤
pub fn find(root: PathBuf, query: String, cancel: Arc<AtomicBool>, limit: usize, tx: Sender<FindMsg>, wake: impl Fn()) {
    let (mut stack, mut count, mut batch) = (vec![root], 0usize, Vec::new());
    let mut hit_limit = false;
    'walk: while let Some(dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) { break; }
        let rd = match std::fs::read_dir(&dir) { Ok(r) => r, Err(_) => { let _ = tx.send(FindMsg::Skip(dir)); continue; } };
        let mut subs = vec![];
        for e in rd.flatten() {
            let p = e.path();
            if crate::fsx::matches(&e.file_name().to_string_lossy(), &query) {
                batch.push(p.clone()); count += 1;
                if count >= limit { hit_limit = true; break 'walk; }
            }
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) { subs.push(p); }
        }
        subs.sort(); subs.reverse(); stack.extend(subs);
        if !batch.is_empty() { let _ = tx.send(FindMsg::Hits(std::mem::take(&mut batch))); wake(); }
    }
    if !batch.is_empty() { let _ = tx.send(FindMsg::Hits(batch)); }
    let _ = tx.send(FindMsg::Done { limit: hit_limit }); wake();
}

/// 폴더 전체 크기. 읽지 못한 하위 폴더 수를 skipped 에 더함
pub fn dir_size(root: &Path, skipped: &mut usize, cancel: &AtomicBool) -> u64 {
    let (mut stack, mut total) = (vec![root.to_path_buf()], 0u64);
    while let Some(d) = stack.pop() {
        if cancel.load(Ordering::Relaxed) { break; }
        let rd = match std::fs::read_dir(&d) { Ok(r) => r, Err(_) => { *skipped += 1; continue; } };
        for e in rd.flatten() {
            match e.metadata() { Ok(m) if m.is_dir() => stack.push(e.path()), Ok(m) => total += m.len(), Err(_) => *skipped += 1 }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn find_and_size() {
        let d = std::env::temp_dir().join(format!("ndir_x_{}", std::process::id())); let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        for (p, n) in [("x1.pdf", 10), ("a/x2.pdf", 20), ("a/b/x3.pdf", 30), ("a/b/y.txt", 5)] { std::fs::write(d.join(p), vec![0u8; n]).unwrap(); }
        let run = |q: &str, limit| { let (tx, rx) = std::sync::mpsc::channel(); find(d.clone(), q.into(), Arc::new(AtomicBool::new(false)), limit, tx, || {});
            let (mut hits, mut lim) = (vec![], false); for m in rx.try_iter() { match m { FindMsg::Hits(v) => hits.extend(v), FindMsg::Done { limit } => lim = limit, _ => {} } } (hits.len(), lim) };
        assert_eq!(run("*.pdf", 100), (3, false));
        assert_eq!(run("*.pdf", 2), (2, true), "한도는 정확히 그 수에서 멈춤");
        assert_eq!(run("b", 100), (1, false));
        let mut sk = 0; assert_eq!(dir_size(&d, &mut sk, &AtomicBool::new(false)), 65); assert_eq!(sk, 0);
        assert_eq!(dir_size(&d.join("없음"), &mut sk, &AtomicBool::new(false)), 0); assert_eq!(sk, 1);
    }
}
