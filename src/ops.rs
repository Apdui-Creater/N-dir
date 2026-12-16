//! 파일 작업: 복사·이동·삭제·이름 바꾸기·새 폴더. 덮어쓰지 않는다. 항목마다 성공/실패를 따로 돌려준다.
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct Outcome { pub done: Vec<PathBuf>, pub made: Vec<PathBuf>, pub failed: Vec<(PathBuf, String)> }

/// 같은 이름이 있으면 "이름 - 복사본", "이름 - 복사본 (2)" … 로 비켜 간 경로
pub fn free_name(dir: &Path, name: &str, tag: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() { return p; }
    let (stem, ext) = match name.rfind('.') { Some(i) if i > 0 && !dir.join(name).is_dir() => (&name[..i], &name[i..]), _ => (name, "") };
    for n in 1.. {
        let cand = if n == 1 && !tag.is_empty() { format!("{stem}{tag}{ext}") } else if tag.is_empty() { format!("{stem} ({}){ext}", n + 1) } else { format!("{stem}{tag} ({n}){ext}") };
        let c = dir.join(cand);
        if !c.exists() { return c; }
    }
    unreachable!()
}

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    if src.is_dir() {
        std::fs::create_dir(dst)?;
        for e in std::fs::read_dir(src)? { let e = e?; copy_tree(&e.path(), &dst.join(e.file_name()))?; }
        Ok(())
    } else { std::fs::copy(src, dst).map(|_| ()) }
}

/// srcs 를 dest 폴더에 복사(cut 이면 이동). 이동할 곳에 같은 이름이 있으면 그 항목은 실패로 남긴다(덮어쓰지 않음)
pub fn transfer(srcs: &[PathBuf], dest: &Path, cut: bool) -> Outcome {
    let mut o = Outcome::default();
    for s in srcs {
        let Some(name) = s.file_name().map(|n| n.to_string_lossy().into_owned()) else { o.failed.push((s.clone(), "이름을 알 수 없음".into())); continue };
        if !s.exists() { o.failed.push((s.clone(), "원본이 없음".into())); continue; }
        if dest.starts_with(s) { o.failed.push((s.clone(), "자기 자신 안으로는 넣을 수 없음".into())); continue; }
        let r = if cut {
            if s.parent() == Some(dest) { o.done.push(s.clone()); continue; } // 같은 자리: 할 일 없음
            let to = dest.join(&name);
            if to.exists() { Err("같은 이름이 이미 있음".to_string()) }
            else { std::fs::rename(s, &to).or_else(|_| copy_tree(s, &to).and_then(|_| if s.is_dir() { std::fs::remove_dir_all(s) } else { std::fs::remove_file(s) })).map(|_| to).map_err(|e| e.to_string()) }
        } else {
            let to = free_name(dest, &name, " - 복사본");
            copy_tree(s, &to).map(|_| to).map_err(|e| e.to_string())
        };
        match r { Ok(to) => { o.done.push(s.clone()); o.made.push(to); } Err(e) => o.failed.push((s.clone(), e)) }
    }
    o
}

pub fn to_trash(paths: &[PathBuf]) -> Outcome {
    let mut o = Outcome::default();
    for p in paths { match trash::delete(p) { Ok(_) => o.done.push(p.clone()), Err(e) => o.failed.push((p.clone(), e.to_string())) } }
    o
}

pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf, String> {
    let n = new_name.trim();
    if n.is_empty() || n.contains(['/', '\\']) || (cfg!(windows) && n.contains(['<', '>', ':', '"', '|', '?', '*'])) { return Err("쓸 수 없는 이름".into()); }
    let to = path.parent().ok_or("위치를 알 수 없음")?.join(n);
    if to == path { return Ok(to); }
    if to.exists() && !(cfg!(windows) && to.to_string_lossy().to_lowercase() == path.to_string_lossy().to_lowercase()) { return Err("같은 이름이 이미 있음".into()); }
    std::fs::rename(path, &to).map(|_| to).map_err(|e| e.to_string())
}

pub fn new_folder(dir: &Path) -> Result<PathBuf, String> {
    let p = free_name(dir, "새 폴더", "");
    std::fs::create_dir(&p).map(|_| p).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tmp(tag: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("ndir_t_{tag}_{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); d }
    #[test] fn copy_never_overwrites() {
        let d = tmp("copy"); let (a, b) = (d.join("a"), d.join("b")); std::fs::create_dir_all(a.join("sub")).unwrap(); std::fs::create_dir(&b).unwrap();
        std::fs::write(a.join("x.txt"), "1").unwrap(); std::fs::write(a.join("sub/y.txt"), "2").unwrap(); std::fs::write(b.join("x.txt"), "old").unwrap();
        let o = transfer(&[a.join("x.txt"), a.join("sub")], &b, false);
        assert_eq!((o.done.len(), o.failed.len()), (2, 0));
        assert_eq!(std::fs::read_to_string(b.join("x.txt")).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(b.join("x - 복사본.txt")).unwrap(), "1");
        assert!(b.join("sub/y.txt").exists());
        transfer(&[a.join("x.txt")], &b, false); assert!(b.join("x - 복사본 (2).txt").exists());
        transfer(&[a.join("x.txt")], &a, false); assert!(a.join("x - 복사본.txt").exists());
    }
    #[test] fn move_reports_each_item() {
        let d = tmp("move"); let (a, b) = (d.join("a"), d.join("b")); std::fs::create_dir(&a).unwrap(); std::fs::create_dir(&b).unwrap();
        for n in ["1.txt", "2.txt", "3.txt"] { std::fs::write(a.join(n), n).unwrap(); }
        std::fs::write(b.join("2.txt"), "keep").unwrap();
        let o = transfer(&[a.join("1.txt"), a.join("2.txt"), a.join("3.txt"), a.join("없음.txt")], &b, true);
        assert_eq!(o.done, vec![a.join("1.txt"), a.join("3.txt")]);
        assert_eq!(o.failed.iter().map(|f| f.0.clone()).collect::<Vec<_>>(), vec![a.join("2.txt"), a.join("없음.txt")]);
        assert!(a.join("2.txt").exists() && std::fs::read_to_string(b.join("2.txt")).unwrap() == "keep", "실패한 것은 원래 자리에 그대로");
        assert!(transfer(&[a.clone()], &a.join("in"), true).failed.len() == 1);
    }
    #[test] fn rename_and_new_folder() {
        let d = tmp("ren"); std::fs::write(d.join("a.txt"), "").unwrap(); std::fs::write(d.join("b.txt"), "").unwrap();
        assert!(rename(&d.join("a.txt"), "b.txt").is_err()); assert!(rename(&d.join("a.txt"), "a/b").is_err()); assert!(rename(&d.join("a.txt"), "  ").is_err());
        assert_eq!(rename(&d.join("a.txt"), "한글 이름.txt").unwrap(), d.join("한글 이름.txt"));
        assert_eq!(new_folder(&d).unwrap(), d.join("새 폴더")); assert_eq!(new_folder(&d).unwrap(), d.join("새 폴더 (2)"));
    }
}
