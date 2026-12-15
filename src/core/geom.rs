//! 좌표·크기 기본 타입. 단위는 pt.

/// 사각형 영역. AX 좌표계(주 화면 왼쪽 위 원점, 아래로 y 증가)나 Cocoa 좌표계 값을 담는다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// 두 칸 가운데 어느 쪽인지.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}
