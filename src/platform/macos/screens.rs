//! 화면 목록과 맨 앞 앱(메인 스레드). 4판 4.1·D10.

use crate::core::geom::Rect;
use crate::core::layout::ScreenInfo;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSScreen, NSWorkspace};
use objc2_core_graphics::CGDisplayIsBuiltin;
use objc2_foundation::{NSNumber, NSRect, NSString};

fn rect(r: NSRect) -> Rect {
    Rect {
        x: r.origin.x,
        y: r.origin.y,
        w: r.size.width,
        h: r.size.height,
    }
}

/// 연결된 화면. 0번은 주 화면(메뉴 막대가 있는 화면, `NSScreen.screens` 문서) — `layout`이 이 순서를 가정한다.
pub fn screens(mtm: MainThreadMarker) -> Vec<ScreenInfo> {
    NSScreen::screens(mtm)
        .iter()
        .map(|s| {
            let id = s
                .deviceDescription()
                .objectForKey(&NSString::from_str("NSScreenNumber"))
                .and_then(|v| v.downcast::<NSNumber>().ok())
                .map(|n| n.unsignedIntValue());
            ScreenInfo {
                builtin: id.is_some_and(|d| CGDisplayIsBuiltin(d)),
                frame_cocoa: rect(s.frame()),
                visible_cocoa: rect(s.visibleFrame()),
            }
        })
        .collect()
}

/// 탭을 바꾸는 순간 맨 앞 앱의 번들 ID를 한 번 읽는다. 기억 갱신에만 쓰고 로그에 남기지 않는다(D10).
pub fn frontmost_bundle_id(_mtm: MainThreadMarker) -> Option<String> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()?
        .bundleIdentifier()
        .map(|s| s.to_string())
}
