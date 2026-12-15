//! 대상 화면 고르기, 좌표 변환, 제자리 판정 (3판 6.2, R2). 칸 나누기와 넘침 조정은 `core::tree`(4판).

use super::geom::Rect;

/// 이 값(pt) 이하의 차이는 "이미 제자리"로 본다 (R2).
pub const TOLERANCE: f64 = 2.0;

/// 화면 하나의 정보. Cocoa 좌표계(주 화면 왼쪽 아래 원점, 위로 y 증가).
/// 목록의 0번이 주 화면(메뉴 막대가 있는 화면)이다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenInfo {
    pub builtin: bool,
    pub frame_cocoa: Rect,
    pub visible_cocoa: Rect,
}

/// Cocoa 좌표를 AX 좌표로 바꾼다: `ax_y = 주 화면 높이 − (y + h)`.
pub fn cocoa_to_ax(r: Rect, primary_height: f64) -> Rect {
    Rect { y: primary_height - (r.y + r.h), ..r }
}

/// 배치 대상 영역(AX 좌표). 내장 화면이 있으면 그 화면, 없으면 주 화면의 visibleFrame (3판 6.2).
#[cfg(test)]
pub fn pick_target(screens: &[ScreenInfo]) -> Option<Rect> {
    pick_screens(screens, true).0.map(|i| usable_area(screens, i))
}

/// 탭의 트리를 놓을 화면 번호 (4판 4.1): (내장 트리 화면, 외장 트리 화면).
/// 내장 트리 화면은 내장 화면, 없으면 주 화면(0번). 외장 트리 화면은 내장이 아닌 화면 가운데
/// (탭에 내장 트리가 있으면 그 화면을 빼고) 넓이가 가장 큰 화면, 같으면 왼쪽 x가 작은 화면.
pub fn pick_screens(screens: &[ScreenInfo], has_builtin_tree: bool) -> (Option<usize>, Option<usize>) {
    if screens.is_empty() {
        return (None, None);
    }
    let builtin = screens.iter().position(|s| s.builtin).unwrap_or(0);
    let area = |s: &ScreenInfo| s.frame_cocoa.w * s.frame_cocoa.h;
    let external = screens
        .iter()
        .enumerate()
        .filter(|(i, s)| !s.builtin && (!has_builtin_tree || *i != builtin))
        .max_by(|(_, a), (_, b)| area(a).total_cmp(&area(b)).then(b.frame_cocoa.x.total_cmp(&a.frame_cocoa.x)))
        .map(|(i, _)| i);
    (Some(builtin), external)
}

/// 화면 하나의 사용 영역(visibleFrame)을 AX 좌표로.
pub fn usable_area(screens: &[ScreenInfo], i: usize) -> Rect {
    cocoa_to_ax(screens[i].visible_cocoa, screens[0].frame_cocoa.h)
}

/// 네 값의 차이가 모두 허용 오차 이하인가 (R2).
pub fn within_tolerance(a: Rect, b: Rect) -> bool {
    (a.x - b.x).abs() <= TOLERANCE
        && (a.y - b.y).abs() <= TOLERANCE
        && (a.w - b.w).abs() <= TOLERANCE
        && (a.h - b.h).abs() <= TOLERANCE
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Rect = Rect { x: 3440., y: 530., w: 1352., h: 849. };

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    fn screen(builtin: bool, frame: Rect, visible: Rect) -> ScreenInfo {
        ScreenInfo { builtin, frame_cocoa: frame, visible_cocoa: visible }
    }

    const LG: Rect = Rect { x: 0., y: 0., w: 3440., h: 1440. };

    #[test] // L2-L4
    fn target_builtin_right_of_ultrawide() {
        let s = [screen(false, LG, r(0., 0., 3440., 1410.)),
                 screen(true, r(3440., 61., 1352., 878.), r(3440., 61., 1352., 849.))];
        assert_eq!(pick_target(&s), Some(A));
    }

    #[test] // L2-L5
    fn target_builtin_left() {
        let s = [screen(false, LG, LG), screen(true, r(-1352., 0., 1352., 878.), r(-1352., 0., 1352., 849.))];
        assert_eq!(pick_target(&s), Some(r(-1352., 591., 1352., 849.)));
    }

    #[test] // L2-L6
    fn target_primary_below() {
        let s = [screen(false, LG, LG), screen(true, r(0., 1440., 1352., 878.), r(0., 1440., 1352., 849.))];
        assert_eq!(pick_target(&s), Some(r(0., -849., 1352., 849.)));
    }

    #[test] // L2-L7
    fn target_builtin_only() {
        let s = [screen(true, r(0., 0., 1352., 878.), r(0., 0., 1352., 849.))];
        assert_eq!(pick_target(&s), Some(r(0., 29., 1352., 849.)));
    }

    #[test] // L2-L8
    fn target_builtin_not_first() {
        let s = [screen(false, LG, LG), screen(true, r(3440., 61., 1352., 878.), r(3440., 61., 1352., 849.))];
        assert_eq!(pick_target(&s).unwrap().w, 1352.);
    }

    #[test] // L2-L9
    fn target_falls_back_to_primary_without_builtin() {
        let s = [screen(false, LG, r(0., 0., 3440., 1410.)), screen(false, r(3440., 0., 1920., 1080.), r(3440., 0., 1920., 1050.))];
        assert_eq!(pick_target(&s), Some(r(0., 30., 3440., 1410.)));
    }

    #[test]
    fn target_none_when_no_screens() {
        assert_eq!(pick_target(&[]), None);
    }

    // ---- 4판 4.1 화면 고르기 (05 S2-L2-S*) ----
    const X: Rect = Rect { x: 0., y: 0., w: 3440., h: 1440. };
    fn ext(frame: Rect) -> ScreenInfo {
        screen(false, frame, frame)
    }
    fn mbp() -> ScreenInfo {
        screen(true, r(3440., 61., 1352., 878.), r(3440., 61., 1352., 849.))
    }
    /// 고른 화면의 frame(목록 순서와 무관하게 비교).
    fn picked(s: &[ScreenInfo], has_builtin_tree: bool) -> (Option<Rect>, Option<Rect>) {
        let (b, e) = pick_screens(s, has_builtin_tree);
        (b.map(|i| s[i].frame_cocoa), e.map(|i| s[i].frame_cocoa))
    }

    #[test] // S2-L2-S1
    fn external_tree_takes_largest_external() {
        let y = r(-1920., 0., 1920., 1080.);
        let b = mbp().frame_cocoa;
        assert_eq!(picked(&[ext(X), mbp(), ext(y)], true), (Some(b), Some(X)));
        assert_eq!(picked(&[ext(y), mbp(), ext(X)], true), (Some(b), Some(X)));
    }

    #[test] // S2-L2-S2
    fn equal_area_external_picks_smaller_x() {
        let p = r(5000., 0., 1920., 1080.);
        let q = r(-1920., 0., 1920., 1080.);
        assert_eq!(picked(&[ext(p), mbp(), ext(q)], true).1, Some(q));
        assert_eq!(picked(&[ext(q), mbp(), ext(p)], true).1, Some(q));
    }

    #[test] // S2-L2-S3
    fn lid_closed_two_externals() {
        let y = r(3440., 0., 1920., 1080.);
        assert_eq!(picked(&[ext(X), ext(y)], true), (Some(X), Some(y)));
    }

    #[test] // S2-L2-S4, S5
    fn lid_closed_one_external() {
        assert_eq!(picked(&[ext(X)], true), (Some(X), None), "내장 트리가 쓰면 외장 트리는 건너뜀");
        assert_eq!(picked(&[ext(X)], false).1, Some(X), "외장 트리만 있는 탭은 그 화면을 쓴다");
    }

    #[test] // S2-L2-S6, S7
    fn builtin_screen_is_never_external_candidate() {
        assert_eq!(picked(&[mbp()], false).1, None);
        let big_builtin = screen(true, r(0., 0., 5000., 3000.), r(0., 0., 5000., 3000.));
        let small = r(5000., 0., 800., 600.);
        assert_eq!(picked(&[big_builtin, ext(small)], true).1, Some(small));
        assert_eq!(picked(&[big_builtin, ext(small)], false).1, Some(small));
    }

    #[test] // S2-L2-S8
    fn usable_area_converts_each_screen() {
        let s = [screen(false, X, r(0., 0., 3440., 1415.)), ext(r(4792., 0., 1920., 1080.))];
        assert_eq!(usable_area(&s, 0), r(0., 25., 3440., 1415.));
        assert_eq!(usable_area(&s, 1), r(4792., 360., 1920., 1080.));
    }

    #[test]
    fn no_screens_picks_nothing() {
        assert_eq!(pick_screens(&[], true), (None, None));
    }

    #[test] // R2
    fn tolerance_2_skips_3_moves() {
        assert!(within_tolerance(A, Rect { x: A.x + 2., w: A.w - 2., ..A }));
        assert!(!within_tolerance(A, Rect { x: A.x + 3., ..A }));
        assert!(!within_tolerance(A, Rect { h: A.h - 3., ..A }));
    }
}

#[cfg(test)]
mod eval_stage2 {
    use super::*;
    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect { Rect { x, y, w, h } }
    fn ext(f: Rect) -> ScreenInfo { ScreenInfo { builtin: false, frame_cocoa: f, visible_cocoa: f } }
    const B_F: Rect = Rect { x: 3440., y: 61., w: 1352., h: 878. };
    fn b() -> ScreenInfo { ScreenInfo { builtin: true, frame_cocoa: B_F, visible_cocoa: Rect { h: 849., ..B_F } } }
    const XF: Rect = Rect { x: 0., y: 0., w: 3440., h: 1440. };
    fn x() -> ScreenInfo { ScreenInfo { builtin: false, frame_cocoa: XF, visible_cocoa: Rect { h: 1415., ..XF } } }
    const YF: Rect = Rect { x: -2560., y: 0., w: 2560., h: 1440. };
    const PF: Rect = Rect { x: 0., y: 0., w: 2560., h: 1440. };
    const QF: Rect = Rect { x: -2560., y: 0., w: 2560., h: 1440. };
    const SF: Rect = Rect { x: 4792., y: 0., w: 1024., h: 768. };
    fn pk(s: &[ScreenInfo], bt: bool) -> (Option<Rect>, Option<Rect>) {
        let (a, e) = pick_screens(s, bt);
        (a.map(|i| s[i].frame_cocoa), e.map(|i| s[i].frame_cocoa))
    }
    #[test] fn s1() {
        assert_eq!(pk(&[x(), b(), ext(YF)], true), (Some(B_F), Some(XF)));
        assert_eq!(pk(&[ext(YF), b(), x()], true), (Some(B_F), Some(XF)));
    }
    #[test] fn s2() {
        assert_eq!(pk(&[ext(PF), b(), ext(QF)], true).1, Some(QF));
        assert_eq!(pk(&[ext(QF), b(), ext(PF)], true).1, Some(QF));
        assert_eq!(pk(&[ext(PF), b(), ext(QF)], false).1, Some(QF));
    }
    #[test] fn s3() { assert_eq!(pk(&[x(), ext(YF)], true), (Some(XF), Some(YF))); }
    #[test] fn s4() { assert_eq!(pk(&[x()], true), (Some(XF), None)); }
    #[test] fn s5() { assert_eq!(pk(&[x()], false).1, Some(XF)); }
    #[test] fn s6() { assert_eq!(pk(&[b()], false).1, None); }
    #[test] fn s7() {
        const { assert!(B_F.w * B_F.h > SF.w * SF.h) };
        assert_eq!(pk(&[b(), ext(SF)], true), (Some(B_F), Some(SF)));
        assert_eq!(pk(&[b(), ext(SF)], false).1, Some(SF));
        // 순서 바꿔도
        assert_eq!(pk(&[ext(SF), b()], true), (Some(B_F), Some(SF)));
    }
    #[test] fn s8() {
        let z = ScreenInfo { builtin: false, frame_cocoa: r(4792., 0., 1920., 1080.), visible_cocoa: r(4792., 0., 1920., 1080.) };
        let s = [x(), z];
        assert_eq!(usable_area(&s, 0), r(0., 25., 3440., 1415.));
        assert_eq!(usable_area(&s, 1), r(4792., 360., 1920., 1080.));
    }
}
