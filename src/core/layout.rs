//! 대상 화면 고르기, 좌표 변환, 두 칸 나누기, 최소 너비 넘침 조정 (설계 4절·6.2·6.3, R2).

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

/// 최소 너비를 반영한 두 칸과, 각 창이 칸을 넘쳤는지 여부.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    pub left: Rect,
    pub right: Rect,
    pub left_overflow: bool,
    pub right_overflow: bool,
}

/// Cocoa 좌표를 AX 좌표로 바꾼다: `ax_y = 주 화면 높이 − (y + h)`.
pub fn cocoa_to_ax(r: Rect, primary_height: f64) -> Rect {
    Rect { y: primary_height - (r.y + r.h), ..r }
}

/// 배치 대상 영역(AX 좌표). 내장 화면이 있으면 그 화면, 없으면 주 화면의 visibleFrame.
pub fn pick_target(screens: &[ScreenInfo]) -> Option<Rect> {
    let primary = screens.first()?;
    let target = screens.iter().find(|s| s.builtin).unwrap_or(primary);
    Some(cocoa_to_ax(target.visible_cocoa, primary.frame_cocoa.h))
}

/// 영역을 왼쪽·오른쪽 두 칸으로 나눈다. 왼쪽 너비는 `floor(W × split + 0.5)`.
pub fn split_area(area: Rect, split: f64) -> (Rect, Rect) {
    let left_w = (area.w * split + 0.5).floor();
    let left = Rect { w: left_w, ..area };
    let right = Rect { x: area.x + left_w, w: area.w - left_w, ..area };
    (left, right)
}

/// 앱의 최소 너비가 칸보다 크면 그 창은 최소 너비로 자기 바깥 끝(왼쪽 창은 왼쪽 끝,
/// 오른쪽 창은 오른쪽 끝)에 붙이고, 짝 창은 남은 너비를 쓴다. 짝 창의 최소 너비가
/// 남은 너비보다 크면 짝 창도 바깥 끝에 붙고 가운데가 겹친다 (설계 6.3).
pub fn fit_min_widths(area: Rect, split: f64, left_min: Option<f64>, right_min: Option<f64>) -> Fit {
    let (left, right) = split_area(area, split);
    let lm = left_min.unwrap_or(0.0);
    let rm = right_min.unwrap_or(0.0);
    let anchor_left = |w: f64| Rect { w, ..left };
    let anchor_right = |w: f64| Rect { x: area.x + area.w - w, w, ..right };
    if lm > left.w {
        let rest = (area.w - lm).max(0.0);
        let right_overflow = rm > rest;
        let right = if right_overflow { anchor_right(rm) } else { Rect { x: area.x + lm, w: rest, ..right } };
        return Fit { left: anchor_left(lm), right, left_overflow: true, right_overflow };
    }
    if rm > right.w {
        let rest = (area.w - rm).max(0.0);
        let left_overflow = lm > rest;
        let left = anchor_left(if left_overflow { lm } else { rest });
        return Fit { left, right: anchor_right(rm), left_overflow, right_overflow: true };
    }
    Fit { left, right, left_overflow: false, right_overflow: false }
}

/// 실제 창이 목표보다 넓거나 높으면(허용 오차 초과) 넘친 것이다.
pub fn overflows(target: Rect, actual: Rect) -> bool {
    actual.w > target.w + TOLERANCE || actual.h > target.h + TOLERANCE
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

    #[test] // L2-L1
    fn split_half() {
        assert_eq!(split_area(A, 0.5), (r(3440., 530., 676., 849.), r(4116., 530., 676., 849.)));
    }

    #[test] // L2-L2
    fn split_40() {
        assert_eq!(split_area(A, 0.4), (r(3440., 530., 541., 849.), r(3981., 530., 811., 849.)));
    }

    #[test] // L2-L3
    fn split_all_widths_and_ratios_have_no_gap() {
        for w in 1000..=2000 {
            for s in 20..=80 {
                let split = s as f64 / 100.0;
                let area = Rect { w: w as f64, ..A };
                let (l, rt) = split_area(area, split);
                assert_eq!(l.w, (w as f64 * split + 0.5).floor(), "w={w} split={split}");
                assert_eq!(l.w + rt.w, w as f64);
                assert_eq!(rt.x, l.x + l.w);
                assert_eq!((l.h, rt.h), (A.h, A.h));
            }
        }
    }

    #[test] // L2-L10
    fn split_half_odd_rounds_up() {
        let (l, rt) = split_area(Rect { w: 1351., ..A }, 0.5);
        assert_eq!((l.w, rt.w), (676., 675.));
    }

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

    #[test] // L2-M1
    fn fit_left_overflow() {
        let f = fit_min_widths(A, 0.4, Some(700.), None);
        assert_eq!((f.left, f.right), (r(3440., 530., 700., 849.), r(4140., 530., 652., 849.)));
        assert!(f.left_overflow && !f.right_overflow);
    }

    #[test] // L2-M2
    fn fit_right_overflow_anchors_right_edge() {
        let f = fit_min_widths(A, 0.5, None, Some(900.));
        assert_eq!((f.left, f.right), (r(3440., 530., 452., 849.), r(3892., 530., 900., 849.)));
        assert!(f.right_overflow && !f.left_overflow);
    }

    #[test] // L2-M3
    fn fit_both_overflow_anchor_outer_edges() {
        let f = fit_min_widths(A, 0.4, Some(700.), Some(800.));
        assert_eq!((f.left, f.right), (r(3440., 530., 700., 849.), r(3992., 530., 800., 849.)));
        assert!(f.left_overflow && f.right_overflow);
    }

    #[test] // L2-M4
    fn taller_than_area_is_top_aligned_and_overflows() {
        let (l, _) = split_area(A, 0.5);
        assert_eq!(l.y, 530.);
        assert!(overflows(l, Rect { h: 900., ..l }));
    }

    #[test] // L2-M5
    fn fit_small_min_width_changes_nothing() {
        let f = fit_min_widths(A, 0.5, Some(600.), None);
        assert_eq!((f.left, f.right), split_area(A, 0.5));
        assert!(!f.left_overflow && !f.right_overflow);
    }

    #[test] // R2
    fn tolerance_2_skips_3_moves() {
        assert!(within_tolerance(A, Rect { x: A.x + 2., w: A.w - 2., ..A }));
        assert!(!within_tolerance(A, Rect { x: A.x + 3., ..A }));
        assert!(!within_tolerance(A, Rect { h: A.h - 3., ..A }));
    }
}
