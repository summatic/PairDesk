//! 손쉬운 사용(AX)으로 창을 다루는 `WindowBackend` (3판 5.3, 4판 4.5·Q-T1).
//! 앱 식별자는 번들 ID다. AX 속성 쓰기는 위치·크기·최소화·전체 화면(해제만), 동작은 AXRaise뿐이다.

use super::ax::{Ax, AxError};
use crate::core::apply::{BackendError, Found, WindowBackend};
use crate::core::geom::Rect;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplicationActivationOptions, NSRunningApplication, NSWorkspace, NSWorkspaceOpenConfiguration,
};
use objc2_core_foundation::{CGPoint, CGSize};
use objc2_foundation::NSString;

pub struct MacBackend;

fn to_backend(e: AxError) -> BackendError {
    match e {
        AxError::Gone | AxError::NoValue => BackendError::Gone,
        AxError::NotResponding | AxError::NotTrusted | AxError::Other(_) => {
            BackendError::NotResponding
        }
    }
}

/// 실행 중인 앱(매번 새로 조회).
fn running(bundle: &str) -> Option<Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle))
        .iter()
        .find(|a| !a.isTerminated())
}

fn is_standard(w: &Ax) -> Result<bool, AxError> {
    Ok(w.subrole()?.as_deref() == Some("AXStandardWindow"))
}

impl WindowBackend for MacBackend {
    type W = Ax;

    fn is_running(&self, app: &str) -> bool {
        running(app).is_some()
    }

    fn launch(&self, app: &str) -> Result<(), BackendError> {
        let ws = NSWorkspace::sharedWorkspace();
        let url = ws
            .URLForApplicationWithBundleIdentifier(&NSString::from_str(app))
            .ok_or(BackendError::LaunchFailed)?;
        let config = NSWorkspaceOpenConfiguration::configuration();
        config.setActivates(false);
        // 꺼진 앱은 실행, 실행 중인 앱은 "다시 열기"(Dock 아이콘 클릭과 같음). 결과는 find_window로 확인한다.
        ws.openApplicationAtURL_configuration_completionHandler(&url, &config, None);
        Ok(())
    }

    fn find_window(&self, app: &str) -> Result<Found<Ax>, BackendError> {
        let a = running(app).ok_or(BackendError::Gone)?;
        // 숨긴 앱은 창 목록이 비어 보인다. 먼저 숨김을 풀고 찾는다(못 찾으면 apply가 250ms마다 다시 찾음).
        if a.isHidden() {
            a.unhide();
        }
        let pid = a.processIdentifier();
        let el = Ax::app(pid);
        let mut pick = None;
        for name in ["AXMainWindow", "AXFocusedWindow"] {
            if let Some(w) = el.element(name).map_err(to_backend)?
                && is_standard(&w).map_err(to_backend)?
            {
                pick = Some(w);
                break;
            }
        }
        if pick.is_none() {
            for w in el.elements("AXWindows").map_err(to_backend)? {
                if is_standard(&w).map_err(to_backend)? {
                    pick = Some(w);
                    break;
                }
            }
        }
        let Some(w) = pick else {
            return Ok(Found::NoWindow);
        };
        if w.bool_attr("AXFullScreen").map_err(to_backend)? == Some(true) {
            Ok(Found::FullScreen(w))
        } else {
            Ok(Found::Window(w))
        }
    }

    fn prepare(&self, app: &str, w: &Ax) -> Result<(), BackendError> {
        if let Some(a) = running(app)
            && a.isHidden()
        {
            a.unhide();
        }
        if w.bool_attr("AXMinimized").map_err(to_backend)? == Some(true) {
            w.set_bool("AXMinimized", false).map_err(to_backend)?;
        }
        Ok(())
    }

    fn exit_full_screen(&self, w: &Ax) -> Result<(), BackendError> {
        w.set_bool("AXFullScreen", false).map_err(to_backend)
    }

    fn frame(&self, w: &Ax) -> Result<Rect, BackendError> {
        let p = w.position().map_err(to_backend)?;
        let s = w.size().map_err(to_backend)?;
        Ok(Rect {
            x: p.x,
            y: p.y,
            w: s.width,
            h: s.height,
        })
    }

    fn set_frame(&self, w: &Ax, r: Rect) -> Result<Rect, BackendError> {
        // 위치 → 크기 → 위치: 화면 끝에서 크기가 잘리지 않게 한다(3판 5.3).
        let p = CGPoint::new(r.x, r.y);
        w.set_position(p).map_err(to_backend)?;
        w.set_size(CGSize::new(r.w, r.h)).map_err(to_backend)?;
        w.set_position(p).map_err(to_backend)?;
        self.frame(w)
    }

    fn raise(&self, w: &Ax) -> Result<(), BackendError> {
        // Q-T1: 비활성 앱 창 AXRaise가 다른 앱 창 사이의 겹침 순서를 정한다(6/6).
        w.raise().map_err(to_backend)
    }

    fn focus(&self, app: &str, w: &Ax) -> Result<(), BackendError> {
        w.raise().map_err(to_backend)?;
        let a = running(app).ok_or(BackendError::Gone)?;
        // Q9: 단축키 직후 작업 스레드에서 부르면 받아들여진다.
        if a.activateWithOptions(NSApplicationActivationOptions::empty()) {
            Ok(())
        } else {
            Err(BackendError::NotResponding)
        }
    }
}
