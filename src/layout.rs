//! 창 배치 나무와 구분선 계산 (화면 도구와 무관한 순수 계산 — 단위 시험 대상)
use serde::{Deserialize, Serialize};

pub type PaneId = u32;
pub const GAP: f32 = 5.0; // 구분선 두께
pub const MIN: f32 = 90.0; // 창 최소 크기
pub const SNAP: f32 = 9.0; // 달라붙는 거리

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Node {
    Pane(PaneId),
    /// side = true 면 자식이 좌우로 놓임(구분선은 세로줄)
    Split {
        side: bool,
        kids: Vec<Node>,
        fr: Vec<f32>,
    },
}

/// 구분선 하나. pos 는 구분선 가운데의 x(세로줄) 또는 y(가로줄)
#[derive(Clone, Debug)]
pub struct Div {
    pub path: Vec<usize>, // 이 구분선이 속한 Split 까지의 경로
    pub idx: usize,       // kids[idx] 와 kids[idx+1] 사이
    pub side: bool,       // true = 세로줄(좌우 조절)
    pub pos: f32,
    pub lo: f32,
    pub hi: f32, // 구분선이 뻗은 범위(세로줄이면 y 범위)
    pub a0: f32,
    pub b1: f32, // 앞 창의 시작, 뒤 창의 끝
}
impl Div {
    pub fn min(&self) -> f32 {
        self.a0 + MIN
    }
    pub fn max(&self) -> f32 {
        self.b1 - MIN
    }
}

impl Node {
    pub fn panes(&self, out: &mut Vec<PaneId>) {
        match self {
            Node::Pane(p) => out.push(*p),
            Node::Split { kids, .. } => kids.iter().for_each(|k| k.panes(out)),
        }
    }
    pub fn pane_list(&self) -> Vec<PaneId> {
        let mut v = vec![];
        self.panes(&mut v);
        v
    }

    pub fn place(&self, r: R, path: &mut Vec<usize>, panes: &mut Vec<(PaneId, R)>, divs: &mut Vec<Div>) {
        match self {
            Node::Pane(p) => panes.push((*p, r)),
            Node::Split { side, kids, fr } => {
                let n = kids.len();
                let total: f32 = fr.iter().sum();
                let len = (if *side { r.w } else { r.h }) - GAP * (n as f32 - 1.0);
                let mut at = if *side { r.x } else { r.y };
                let mut spans = Vec::with_capacity(n);
                for f in fr.iter() {
                    let l = len * f / total;
                    spans.push((at, at + l));
                    at += l + GAP;
                }
                for (i, k) in kids.iter().enumerate() {
                    let (s, e) = spans[i];
                    let kr = if *side {
                        R {
                            x: s,
                            y: r.y,
                            w: e - s,
                            h: r.h,
                        }
                    } else {
                        R {
                            x: r.x,
                            y: s,
                            w: r.w,
                            h: e - s,
                        }
                    };
                    path.push(i);
                    k.place(kr, path, panes, divs);
                    path.pop();
                    if i + 1 < n {
                        let (lo, hi) = if *side { (r.y, r.y + r.h) } else { (r.x, r.x + r.w) };
                        divs.push(Div {
                            path: path.clone(),
                            idx: i,
                            side: *side,
                            pos: e + GAP / 2.0,
                            lo,
                            hi,
                            a0: s,
                            b1: spans[i + 1].1,
                        });
                    }
                }
            }
        }
    }

    fn at_mut(&mut self, path: &[usize]) -> Option<&mut Node> {
        let mut n = self;
        for &i in path {
            match n {
                Node::Split { kids, .. } => n = kids.get_mut(i)?,
                _ => return None,
            }
        }
        Some(n)
    }

    /// 구분선 d 를 new_pos 로 옮김 (앞뒤 두 창의 비율만 바뀜)
    pub fn move_div(&mut self, d: &Div, new_pos: f32) {
        if let Some(Node::Split { fr, .. }) = self.at_mut(&d.path) {
            let f = fr[d.idx] + fr[d.idx + 1];
            let span = d.b1 - d.a0 - GAP;
            if span <= 1.0 {
                return;
            }
            let a = ((new_pos - GAP / 2.0 - d.a0) / span).clamp(0.02, 0.98);
            fr[d.idx] = f * a;
            fr[d.idx + 1] = f * (1.0 - a);
        }
    }

    /// 창 p 를 떼어냄. 자식이 하나 남은 Split 은 접음. 마지막 창이면 false
    pub fn remove(&mut self, p: PaneId) -> bool {
        fn go(n: &mut Node, p: PaneId) -> bool {
            if let Node::Split { kids, fr, .. } = n {
                if let Some(i) = kids.iter().position(|k| *k == Node::Pane(p)) {
                    kids.remove(i);
                    fr.remove(i);
                } else if !kids.iter_mut().any(|k| go(k, p)) {
                    return false;
                }
                if kids.len() == 1 {
                    *n = kids.remove(0);
                }
                true
            } else {
                false
            }
        }
        go(self, p)
    }

    /// 창 at 옆에 새 창을 붙임 (side: 좌우/상하, before: 앞쪽)
    pub fn split(&mut self, at: PaneId, new: PaneId, side: bool, before: bool) -> bool {
        match self {
            Node::Pane(p) if *p == at => {
                let (a, b) = if before { (new, at) } else { (at, new) };
                *self = Node::Split {
                    side,
                    kids: vec![Node::Pane(a), Node::Pane(b)],
                    fr: vec![1.0, 1.0],
                };
                true
            }
            Node::Pane(_) => false,
            Node::Split { side: s, kids, fr } => {
                if *s == side {
                    if let Some(i) = kids.iter().position(|k| *k == Node::Pane(at)) {
                        let f = fr[i] / 2.0;
                        fr[i] = f;
                        let j = if before { i } else { i + 1 };
                        kids.insert(j, Node::Pane(new));
                        fr.insert(j, f);
                        return true;
                    }
                }
                kids.iter_mut().any(|k| k.split(at, new, side, before))
            }
        }
    }
}

/// 정해진 배치(1·2·3·4창)
pub fn preset(ids: &[PaneId]) -> Node {
    let p = |i: usize| Node::Pane(ids[i]);
    match ids.len() {
        0 => unreachable!(),
        1 => p(0),
        2 => Node::Split {
            side: true,
            kids: vec![p(0), p(1)],
            fr: vec![1.0; 2],
        },
        3 => Node::Split {
            side: true,
            kids: vec![p(0), p(1), p(2)],
            fr: vec![1.0; 3],
        },
        _ => Node::Split {
            side: false,
            fr: vec![1.0; 2],
            kids: vec![
                Node::Split {
                    side: true,
                    kids: vec![p(0), p(1)],
                    fr: vec![1.0; 2],
                },
                Node::Split {
                    side: true,
                    kids: vec![p(2), p(3)],
                    fr: vec![1.0; 2],
                },
            ],
        },
    }
}

/// 그림 단추로 고르는 배치 여섯 가지: 0 한 창, 1 좌우 2, 2 상하 2, 3 왼쪽 1 + 오른쪽 위아래 2, 4 좌우 3, 5 2×2
pub const PRESET_N: [usize; 6] = [1, 2, 2, 3, 3, 4];
pub fn preset_kind(kind: usize, ids: &[PaneId]) -> Node {
    let p = |i: usize| Node::Pane(ids[i]);
    match kind {
        2 => Node::Split {
            side: false,
            kids: vec![p(0), p(1)],
            fr: vec![1.0; 2],
        },
        3 => Node::Split {
            side: true,
            fr: vec![1.0; 2],
            kids: vec![
                p(0),
                Node::Split {
                    side: false,
                    kids: vec![p(1), p(2)],
                    fr: vec![1.0; 2],
                },
            ],
        },
        _ => preset(&ids[..PRESET_N[kind.min(5)]]),
    }
}

/// grabbed 와 함께 움직일 구분선 묶음: 같은 방향, 같은 위치, 서로 맞닿은 것들(이어지는 대로 전부)
pub fn linked(divs: &[Div], grabbed: usize) -> Vec<usize> {
    let mut group = vec![grabbed];
    let mut k = 0;
    while k < group.len() {
        let a = divs[group[k]].clone();
        for (j, b) in divs.iter().enumerate() {
            if group.contains(&j) || b.side != a.side || (b.pos - a.pos).abs() > 1.0 {
                continue;
            }
            let touch = (b.lo - a.hi).abs() <= GAP + 1.0 || (a.lo - b.hi).abs() <= GAP + 1.0;
            if touch {
                group.push(j);
            }
        }
        k += 1;
    }
    group
}

/// 묶음을 want 위치로 옮길 때의 실제 위치: 모든 구분선의 한계 안으로 자르고, 맞닿은 다른 구분선 근처면 달라붙임
pub fn target(divs: &[Div], group: &[usize], want: f32) -> f32 {
    let lo = group.iter().map(|&i| divs[i].min()).fold(f32::MIN, f32::max);
    let hi = group.iter().map(|&i| divs[i].max()).fold(f32::MAX, f32::min);
    if lo > hi {
        return divs[group[0]].pos;
    }
    let mut p = want.clamp(lo, hi);
    let mut best = SNAP;
    for (j, b) in divs.iter().enumerate() {
        if group.contains(&j) || b.side != divs[group[0]].side {
            continue;
        }
        let near = group.iter().any(|&i| {
            let a = &divs[i];
            (b.lo - a.hi).abs() <= GAP + 1.0 || (a.lo - b.hi).abs() <= GAP + 1.0
        });
        let d = (b.pos - want).abs();
        if near && d < best && b.pos >= lo && b.pos <= hi {
            best = d;
            p = b.pos;
        }
    }
    p
}

/// 정해진 배치로 바꿀 때 보일 창 고르기: 줄일 때는 활성 창을 꼭 남기고 나머지는 읽는 순서대로, 늘릴 때는 숨겨 둔 창부터 다시 꺼냄.
/// 돌려주는 값: (보일 창, 숨길 창, 새로 만들어야 할 수)
pub fn choose(visible: &[PaneId], hidden: &[PaneId], active: PaneId, k: usize) -> (Vec<PaneId>, Vec<PaneId>, usize) {
    if k <= visible.len() {
        let mut keep: Vec<PaneId> = vec![];
        if visible.contains(&active) {
            keep.push(active);
        }
        for &p in visible {
            if keep.len() >= k {
                break;
            }
            if !keep.contains(&p) {
                keep.push(p);
            }
        }
        let shown: Vec<PaneId> = visible.iter().copied().filter(|p| keep.contains(p)).collect();
        let mut hid: Vec<PaneId> = visible.iter().copied().filter(|p| !keep.contains(p)).collect();
        hid.extend_from_slice(hidden);
        (shown, hid, 0)
    } else {
        let need = k - visible.len();
        let take = need.min(hidden.len());
        let mut shown = visible.to_vec();
        shown.extend_from_slice(&hidden[..take]);
        (shown, hidden[take..].to_vec(), need - take)
    }
}

/// 탭 폭 나누기: 짧은 탭은 그대로 두고 긴 탭끼리 남은 폭을 나눴을 때의 최대 폭 (다 들어가면 None)
pub fn fill(nat: &[f32], room: f32, floor: f32) -> Option<f32> {
    let mut v = nat.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if v.iter().sum::<f32>() <= room {
        return None;
    }
    let (mut used, n) = (0.0, v.len());
    for (k, w) in v.iter().enumerate() {
        let share = (room - used) / (n - k) as f32;
        if *w > share {
            return Some(share.max(floor));
        }
        used += w;
    }
    None
}

/// 창을 끌어다 놓을 자리
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drop {
    Side { dst: PaneId, side: bool, before: bool },
    Swap(PaneId),
    Edge { side: bool, before: bool },
}
pub const EDGE: f32 = 30.0;

/// (x, y) 에 놓으면 어디에 붙는지. 화면 끝이면 그쪽 전체에 길게, 창의 가장자리면 그 옆, 가운데면 자리 바꾸기
pub fn drop_at(rects: &[(PaneId, R)], area: R, src: PaneId, x: f32, y: f32) -> Option<Drop> {
    if rects.len() < 2 {
        return None;
    }
    if x < area.x + EDGE {
        return Some(Drop::Edge {
            side: true,
            before: true,
        });
    }
    if x > area.x + area.w - EDGE {
        return Some(Drop::Edge {
            side: true,
            before: false,
        });
    }
    if y < area.y + EDGE {
        return Some(Drop::Edge {
            side: false,
            before: true,
        });
    }
    if y > area.y + area.h - EDGE {
        return Some(Drop::Edge {
            side: false,
            before: false,
        });
    }
    let (dst, r) = rects
        .iter()
        .find(|(_, r)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h)?;
    if *dst == src {
        return None;
    }
    let (fx, fy) = ((x - r.x) / r.w, (y - r.y) / r.h);
    Some(if fx < 0.25 {
        Drop::Side {
            dst: *dst,
            side: true,
            before: true,
        }
    } else if fx > 0.75 {
        Drop::Side {
            dst: *dst,
            side: true,
            before: false,
        }
    } else if fy < 0.25 {
        Drop::Side {
            dst: *dst,
            side: false,
            before: true,
        }
    } else if fy > 0.75 {
        Drop::Side {
            dst: *dst,
            side: false,
            before: false,
        }
    } else {
        Drop::Swap(*dst)
    })
}
/// 놓을 자리를 화면에 표시할 영역
pub fn drop_rect(rects: &[(PaneId, R)], area: R, d: Drop) -> R {
    let half = |r: R, side: bool, before: bool, f: f32| {
        if side {
            R {
                x: if before { r.x } else { r.x + r.w * (1.0 - f) },
                y: r.y,
                w: r.w * f,
                h: r.h,
            }
        } else {
            R {
                x: r.x,
                y: if before { r.y } else { r.y + r.h * (1.0 - f) },
                w: r.w,
                h: r.h * f,
            }
        }
    };
    match d {
        Drop::Edge { side, before } => half(area, side, before, 0.25),
        Drop::Swap(p) => rects.iter().find(|(q, _)| *q == p).map(|x| x.1).unwrap_or(area),
        Drop::Side { dst, side, before } => half(
            rects.iter().find(|(q, _)| *q == dst).map(|x| x.1).unwrap_or(area),
            side,
            before,
            0.5,
        ),
    }
}
impl Node {
    /// 화면 한쪽 끝 전체에 창 p 를 붙임
    pub fn add_edge(&mut self, p: PaneId, side: bool, before: bool) {
        if let Node::Split { side: s, kids, fr } = self {
            if *s == side {
                let f = fr.iter().sum::<f32>() / fr.len() as f32;
                if before {
                    kids.insert(0, Node::Pane(p));
                    fr.insert(0, f);
                } else {
                    kids.push(Node::Pane(p));
                    fr.push(f);
                }
                return;
            }
        }
        let old = std::mem::replace(self, Node::Pane(p));
        *self = if before {
            Node::Split {
                side,
                kids: vec![Node::Pane(p), old],
                fr: vec![1.0, 3.0],
            }
        } else {
            Node::Split {
                side,
                kids: vec![old, Node::Pane(p)],
                fr: vec![3.0, 1.0],
            }
        };
    }
    /// 모든 창 크기를 고르게
    pub fn equalize(&mut self) {
        if let Node::Split { kids, fr, .. } = self {
            fr.iter_mut().for_each(|f| *f = 1.0);
            kids.iter_mut().for_each(|k| k.equalize());
        }
    }
    fn swap_ids(&mut self, a: PaneId, b: PaneId) {
        match self {
            Node::Pane(p) => {
                if *p == a {
                    *p = b
                } else if *p == b {
                    *p = a
                }
            }
            Node::Split { kids, .. } => kids.iter_mut().for_each(|k| k.swap_ids(a, b)),
        }
    }
    /// 창 src 를 d 자리로 옮김
    pub fn apply_drop(&mut self, src: PaneId, d: Drop) {
        match d {
            Drop::Swap(dst) => self.swap_ids(src, dst),
            Drop::Side { dst, side, before } => {
                if dst != src && self.remove(src) {
                    self.split(dst, src, side, before);
                }
            }
            Drop::Edge { side, before } => {
                if self.remove(src) {
                    self.add_edge(src, side, before);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn all(n: &Node) -> (Vec<(PaneId, R)>, Vec<Div>) {
        let (mut p, mut d) = (vec![], vec![]);
        n.place(
            R {
                x: 0.0,
                y: 0.0,
                w: 1000.0,
                h: 900.0,
            },
            &mut vec![],
            &mut p,
            &mut d,
        );
        (p, d)
    }
    fn rows3() -> Node {
        // 사진과 같은 모양: 세 줄, 줄마다 좌우 두 창
        let row = |a, b| Node::Split {
            side: true,
            kids: vec![Node::Pane(a), Node::Pane(b)],
            fr: vec![1.0, 1.0],
        };
        Node::Split {
            side: false,
            kids: vec![row(1, 2), row(3, 4), row(5, 6)],
            fr: vec![1.0; 3],
        }
    }
    #[test]
    fn aligned_rows_move_together() {
        let mut n = rows3();
        let (_, d) = all(&n);
        let v: Vec<usize> = (0..d.len()).filter(|&i| d[i].side).collect();
        assert_eq!(v.len(), 3);
        assert_eq!(linked(&d, v[0]).len(), 3, "맞은 세 구분선은 한 묶음");
        let g = linked(&d, v[1]);
        let t = target(&d, &g, 300.0);
        for &i in &g {
            n.move_div(&d[i], t);
        }
        let (_, d2) = all(&n);
        for i in (0..d2.len()).filter(|&i| d2[i].side) {
            assert!((d2[i].pos - 300.0).abs() < 0.6, "{}", d2[i].pos);
        }
    }
    #[test]
    fn misaligned_snaps_then_links() {
        let mut n = rows3();
        let (_, d) = all(&n);
        let v: Vec<usize> = (0..d.len()).filter(|&i| d[i].side).collect();
        n.move_div(&d[v[0]], 700.0); // 맨 윗줄만 어긋나게 (Shift 끌기에 해당)
        let (_, d) = all(&n);
        assert_eq!(linked(&d, v[0]).len(), 1);
        assert_eq!(linked(&d, v[1]).len(), 2);
        let t = target(&d, &[v[0]], 505.0); // 아래 줄 구분선(500 근처) 가까이 끌면
        assert!((t - d[v[1]].pos).abs() < 0.01, "달라붙음 {t}");
        n.move_div(&d[v[0]], t);
        let (_, d) = all(&n);
        assert_eq!(linked(&d, v[0]).len(), 3, "다시 세 줄이 한 묶음");
        assert!((target(&d, &[v[0]], 620.0) - 620.0).abs() < 0.01, "멀면 안 붙음");
    }
    #[test]
    fn columns_too() {
        let col = |a, b| Node::Split {
            side: false,
            kids: vec![Node::Pane(a), Node::Pane(b)],
            fr: vec![1.0, 1.0],
        };
        let n = Node::Split {
            side: true,
            kids: vec![col(1, 2), col(3, 4)],
            fr: vec![1.0; 2],
        };
        let (_, d) = all(&n);
        let h: Vec<usize> = (0..d.len()).filter(|&i| !d[i].side).collect();
        assert_eq!(linked(&d, h[0]).len(), 2);
    }
    #[test]
    fn limits_and_remove_split() {
        let mut n = preset(&[1, 2, 3, 4]);
        let (_, d) = all(&n);
        let v = (0..d.len()).find(|&i| d[i].side).unwrap();
        let g = linked(&d, v);
        assert!((target(&d, &g, -50.0) - MIN).abs() < 0.01);
        assert!(n.split(2, 9, false, false));
        assert_eq!(n.pane_list(), vec![1, 2, 9, 3, 4]);
        assert!(n.remove(9));
        assert_eq!(n, preset(&[1, 2, 3, 4]));
        assert!(n.remove(1));
        assert!(n.remove(2));
        assert!(n.remove(3));
        assert_eq!(n, Node::Pane(4));
        assert!(!n.remove(4));
        let (p, _) = all(&preset(&[1, 2, 3, 4]));
        assert_eq!(p.len(), 4);
        assert!((p[3].1.x - 502.5).abs() < 0.01);
    }
    #[test]
    fn preset_keeps_panes() {
        let (s, h, n) = choose(&[1, 2, 3, 4], &[], 4, 1);
        assert_eq!((s.clone(), h.clone(), n), (vec![4], vec![1, 2, 3], 0));
        let (s2, h2, n2) = choose(&s, &h, 4, 4);
        assert_eq!((s2, h2, n2), (vec![4, 1, 2, 3], vec![], 0));
        let (s, h, _) = choose(&[1, 2, 3, 4], &[], 2, 2);
        assert_eq!((s, h), (vec![1, 2], vec![3, 4]));
        let (s, h, _) = choose(&[1, 2, 3, 4], &[], 3, 2);
        assert_eq!((s, h), (vec![1, 3], vec![2, 4]));
        assert_eq!(choose(&[1], &[], 1, 4).2, 3);
        assert_eq!(fill(&[100.0, 100.0], 300.0, 20.0), None);
        assert_eq!(fill(&[40.0, 200.0, 200.0], 300.0, 20.0), Some(130.0));
        assert_eq!(fill(&[200.0; 20], 300.0, 26.0), Some(26.0));
    }
    #[test]
    fn drag_rearrange() {
        let area = R {
            x: 0.0,
            y: 0.0,
            w: 1000.0,
            h: 900.0,
        };
        let mut n = preset(&[1, 2, 3, 4]);
        let (rc, _) = all(&n);
        assert_eq!(drop_at(&rc, area, 1, 250.0, 200.0), None, "제자리");
        assert_eq!(drop_at(&rc, area, 1, 750.0, 650.0), Some(Drop::Swap(4)));
        assert_eq!(
            drop_at(&rc, area, 1, 520.0, 650.0),
            Some(Drop::Side {
                dst: 4,
                side: true,
                before: true
            })
        );
        assert_eq!(
            drop_at(&rc, area, 1, 750.0, 480.0),
            Some(Drop::Side {
                dst: 4,
                side: false,
                before: true
            })
        );
        assert_eq!(
            drop_at(&rc, area, 1, 995.0, 400.0),
            Some(Drop::Edge {
                side: true,
                before: false
            })
        );
        n.apply_drop(1, Drop::Swap(4));
        assert_eq!(n.pane_list(), vec![4, 2, 3, 1]);
        n.apply_drop(
            4,
            Drop::Side {
                dst: 1,
                side: true,
                before: false,
            },
        );
        assert_eq!(n.pane_list(), vec![2, 3, 1, 4]);
        n.apply_drop(
            2,
            Drop::Edge {
                side: true,
                before: false,
            },
        );
        assert_eq!(n.pane_list(), vec![3, 1, 4, 2]);
        let (rc, _) = all(&n);
        let r2 = rc.iter().find(|x| x.0 == 2).unwrap().1;
        assert!((r2.h - 900.0).abs() < 0.1 && r2.x > 500.0, "화면 끝에 위아래로 긴 창: {r2:?}");
        n.apply_drop(
            2,
            Drop::Edge {
                side: true,
                before: true,
            },
        );
        assert_eq!(n.pane_list(), vec![2, 3, 1, 4]);
        let (rc, _) = all(&n);
        let r2 = rc.iter().find(|x| x.0 == 2).unwrap().1;
        assert!((r2.h - 900.0).abs() < 0.1 && r2.x < 1.0, "길이를 유지한 채 왼쪽으로");
        let mut one = Node::Pane(1);
        one.add_edge(2, false, false);
        assert_eq!(
            one,
            Node::Split {
                side: false,
                kids: vec![Node::Pane(1), Node::Pane(2)],
                fr: vec![3.0, 1.0]
            }
        );
        one.add_edge(3, false, false);
        assert_eq!(one.pane_list(), vec![1, 2, 3]);
    }
}
