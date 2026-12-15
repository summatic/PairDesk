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
    let total: f64 = weights.iter().sum();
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

/// tiles 한 줄 조정(4.3). (시작 오프셋, 길이, 최소로 고정됐는지)를 돌려준다.
fn line(len: f64, weights: &[f64], mins: &[f64]) -> Vec<(f64, f64, bool)> {
    let n = weights.len();
    let sum_m: f64 = mins.iter().sum();
    if sum_m > len && n > 1 {
        // 다 안 들어감: 모두 최소 크기, 겹침을 고르게 나눈다.
        let ov = (sum_m - len) / (n - 1) as f64;
        let mut start = 0.0;
        return mins
            .iter()
            .enumerate()
            .map(|(k, &m)| {
                let s = start - k as f64 * ov;
                start += m;
                (s, m, true)
            })
            .collect();
    }
    let mut fixed: Vec<Option<f64>> = vec![None; n];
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
            fixed[k] = Some(mins[k]);
            lens[k] = mins[k];
        }
    }
    let mut start = 0.0;
    (0..n)
        .map(|k| {
            let s = start;
            start += lens[k];
            (s, lens[k], fixed[k].is_some())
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
}
