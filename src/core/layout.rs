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

/// 배치 대상 영역(AX 좌표). 내장 화면이 있으면 그 화면, 없으면 주 화면의 visibleFrame.
pub fn pick_target(screens: &[ScreenInfo]) -> Option<Rect> {
    let primary = screens.first()?;
    let target = screens.iter().find(|s| s.builtin).unwrap_or(primary);
    Some(cocoa_to_ax(target.visible_cocoa, primary.frame_cocoa.h))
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

    #[test] // R2
    fn tolerance_2_skips_3_moves() {
        assert!(within_tolerance(A, Rect { x: A.x + 2., w: A.w - 2., ..A }));
        assert!(!within_tolerance(A, Rect { x: A.x + 3., ..A }));
        assert!(!within_tolerance(A, Rect { h: A.h - 3., ..A }));
    }
}
