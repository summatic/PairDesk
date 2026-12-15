//! 탭 하나의 화면별 창 트리와 칸 좌표 계산 (4판 설계 3.3, 4.2, 4.3, 4.5). 플랫폼 의존 없음.

use super::geom::Rect;
use super::layout::TOLERANCE;

/// 컨테이너 종류: 나란히 나누기(tiles) 또는 한 칸에 쌓기(accordion, 앱 2개).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tiles,
    Accordion,
}

/// 나누는 방향: H는 가로로 나란히(너비를 나눔), V는 세로로(높이를 나눔).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    H,
    V,
}

/// 트리 노드. 앱은 식별자(설정에서는 앱 키, 전환 요청에서는 번들 ID)로 적는다.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    App(String),
    /// 자식과 그 크기(비중). accordion 자식의 크기는 쓰지 않는다(1).
    Container {
        kind: Kind,
        dir: Dir,
        children: Vec<(Node, f64)>,
    },
}

/// 앱 하나의 최소 크기. 0은 모름.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MinSize {
    pub w: f64,
    pub h: f64,
}

/// 앱 하나가 받은 칸. `overflow_*`는 최소 크기 때문에 칸을 넘었거나 칸이 최소 크기로 조정됐다는 뜻(경고).
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub app: String,
    pub rect: Rect,
    pub overflow_w: bool,
    pub overflow_h: bool,
}

/// 루트부터 자식 번호를 따라간 경로.
pub type Path = Vec<usize>;

impl Node {
    /// 앱 식별자를 바꾼 같은 모양의 트리(앱 키 → 번들 ID 등).
    pub fn map_apps(&self, f: &dyn Fn(&str) -> String) -> Node {
        match self {
            Node::App(a) => Node::App(f(a)),
            Node::Container {
                kind,
                dir,
                children,
            } => Node::Container {
                kind: *kind,
                dir: *dir,
                children: children.iter().map(|(c, s)| (c.map_apps(f), *s)).collect(),
            },
        }
    }
}

/// 트리 순서(깊이 우선)의 앱 목록.
pub fn apps(root: &Node) -> Vec<String> {
    let mut out = Vec::new();
    collect_apps(root, &mut out);
    out
}

fn collect_apps(n: &Node, out: &mut Vec<String>) {
    match n {
        Node::App(a) => out.push(a.clone()),
        Node::Container { children, .. } => children.iter().for_each(|(c, _)| collect_apps(c, out)),
    }
}

/// 트리 안의 accordion 칸들(경로, [첫 앱, 둘째 앱]). 트리 순서.
pub fn accordions(root: &Node) -> Vec<(Path, [String; 2])> {
    let mut out = Vec::new();
    collect_accordions(root, &mut vec![], &mut out);
    out
}

fn collect_accordions(n: &Node, path: &mut Path, out: &mut Vec<(Path, [String; 2])>) {
    let Node::Container { kind, children, .. } = n else {
        return;
    };
    if *kind == Kind::Accordion {
        if let [(Node::App(a), _), (Node::App(b), _)] = children.as_slice() {
            out.push((path.clone(), [a.clone(), b.clone()]));
        }
        return;
    }
    for (i, (c, _)) in children.iter().enumerate() {
        path.push(i);
        collect_accordions(c, path, out);
        path.pop();
    }
}

/// 이번 전환의 포커스 앱. 탭의 포커스 앱이 놓이는 트리에 있으면 그 앱, 그 트리를 건너뛰었으면
/// 놓이는 첫 앱(트리 순서), 놓이는 앱이 없으면 없음.
pub fn focus_or_first(roots: &[&Node], focus: &str) -> Option<String> {
    let mut placed = roots.iter().flat_map(|r| apps(r));
    let first = placed.next()?;
    if first == focus || placed.any(|a| a == focus) {
        Some(focus.to_string())
    } else {
        Some(first)
    }
}

/// 앞으로 가져오기 순서(4.5): ① accordion의 뒤 앱 ② 포커스가 아닌 나머지(트리 순서) ③ 포커스.
/// `roots`는 화면별 트리(내장 → 외장), `fronts(화면 번호, 경로)`는 그 accordion의 앞 앱 번호(0|1).
pub fn raise_order(
    roots: &[&Node],
    fronts: &dyn Fn(usize, &Path) -> usize,
    focus: &str,
) -> Vec<String> {
    let mut backs = Vec::new();
    for (si, root) in roots.iter().enumerate() {
        for (path, pair) in accordions(root) {
            let back = &pair[1 - fronts(si, &path).min(1)];
            if back != focus {
                backs.push(back.clone());
            }
        }
    }
    let mut out = backs.clone();
    for root in roots {
        for a in apps(root) {
            if a != focus && !backs.contains(&a) {
                out.push(a);
            }
        }
    }
    if roots.iter().any(|r| apps(r).iter().any(|a| a == focus)) {
        out.push(focus.to_string());
    }
    out
}

/// 노드의 최소 크기(4.3): 나란한 축은 합, 다른 축은 최댓값. accordion은 최댓값 + p(나란한 축).
pub fn min_size(node: &Node, padding: f64, mins: &dyn Fn(&str) -> MinSize) -> MinSize {
    match node {
        Node::App(a) => mins(a),
        Node::Container {
            kind,
            dir,
            children,
        } => {
            let ms: Vec<MinSize> = children
                .iter()
                .map(|(c, _)| min_size(c, padding, mins))
                .collect();
            let max_w = ms.iter().map(|m| m.w).fold(0.0, f64::max);
            let max_h = ms.iter().map(|m| m.h).fold(0.0, f64::max);
            match (kind, dir) {
                (Kind::Tiles, Dir::H) => MinSize {
                    w: ms.iter().map(|m| m.w).sum(),
                    h: max_h,
                },
                (Kind::Tiles, Dir::V) => MinSize {
                    w: max_w,
                    h: ms.iter().map(|m| m.h).sum(),
                },
                (Kind::Accordion, Dir::H) => MinSize {
                    w: max_w + padding,
                    h: max_h,
                },
                (Kind::Accordion, Dir::V) => MinSize {
                    w: max_w,
                    h: max_h + padding,
                },
            }
        }
    }
}

/// 트리를 칸 좌표로 바꾼다(4.2 경계식, 3.3 accordion, 4.3 넘침). 결과는 트리 순서.
pub fn layout(root: &Node, area: Rect, padding: f64, mins: &dyn Fn(&str) -> MinSize) -> Vec<Slot> {
    let mut out = Vec::new();
    place(root, area, padding, mins, (false, false), &mut out);
    out
}

/// 길이 `len`을 비중 `weights`대로 누적 반올림해 나눈 길이들(4.2: bₖ = floor(L·Σs/Σs + 0.5), 마지막 = L).
fn split_lengths(len: f64, weights: &[f64]) -> Vec<f64> {
    let mut total: f64 = weights.iter().sum();
    // 아주 큰 size는 곱이 넘치므로 가장 큰 값으로 나눠 쓴다(보통 값은 그대로 계산해 3판과 같은 결과).
    let scaled: Vec<f64>;
    let weights = if (len * total).is_finite() {
        weights
    } else {
        let max = weights.iter().copied().fold(0.0, f64::max);
        scaled = weights.iter().map(|w| w / max).collect();
        total = scaled.iter().sum();
        &scaled
    };
    let mut out = Vec::with_capacity(weights.len());
    let mut acc = 0.0;
    let mut prev = 0.0;
    for (k, w) in weights.iter().enumerate() {
        acc += w;
        let b = if k + 1 == weights.len() {
            len
        } else {
            (len * acc / total + 0.5).floor()
        };
        out.push(b - prev);
        prev = b;
    }
    out
}

/// tiles 한 줄 조정(4.3). (시작 오프셋, 길이, 경고할 만큼 최소 때문에 조정됐는지)를 돌려준다.
/// 칸은 최소에 정확히 맞추되, 허용 오차(2 pt) 안의 차이는 경고하지 않는다.
fn line(len: f64, weights: &[f64], mins: &[f64]) -> Vec<(f64, f64, bool)> {
    let n = weights.len();
    let sum_m: f64 = mins.iter().sum();
    if sum_m > len && n > 1 {
        let warn = sum_m - len > TOLERANCE;
        // 다 안 들어감: 모두 최소 크기. 시작은 앞 자식 최소 합을 비례로 줄여(마지막 자식이 끝에 닿게)
        // 영역 안으로 자른다(최종 리뷰 1, 사용자 결정 2026-12-15). 자식 둘이면 3판 6.3과 같다.
        let last = mins[n - 1];
        let before = sum_m - last;
        let c = if before > 0.0 { (len - last) / before } else { 0.0 };
        let mut prefix = 0.0;
        return mins
            .iter()
            .map(|&m| {
                let s = (c * prefix).min(len - m).max(0.0);
                prefix += m;
                (s, m, warn)
            })
            .collect();
    }
    let mut fixed: Vec<Option<f64>> = vec![None; n];
    let mut warn = vec![false; n];
    let mut lens = vec![0.0; n];
    for _ in 0..=n {
        let free: Vec<usize> = (0..n).filter(|&k| fixed[k].is_none()).collect();
        let rest = len - fixed.iter().flatten().sum::<f64>();
        let ws: Vec<f64> = free.iter().map(|&k| weights[k]).collect();
        for (&k, l) in free.iter().zip(split_lengths(rest, &ws)) {
            lens[k] = l;
        }
        let newly: Vec<usize> = free
            .iter()
            .copied()
            .filter(|&k| mins[k] > lens[k])
            .collect();
        if newly.is_empty() {
            break;
        }
        for k in newly {
            warn[k] = mins[k] > lens[k] + TOLERANCE;
            fixed[k] = Some(mins[k]);
            lens[k] = mins[k];
        }
    }
    let mut start = 0.0;
    (0..n)
        .map(|k| {
            let s = start;
            start += lens[k];
            (s, lens[k], warn[k])
        })
        .collect()
}

fn place(
    node: &Node,
    cell: Rect,
    p: f64,
    mins: &dyn Fn(&str) -> MinSize,
    pinned: (bool, bool),
    out: &mut Vec<Slot>,
) {
    match node {
        Node::App(a) => {
            let m = mins(a);
            let rect = Rect {
                w: cell.w.max(m.w),
                h: cell.h.max(m.h),
                ..cell
            };
            let over = |min: f64, cell_len: f64, len: f64, pin: bool| {
                min > cell_len + TOLERANCE || (pin && min > 0.0 && len <= min + TOLERANCE)
            };
            out.push(Slot {
                app: a.clone(),
                rect,
                overflow_w: over(m.w, cell.w, rect.w, pinned.0),
                overflow_h: over(m.h, cell.h, rect.h, pinned.1),
            });
        }
        Node::Container {
            kind: Kind::Accordion,
            dir,
            children,
        } => {
            let (first, second) = match dir {
                Dir::H => {
                    let w = (cell.w - p).max(0.0);
                    (
                        Rect { w, ..cell },
                        Rect {
                            x: cell.x + p,
                            w,
                            ..cell
                        },
                    )
                }
                Dir::V => {
                    let h = (cell.h - p).max(0.0);
                    (
                        Rect { h, ..cell },
                        Rect {
                            y: cell.y + p,
                            h,
                            ..cell
                        },
                    )
                }
            };
            for ((c, _), r) in children.iter().zip([first, second]) {
                place(c, r, p, mins, pinned, out);
            }
        }
        Node::Container {
            kind: Kind::Tiles,
            dir,
            children,
        } => {
            let weights: Vec<f64> = children.iter().map(|(_, s)| *s).collect();
            let ms: Vec<MinSize> = children.iter().map(|(c, _)| min_size(c, p, mins)).collect();
            let (a, len) = match dir {
                Dir::H => (cell.x, cell.w),
                Dir::V => (cell.y, cell.h),
            };
            let along: Vec<f64> = ms
                .iter()
                .map(|m| if *dir == Dir::H { m.w } else { m.h })
                .collect();
            for ((c, _), (off, l, pin)) in children.iter().zip(line(len, &weights, &along)) {
                let (r, pinned) = match dir {
                    Dir::H => (
                        Rect {
                            x: a + off,
                            w: l,
                            ..cell
                        },
                        (pinned.0 || pin, pinned.1),
                    ),
                    Dir::V => (
                        Rect {
                            y: a + off,
                            h: l,
                            ..cell
                        },
                        (pinned.0, pinned.1 || pin),
                    ),
                };
                place(c, r, p, mins, pinned, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const A: Rect = Rect {
        x: 3440.,
        y: 530.,
        w: 1352.,
        h: 849.,
    };
    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }
    fn app(a: &str) -> Node {
        Node::App(a.into())
    }
    fn c(kind: Kind, dir: Dir, children: Vec<(Node, f64)>) -> Node {
        Node::Container {
            kind,
            dir,
            children,
        }
    }
    fn h(children: Vec<(Node, f64)>) -> Node {
        c(Kind::Tiles, Dir::H, children)
    }
    fn v(children: Vec<(Node, f64)>) -> Node {
        c(Kind::Tiles, Dir::V, children)
    }
    fn hacc(a: &str, b: &str) -> Node {
        c(Kind::Accordion, Dir::H, vec![(app(a), 1.), (app(b), 1.)])
    }
    fn none(_: &str) -> MinSize {
        MinSize::default()
    }
    fn mins(pairs: &[(&str, f64, f64)]) -> impl Fn(&str) -> MinSize {
        let m: HashMap<String, MinSize> = pairs
            .iter()
            .map(|(a, w, h)| (a.to_string(), MinSize { w: *w, h: *h }))
            .collect();
        move |a: &str| m.get(a).copied().unwrap_or_default()
    }
    fn rects(s: &[Slot]) -> Vec<Rect> {
        s.iter().map(|s| s.rect).collect()
    }
    fn pair(a: &str, b: &str, sa: f64, sb: f64) -> Node {
        h(vec![(app(a), sa), (app(b), sb)])
    }

    #[test] // 01 L2-L1, L2-L2, L2-L3, L2-L10, 05 S1-L2-R1·R4
    fn two_children_match_v3() {
        assert_eq!(
            rects(&layout(&pair("slack", "pickle", 0.52, 0.48), A, 30., &none)),
            vec![r(3440., 530., 703., 849.), r(4143., 530., 649., 849.)]
        );
        assert_eq!(
            rects(&layout(&pair("muse", "pickle", 0.5, 0.5), A, 30., &none)),
            vec![r(3440., 530., 676., 849.), r(4116., 530., 676., 849.)]
        );
        assert_eq!(
            rects(&layout(&pair("muse", "chrome", 0.4, 0.6), A, 30., &none)),
            vec![r(3440., 530., 541., 849.), r(3981., 530., 811., 849.)]
        );
        let odd = layout(
            &pair("a", "b", 0.5, 0.5),
            Rect { w: 1351., ..A },
            30.,
            &none,
        );
        assert_eq!((odd[0].rect.w, odd[1].rect.w), (676., 675.));
        // 3판 공식 floor(W×split+0.5)와 모든 너비·비율에서 같다.
        for w in 1000..=2000 {
            for s in 20..=80 {
                let split = s as f64 / 100.0;
                let out = layout(
                    &pair("a", "b", split, 1.0 - split),
                    Rect { w: w as f64, ..A },
                    30.,
                    &none,
                );
                assert_eq!(
                    out[0].rect.w,
                    (w as f64 * split + 0.5).floor(),
                    "w={w} split={split}"
                );
            }
        }
    }

    #[test]
    fn boundaries_have_no_gaps() {
        for sizes in [vec![1., 1., 1.], vec![0.2, 0.3, 0.5], vec![3., 1.]] {
            let node = h(sizes
                .iter()
                .enumerate()
                .map(|(i, s)| (app(&format!("a{i}")), *s))
                .collect());
            for l in 1000..=2000 {
                let area = Rect { w: l as f64, ..A };
                let out = layout(&node, area, 30., &none);
                assert_eq!(out[0].rect.x, area.x);
                for k in 1..out.len() {
                    assert_eq!(
                        out[k].rect.x,
                        out[k - 1].rect.x + out[k - 1].rect.w,
                        "sizes={sizes:?} L={l}"
                    );
                }
                let last = out.last().unwrap().rect;
                assert_eq!(last.x + last.w, area.x + area.w);
            }
        }
        // 화면 길이가 정수가 아니어도 마지막 끝은 a+L(계산하지 않고 정의).
        let area = Rect {
            x: 0.25,
            w: 1352.4,
            ..A
        };
        let out = layout(
            &h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 1.)]),
            area,
            30.,
            &none,
        );
        let last = out.last().unwrap().rect;
        assert_eq!(last.x + last.w, area.x + area.w);
    }

    #[test]
    fn nested_vertical_inside_horizontal() {
        let node = h(vec![
            (app("muse"), 0.4),
            (v(vec![(app("pickle"), 1.), (app("chrome"), 1.)]), 0.6),
        ]);
        assert_eq!(
            rects(&layout(&node, A, 30., &none)),
            vec![
                r(3440., 530., 541., 849.),
                r(3981., 530., 811., 425.),
                r(3981., 955., 811., 424.)
            ]
        );
    }

    #[test]
    fn accordion_rects() {
        assert_eq!(
            rects(&layout(&hacc("muse", "slack"), A, 30., &none)),
            vec![r(3440., 530., 1322., 849.), r(3470., 530., 1322., 849.)]
        );
        let vacc = c(
            Kind::Accordion,
            Dir::V,
            vec![(app("muse"), 1.), (app("slack"), 1.)],
        );
        assert_eq!(
            rects(&layout(&vacc, A, 30., &none)),
            vec![r(3440., 530., 1352., 819.), r(3440., 560., 1352., 819.)]
        );
        assert_eq!(
            rects(&layout(&hacc("muse", "slack"), A, 0., &none)),
            vec![A, A]
        );
    }

    #[test]
    fn overflow_redistributes_by_weight() {
        let node = h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 2.)]);
        let out = layout(&node, A, 30., &mins(&[("a", 500., 0.)]));
        assert_eq!(
            rects(&out),
            vec![
                r(3440., 530., 500., 849.),
                r(3940., 530., 284., 849.),
                r(4224., 530., 568., 849.)
            ]
        );
        assert_eq!(
            out.iter().map(|s| s.overflow_w).collect::<Vec<_>>(),
            vec![true, false, false]
        );
    }

    #[test]
    fn overflow_repeats_until_stable() {
        let node = h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 2.)]);
        let out = layout(&node, A, 30., &mins(&[("a", 500., 0.), ("b", 300., 0.)]));
        assert_eq!(
            out.iter().map(|s| s.rect.w).collect::<Vec<_>>(),
            vec![500., 300., 552.]
        );
        assert_eq!(
            out.iter().map(|s| s.rect.x).collect::<Vec<_>>(),
            vec![3440., 3940., 4240.]
        );
    }

    #[test]
    fn overflow_all_too_big_spreads_overlap() {
        let node = h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 1.)]);
        let out = layout(
            &node,
            A,
            30.,
            &mins(&[("a", 600., 0.), ("b", 600., 0.), ("c", 600., 0.)]),
        );
        assert_eq!(
            out.iter().map(|s| s.rect.x).collect::<Vec<_>>(),
            vec![3440., 3816., 4192.]
        );
        assert!(out.iter().all(|s| s.rect.w == 600. && s.overflow_w));
        assert_eq!(out[2].rect.x + out[2].rect.w, A.x + A.w);
    }

    #[test] // 01 L2-M1~M3, 05 S1-L2-R2
    fn two_children_overflow_matches_v3() {
        // 3판 L2-M1, M2, M3와 같은 값.
        let m1 = layout(&pair("l", "r", 0.4, 0.6), A, 30., &mins(&[("l", 700., 0.)]));
        assert_eq!(
            rects(&m1),
            vec![r(3440., 530., 700., 849.), r(4140., 530., 652., 849.)]
        );
        assert_eq!((m1[0].overflow_w, m1[1].overflow_w), (true, false));
        let m2 = layout(&pair("l", "r", 0.5, 0.5), A, 30., &mins(&[("r", 900., 0.)]));
        assert_eq!(
            rects(&m2),
            vec![r(3440., 530., 452., 849.), r(3892., 530., 900., 849.)]
        );
        assert_eq!((m2[0].overflow_w, m2[1].overflow_w), (false, true));
        let m3 = layout(
            &pair("l", "r", 0.4, 0.6),
            A,
            30.,
            &mins(&[("l", 700., 0.), ("r", 800., 0.)]),
        );
        assert_eq!(
            rects(&m3),
            vec![r(3440., 530., 700., 849.), r(3992., 530., 800., 849.)]
        );
        assert_eq!((m3[0].overflow_w, m3[1].overflow_w), (true, true));
    }

    #[test] // 01 L2-M5
    fn small_min_width_changes_nothing() {
        let out = layout(&pair("l", "r", 0.5, 0.5), A, 30., &mins(&[("l", 600., 0.)]));
        assert_eq!(
            rects(&out),
            vec![r(3440., 530., 676., 849.), r(4116., 530., 676., 849.)]
        );
        assert!(out.iter().all(|s| !s.overflow_w && !s.overflow_h));
    }

    #[test] // 코드 리뷰: 1pt 차이는 경고하지 않는다(칸은 최소에 맞춤)
    fn within_tolerance_min_is_not_warned() {
        let area = Rect { w: 1439., ..A };
        let out = layout(
            &pair("l", "r", 0.5, 0.5),
            area,
            30.,
            &mins(&[("r", 720., 0.)]),
        );
        assert_eq!(
            out.iter().map(|s| s.rect.w).collect::<Vec<_>>(),
            vec![719., 720.]
        );
        assert!(out.iter().all(|s| !s.overflow_w), "{out:?}");
        let out = layout(
            &pair("l", "r", 0.5, 0.5),
            A,
            30.,
            &mins(&[("l", 700., 0.), ("r", 653., 0.)]),
        );
        assert!(out.iter().all(|s| !s.overflow_w), "합이 1pt 넘침: {out:?}");
    }

    #[test] // 코드 리뷰: 아주 큰 size도 좌표가 유한하다
    fn huge_sizes_stay_finite() {
        let out = layout(&pair("l", "r", 1e306, 1e306), A, 30., &none);
        assert_eq!(
            rects(&out),
            vec![r(3440., 530., 676., 849.), r(4116., 530., 676., 849.)]
        );
        let out = layout(&pair("l", "r", 1e308, 1e308), A, 30., &none);
        assert!(
            out.iter()
                .all(|s| s.rect.w.is_finite() && s.rect.x.is_finite()),
            "{out:?}"
        );
    }

    #[test]
    fn vertical_overflow_on_builtin() {
        let node = v(vec![(app("pickle"), 1.), (app("chrome"), 1.)]);
        let out = layout(
            &node,
            A,
            30.,
            &mins(&[("pickle", 0., 600.), ("chrome", 0., 652.)]),
        );
        assert_eq!(
            rects(&out),
            vec![r(3440., 530., 1352., 600.), r(3440., 727., 1352., 652.)]
        );
        assert!(out.iter().all(|s| s.overflow_h && !s.overflow_w));
    }

    #[test] // 01 L2-M4
    fn taller_than_cell_is_top_aligned() {
        let out = layout(&pair("l", "r", 0.5, 0.5), A, 30., &mins(&[("l", 0., 900.)]));
        assert_eq!(out[0].rect, r(3440., 530., 676., 900.));
        assert!(out[0].overflow_h && !out[1].overflow_h);
    }

    #[test]
    fn accordion_min_and_small_cell() {
        let m = mins(&[("muse", 480., 0.), ("slack", 694., 0.)]);
        assert_eq!(
            min_size(&hacc("muse", "slack"), 30., &m),
            MinSize { w: 724., h: 0. }
        );
        let node = h(vec![(hacc("muse", "slack"), 0.4), (app("chrome"), 0.6)]);
        let out = layout(&node, A, 30., &m);
        assert_eq!(
            rects(&out),
            vec![
                r(3440., 530., 694., 849.),
                r(3470., 530., 694., 849.),
                r(4164., 530., 628., 849.)
            ]
        );
        // 루트 accordion이 화면보다 작으면 각자 최소 크기로 계단 좌표, 왼쪽·위에 맞춘다.
        let small = Rect { w: 600., ..A };
        let out = layout(&hacc("muse", "slack"), small, 30., &m);
        assert_eq!(
            rects(&out),
            vec![r(3440., 530., 570., 849.), r(3470., 530., 694., 849.)]
        );
        assert_eq!((out[0].overflow_w, out[1].overflow_w), (false, true));
    }

    #[test]
    fn raise_order_back_then_others_then_focus() {
        let node = h(vec![(hacc("muse", "slack"), 1.), (app("chrome"), 1.)]);
        assert_eq!(
            raise_order(&[&node], &|_, _| 0, "muse"),
            vec!["slack", "chrome", "muse"]
        );
        assert_eq!(
            raise_order(&[&node], &|_, _| 1, "chrome"),
            vec!["muse", "slack", "chrome"]
        );
        // 두 화면: 내장 → 외장 순서, 포커스는 마지막.
        assert_eq!(
            raise_order(&[&pair("a", "b", 1., 1.), &app("c")], &|_, _| 0, "a"),
            vec!["b", "c", "a"]
        );
        // 포커스가 트리에 없으면 포커스를 넣지 않는다.
        assert_eq!(raise_order(&[&app("c")], &|_, _| 0, "a"), vec!["c"]);
    }

    #[test]
    fn accordions_and_apps_in_tree_order() {
        let node = h(vec![
            (app("chrome"), 1.),
            (
                v(vec![(app("pickle"), 1.), (hacc("muse", "slack"), 1.)]),
                1.,
            ),
        ]);
        assert_eq!(apps(&node), vec!["chrome", "pickle", "muse", "slack"]);
        assert_eq!(
            accordions(&node),
            vec![(vec![1, 1], ["muse".to_string(), "slack".to_string()])]
        );
        assert_eq!(
            apps(&node.map_apps(&|a| format!("id.{a}"))),
            vec!["id.chrome", "id.pickle", "id.muse", "id.slack"]
        );
    }
    #[test] // Task 2 리뷰: 포커스 앱의 트리를 건너뛰면 놓인 첫 앱이 포커스
    fn focus_falls_back_to_first_placed_app() {
        let b = h(vec![(app("muse"), 1.), (app("chrome"), 1.)]);
        assert_eq!(focus_or_first(&[&b], "chrome").as_deref(), Some("chrome"));
        assert_eq!(focus_or_first(&[&b], "pickle").as_deref(), Some("muse"));
        assert_eq!(focus_or_first(&[], "pickle"), None);
    }
}

#[cfg(test)]
mod eval_stage1 {
    use super::*;
    use std::collections::HashMap;
    const A: Rect = Rect {
        x: 3440.,
        y: 530.,
        w: 1352.,
        h: 849.,
    };
    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }
    fn app(a: &str) -> Node {
        Node::App(a.into())
    }
    fn h(c: Vec<(Node, f64)>) -> Node {
        Node::Container {
            kind: Kind::Tiles,
            dir: Dir::H,
            children: c,
        }
    }
    fn v(c: Vec<(Node, f64)>) -> Node {
        Node::Container {
            kind: Kind::Tiles,
            dir: Dir::V,
            children: c,
        }
    }
    fn none(_: &str) -> MinSize {
        MinSize::default()
    }
    fn q1() -> impl Fn(&str) -> MinSize {
        let m: HashMap<&str, MinSize> = [
            ("slack", (694., 400.)),
            ("chrome", (620., 652.)),
            ("muse", (480., 512.)),
            ("pickle", (375., 600.)),
        ]
        .into_iter()
        .map(|(k, (w, h))| (k, MinSize { w, h }))
        .collect();
        move |a: &str| m.get(a).copied().unwrap_or_default()
    }
    fn mm(p: &[(&'static str, f64, f64)]) -> impl Fn(&str) -> MinSize {
        let m: HashMap<String, MinSize> = p
            .iter()
            .map(|(a, w, h)| (a.to_string(), MinSize { w: *w, h: *h }))
            .collect();
        move |a: &str| m.get(a).copied().unwrap_or_default()
    }
    fn rects(s: &[Slot]) -> Vec<Rect> {
        s.iter().map(|s| s.rect).collect()
    }

    #[test]
    fn t1() {
        assert_eq!(
            rects(&layout(
                &h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 1.)]),
                A,
                30.,
                &none
            )),
            vec![
                r(3440., 530., 451., 849.),
                r(3891., 530., 450., 849.),
                r(4341., 530., 451., 849.)
            ]
        );
    }
    #[test]
    fn t2() {
        assert_eq!(
            rects(&layout(
                &h(vec![(app("muse"), 2.), (app("chrome"), 3.)]),
                A,
                30.,
                &none
            )),
            vec![r(3440., 530., 541., 849.), r(3981., 530., 811., 849.)]
        );
    }
    #[test]
    fn t3() {
        assert_eq!(
            rects(&layout(
                &h(vec![(app("slack"), 1.), (app("pickle"), 3.)]),
                A,
                30.,
                &none
            )),
            vec![r(3440., 530., 338., 849.), r(3778., 530., 1014., 849.)]
        );
    }
    #[test]
    fn t4() {
        assert_eq!(
            rects(&layout(
                &v(vec![(app("a"), 1.), (app("b"), 1.)]),
                A,
                30.,
                &none
            )),
            vec![r(3440., 530., 1352., 425.), r(3440., 955., 1352., 424.)]
        );
    }
    #[test]
    fn t5() {
        assert_eq!(
            rects(&layout(
                &h(vec![
                    (app("muse"), 0.4),
                    (v(vec![(app("pickle"), 1.), (app("chrome"), 1.)]), 0.6)
                ]),
                A,
                30.,
                &none
            )),
            vec![
                r(3440., 530., 541., 849.),
                r(3981., 530., 811., 425.),
                r(3981., 955., 811., 424.)
            ]
        );
    }
    #[test]
    fn t6() {
        assert_eq!(
            rects(&layout(
                &h(vec![(app("a"), 0.5), (app("b"), 0.5)]),
                r(100.5, 30.25, 1001.5, 800.),
                30.,
                &none
            )),
            vec![r(100.5, 30.25, 501., 800.), r(601.5, 30.25, 500.5, 800.)]
        );
    }

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0 >> 33
        }
        fn range(&mut self, lo: i64, hi: i64) -> i64 {
            lo + (self.next() % ((hi - lo + 1) as u64)) as i64
        }
        fn unit(&mut self) -> f64 {
            (self.next() % 1_000_000 + 1) as f64 / 1_000_000.
        }
    }
    fn gen_tree(rng: &mut Lcg, depth: usize, id: &mut usize) -> Node {
        let n = rng.range(2, 5) as usize;
        let dir = if rng.next().is_multiple_of(2) {
            Dir::H
        } else {
            Dir::V
        };
        let mut c = vec![];
        for _ in 0..n {
            let s = rng.unit() * 10.;
            if depth > 1 && rng.next().is_multiple_of(3) {
                c.push((gen_tree(rng, depth - 1, id), s));
            } else {
                *id += 1;
                c.push((app(&format!("x{id}")), s));
            }
        }
        Node::Container {
            kind: Kind::Tiles,
            dir,
            children: c,
        }
    }
    fn reference(n: &Node, cell: Rect, out: &mut Vec<Rect>) {
        match n {
            Node::App(_) => out.push(cell),
            Node::Container { dir, children, .. } => {
                let total: f64 = children.iter().map(|c| c.1).sum();
                let (a, l) = if *dir == Dir::H {
                    (cell.x, cell.w)
                } else {
                    (cell.y, cell.h)
                };
                let mut acc = 0.;
                let mut prev = a;
                for (k, (c, s)) in children.iter().enumerate() {
                    acc += s;
                    let b = if k + 1 == children.len() {
                        a + l
                    } else {
                        a + (l * acc / total + 0.5).floor()
                    };
                    let sub = if *dir == Dir::H {
                        Rect {
                            x: prev,
                            w: b - prev,
                            ..cell
                        }
                    } else {
                        Rect {
                            y: prev,
                            h: b - prev,
                            ..cell
                        }
                    };
                    reference(c, sub, out);
                    prev = b;
                }
            }
        }
    }
    #[test]
    fn t7_random() {
        let mut rng = Lcg(0x5eed);
        for i in 0..1500 {
            let depth = rng.range(1, 4) as usize;
            let mut id = 0;
            let tree = gen_tree(&mut rng, depth, &mut id);
            let area = r(
                rng.range(-4000, 4000) as f64,
                rng.range(-4000, 4000) as f64,
                rng.range(400, 4000) as f64,
                rng.range(400, 4000) as f64,
            );
            let got = rects(&layout(&tree, area, 30., &none));
            let mut want = vec![];
            reference(&tree, area, &mut want);
            assert_eq!(got, want, "case {i}");
            let sum: f64 = got.iter().map(|q| q.w * q.h).sum();
            assert_eq!(sum, area.w * area.h, "area case {i}");
            for (p, q) in got.iter().enumerate() {
                assert!(
                    q.x >= area.x
                        && q.y >= area.y
                        && q.x + q.w <= area.x + area.w
                        && q.y + q.h <= area.y + area.h,
                    "inside {i}"
                );
                for s in &got[p + 1..] {
                    let ox = (q.x + q.w).min(s.x + s.w) - q.x.max(s.x);
                    let oy = (q.y + q.h).min(s.y + s.h) - q.y.max(s.y);
                    assert!(ox <= 0. || oy <= 0., "overlap {i}");
                }
            }
        }
    }
    #[test]
    fn t8_full_range() {
        let mut bad = vec![];
        for w in 1000..=2000 {
            for k in 1..=99 {
                let s = k as f64 / 100.;
                let t = (100 - k) as f64 / 100.;
                let out = layout(
                    &h(vec![(app("a"), s), (app("b"), t)]),
                    Rect { w: w as f64, ..A },
                    30.,
                    &none,
                );
                let want = (w as f64 * s + 0.5).floor();
                if out[0].rect.w != want {
                    bad.push((w, k, out[0].rect.w, want));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} mismatches, first {:?}",
            bad.len(),
            &bad[..bad.len().min(10)]
        );
    }
    #[test]
    fn l3_two_leaf_props() {
        for w in 1000..=2000 {
            for k in 20..=80 {
                let s = k as f64 / 100.;
                let o = layout(
                    &h(vec![(app("a"), s), (app("b"), 1. - s)]),
                    Rect { w: w as f64, ..A },
                    30.,
                    &none,
                );
                assert_eq!(o[0].rect.w + o[1].rect.w, w as f64);
                assert_eq!(o[1].rect.x, o[0].rect.x + o[0].rect.w);
                assert!(o[0].rect.h == 849. && o[1].rect.h == 849.);
            }
        }
    }
    #[test]
    fn m1() {
        let m = q1();
        assert_eq!(
            min_size(&v(vec![(app("pickle"), 1.), (app("chrome"), 1.)]), 30., &m),
            MinSize { w: 620., h: 1252. }
        );
        assert_eq!(
            min_size(
                &h(vec![
                    (app("muse"), 1.),
                    (v(vec![(app("pickle"), 1.), (app("chrome"), 1.)]), 1.)
                ]),
                30.,
                &m
            ),
            MinSize { w: 1100., h: 1252. }
        );
        let m2 = |a: &str| {
            if a == "slack" {
                MinSize::default()
            } else {
                m(a)
            }
        };
        assert_eq!(
            min_size(&h(vec![(app("muse"), 1.), (app("slack"), 1.)]), 30., &m2),
            MinSize { w: 480., h: 512. }
        );
    }
    #[test]
    fn m2() {
        let o = layout(
            &h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 1.)]),
            A,
            30.,
            &mm(&[("a", 600., 0.), ("b", 380., 0.)]),
        );
        assert_eq!(
            rects(&o),
            vec![
                r(3440., 530., 600., 849.),
                r(4040., 530., 380., 849.),
                r(4420., 530., 372., 849.)
            ]
        );
        assert!(o.iter().any(|s| s.overflow_w));
        assert!(o.iter().all(|s| !s.overflow_h));
    }
    #[test]
    fn m3() {
        let o = layout(
            &h(vec![(app("a"), 0.2), (app("b"), 0.3), (app("c"), 0.5)]),
            A,
            30.,
            &mm(&[("a", 600., 0.)]),
        );
        assert_eq!(
            rects(&o),
            vec![
                r(3440., 530., 600., 849.),
                r(4040., 530., 282., 849.),
                r(4322., 530., 470., 849.)
            ]
        );
    }
    #[test]
    fn m4() {
        let o = layout(
            &h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 1.)]),
            A,
            30.,
            &mm(&[("a", 500., 0.), ("b", 500., 0.), ("c", 500., 0.)]),
        );
        assert_eq!(
            o.iter().map(|s| (s.rect.x, s.rect.w)).collect::<Vec<_>>(),
            vec![(3440., 500.), (3866., 500.), (4292., 500.)]
        );
        assert!(
            o.iter()
                .all(|s| s.rect.x >= 3440. && s.rect.x + s.rect.w <= 4792.)
        );
    }
    #[test]
    fn m5_random() {
        let mut rng = Lcg(42);
        let mut cases = 0;
        while cases < 1000 {
            let n = rng.range(2, 5) as usize;
            let ms: Vec<f64> = (0..n)
                .map(|_| rng.range(100, 1352) as f64 + rng.unit())
                .collect();
            if ms.iter().sum::<f64>() <= 1352. {
                continue;
            }
            cases += 1;
            let names: Vec<String> = (0..n).map(|i| format!("a{i}")).collect();
            let tree = h(names.iter().map(|a| (app(a), rng.unit() * 10.)).collect());
            let mp: HashMap<String, MinSize> = names
                .iter()
                .cloned()
                .zip(ms.iter().map(|w| MinSize { w: *w, h: 0. }))
                .collect();
            let o = layout(&tree, A, 30., &|a: &str| mp[a]);
            let ov = (ms.iter().sum::<f64>() - 1352.) / (n - 1) as f64;
            for k in 0..n {
                assert_eq!(o[k].app, names[k]);
                assert_eq!(o[k].rect.w, ms[k]);
            }
            assert_eq!(o[0].rect.x, 3440.);
            assert!((o[n - 1].rect.x + o[n - 1].rect.w - 4792.).abs() < 1e-9);
            let _ = ov;
            for (k, s) in o.iter().enumerate() {
                // 최종 리뷰 1(사용자 결정 2026-12-15): 모든 창이 영역 안(영역보다 넓은 창은 영역 시작에 맞춤).
                // 아주 넓은 창은 영역 안에 두느라 앞 창보다 왼쪽에서 시작할 수 있다(영역 안이 우선).
                let r = s.rect;
                let inside = r.x + r.w <= 4792. + 1e-9 || (r.w > 1352. && r.x == 3440.);
                assert!(r.x >= 3440. - 1e-9 && inside, "{k}: {r:?} mins {ms:?}");
            }
        }
    }
    #[test] // 최종 리뷰 1: 1회차 실제 예(최소 170·776·824, 길이 1352) — 비례로 줄여 영역 안에, 첫 창도 보임
    fn overflow_three_scaled_inside() {
        let mp: HashMap<String, MinSize> =
            [("a", 170.), ("b", 776.), ("c", 824.)].iter().map(|(k, w)| (k.to_string(), MinSize { w: *w, h: 0. })).collect();
        let o = layout(&h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 1.)]), A, 30., &|a: &str| mp[a]);
        let xs: Vec<f64> = o.iter().map(|s| s.rect.x - 3440.).collect();
        assert_eq!(xs[0], 0.);
        assert!((xs[1] - 170. * 528. / 946.).abs() < 1e-9, "{xs:?}");
        assert_eq!(xs[2], 528.);
        // 오른쪽으로 넘치던 예(최소 800·800·10): 가운데 창 끝이 영역 안
        let mp: HashMap<String, MinSize> =
            [("a", 800.), ("b", 800.), ("c", 10.)].iter().map(|(k, w)| (k.to_string(), MinSize { w: *w, h: 0. })).collect();
        let o = layout(&h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 1.)]), A, 30., &|a: &str| mp[a]);
        assert!(o[1].rect.x + o[1].rect.w <= 4792., "{:?}", o[1].rect);
    }
    #[test]
    fn m6() {
        let o = layout(
            &v(vec![(app("muse"), 1.), (app("slack"), 1.)]),
            A,
            30.,
            &q1(),
        );
        assert_eq!(
            rects(&o),
            vec![r(3440., 530., 1352., 512.), r(3440., 979., 1352., 400.)]
        );
        assert!(o.iter().any(|s| s.overflow_h));
        assert!(o.iter().all(|s| !s.overflow_w));
    }
    #[test]
    fn m7() {
        let o = layout(
            &v(vec![(app("pickle"), 1.), (app("a"), 1.)]),
            A,
            30.,
            &mm(&[("pickle", 0., 600.)]),
        );
        assert_eq!(
            rects(&o),
            vec![r(3440., 530., 1352., 600.), r(3440., 1130., 1352., 249.)]
        );
    }
    #[test]
    fn m8() {
        let o = layout(
            &h(vec![
                (app("muse"), 0.4),
                (v(vec![(app("pickle"), 1.), (app("chrome"), 1.)]), 0.6),
            ]),
            A,
            30.,
            &q1(),
        );
        assert_eq!(
            rects(&o),
            vec![
                r(3440., 530., 541., 849.),
                r(3981., 530., 811., 600.),
                r(3981., 727., 811., 652.)
            ]
        );
        assert!(o.iter().any(|s| s.overflow_h));
        assert!(o.iter().all(|s| !s.overflow_w));
    }
    #[test]
    fn c16_coords() {
        // config 정규화 결과(muse .4, chrome .6)와 (slack) 단독 루트
        assert_eq!(
            rects(&layout(
                &h(vec![(app("muse"), 0.4), (app("chrome"), 0.6)]),
                A,
                30.,
                &none
            )),
            vec![r(3440., 530., 541., 849.), r(3981., 530., 811., 849.)]
        );
        assert_eq!(rects(&layout(&app("slack"), A, 30., &none)), vec![A]);
    }
}
#[cfg(test)]
mod eval_obs {
    use super::*;
    #[test]
    fn unknown_min_in_full_overflow() {
        let n = Node::Container {
            kind: Kind::Tiles,
            dir: Dir::H,
            children: vec![
                (Node::App("a".into()), 1.),
                (Node::App("b".into()), 1.),
                (Node::App("c".into()), 1.),
            ],
        };
        let m = |a: &str| match a {
            "a" => MinSize { w: 1000., h: 0. },
            "c" => MinSize { w: 500., h: 0. },
            _ => MinSize::default(),
        };
        let o = layout(
            &n,
            Rect {
                x: 3440.,
                y: 530.,
                w: 1352.,
                h: 849.,
            },
            30.,
            &m,
        );
        println!(
            "OBS {:?}",
            o.iter()
                .map(|s| (s.app.clone(), s.rect.x, s.rect.w))
                .collect::<Vec<_>>()
        );
    }
}

#[cfg(test)]
mod eval_stage3 {
    use super::*;
    use std::collections::HashMap;
    const A: Rect = Rect { x: 3440., y: 530., w: 1352., h: 849. };
    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect { Rect { x, y, w, h } }
    fn app(a: &str) -> Node { Node::App(a.into()) }
    fn acc(dir: Dir, a: &str, b: &str) -> Node { Node::Container { kind: Kind::Accordion, dir, children: vec![(app(a), 1.), (app(b), 1.)] } }
    fn h(c: Vec<(Node, f64)>) -> Node { Node::Container { kind: Kind::Tiles, dir: Dir::H, children: c } }
    fn none(_: &str) -> MinSize { MinSize::default() }
    fn mm(p: &[(&'static str, f64, f64)]) -> impl Fn(&str) -> MinSize {
        let m: HashMap<String, MinSize> = p.iter().map(|(a, w, h)| (a.to_string(), MinSize { w: *w, h: *h })).collect();
        move |a: &str| m.get(a).copied().unwrap_or_default()
    }
    fn q1() -> impl Fn(&str) -> MinSize { mm(&[("slack", 694., 400.), ("chrome", 620., 652.), ("muse", 480., 512.), ("pickle", 375., 600.)]) }
    fn rects(s: &[Slot]) -> Vec<Rect> { s.iter().map(|s| s.rect).collect() }

    #[test] fn s3_k1() {
        let n = acc(Dir::H, "a", "b");
        assert_eq!(rects(&layout(&n, A, 30., &none)), [r(3440., 530., 1322., 849.), r(3470., 530., 1322., 849.)]);
        assert_eq!(rects(&layout(&n, A, 0., &none)), [r(3440., 530., 1352., 849.), r(3440., 530., 1352., 849.)]);
        assert_eq!(rects(&layout(&n, A, 100., &none)), [r(3440., 530., 1252., 849.), r(3540., 530., 1252., 849.)]);
    }
    #[test] fn s3_k2() {
        assert_eq!(rects(&layout(&acc(Dir::V, "a", "b"), A, 30., &none)), [r(3440., 530., 1352., 819.), r(3440., 560., 1352., 819.)]);
    }
    #[test] fn s3_k3() {
        let t4 = h(vec![(acc(Dir::H, "muse", "slack"), 0.54), (app("chrome"), 0.46)]);
        let s = layout(&t4, A, 30., &q1());
        assert_eq!(rects(&s), [r(3440., 530., 700., 849.), r(3470., 530., 700., 849.), r(4170., 530., 622., 849.)]);
        assert!(s.iter().all(|s| !s.overflow_w && !s.overflow_h), "{s:?}");
    }
    #[test] fn s3_k4() {
        assert_eq!(min_size(&acc(Dir::H, "muse", "slack"), 30., &q1()), MinSize { w: 724., h: 512. });
        assert_eq!(min_size(&acc(Dir::V, "pickle", "chrome"), 30., &q1()), MinSize { w: 620., h: 682. });
    }
    #[test] fn s3_k5_known() {
        let t = h(vec![(acc(Dir::H, "muse", "slack"), 0.3), (app("chrome"), 0.7)]);
        let s = layout(&t, A, 30., &q1());
        assert_eq!(rects(&s), [r(3440., 530., 694., 849.), r(3470., 530., 694., 849.), r(4164., 530., 628., 849.)]);
        assert!(s.iter().any(|s| s.overflow_w), "{s:?}");
    }
    #[test] fn s3_k6() {
        let s = layout(&acc(Dir::H, "a", "b"), r(0., 25., 700., 849.), 30., &mm(&[("a", 694., 0.), ("b", 690., 0.)]));
        assert_eq!(rects(&s), [r(0., 25., 694., 849.), r(30., 25., 690., 849.)]);
        assert!(s.iter().any(|s| s.overflow_w), "{s:?}");
        let t = h(vec![(acc(Dir::H, "pickle", "chrome"), 1.), (app("a"), 1.)]);
        let q = mm(&[("chrome", 620., 652.), ("pickle", 375., 600.)]);
        let s = layout(&t, r(0., 0., 1352., 600.), 30., &q);
        let (p, c) = (s[0].rect, s[1].rect);
        assert_eq!((p.y, c.y, p.h, c.h, c.x - p.x), (0., 0., 600., 652., 30.));
        assert!(s.iter().any(|s| s.overflow_h), "{s:?}");
    }
}
