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
use std::time::Duration;

pub struct MacBackend;

fn to_backend(e: AxError) -> BackendError {
    match e {
        AxError::Gone | AxError::NoValue => BackendError::Gone,
        AxError::NotResponding | AxError::NotTrusted | AxError::Other(_) => {
            BackendError::NotResponding
        }
    }
}

/// 실행 중인 앱(매번 새로 조회). 같은 번들이 여럿이면 pid가 가장 작은 것(호출마다 같은 앱을 고르도록).
fn running(bundle: &str) -> Option<Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle))
        .iter()
        .filter(|a| !a.isTerminated())
        .min_by_key(|a| a.processIdentifier())
}

/// 창 찾기에서 시간 초과와 권한 없음은 앱 전체 오류로 올리고(권한이 꺼졌는데 "창 없음"으로 보면 모든 앱을 다시 연다, 최종 리뷰 4),
/// 그 밖의 오류는 "이 경로에는 창 없음"으로 본다.
fn soft<T>(r: Result<T, AxError>) -> Result<Option<T>, BackendError> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(AxError::NotResponding | AxError::NotTrusted) => Err(BackendError::NotResponding),
        Err(_) => Ok(None),
    }
}

fn is_standard(w: &Ax) -> Result<bool, BackendError> {
    Ok(soft(w.subrole())?.flatten().as_deref() == Some("AXStandardWindow"))
}

/// AXMainWindow → AXFocusedWindow → AXWindows 순서로 첫 일반 창(AXStandardWindow).
fn standard_window(el: &Ax) -> Result<Option<Ax>, BackendError> {
    for name in ["AXMainWindow", "AXFocusedWindow"] {
        if let Some(w) = soft(el.element(name))?.flatten()
            && is_standard(&w)?
        {
            return Ok(Some(w));
        }
    }
    for w in soft(el.elements("AXWindows"))?.unwrap_or_default() {
        if is_standard(&w)? {
            return Ok(Some(w));
        }
    }
    Ok(None)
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
        let el = Ax::app(a.processIdentifier());
        let mut found = standard_window(&el)?;
        // 숨긴 앱의 창은 AXDialog로 보인다(실제 시험). 숨김을 풀고, 풀리는 동안(최대 300ms) 다시 찾는다.
        // 바로 NoWindow를 돌려주면 apply가 "다시 열기"를 불러 창이 하나 더 생길 수 있다.
        if found.is_none() && a.isHidden() {
            a.unhide();
            for _ in 0..6 {
                std::thread::sleep(Duration::from_millis(50));
                found = standard_window(&el)?;
                if found.is_some() {
                    break;
                }
            }
        }
        let Some(w) = found else {
            return Ok(Found::NoWindow);
        };
        if soft(w.bool_attr("AXFullScreen"))?.flatten() == Some(true) {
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
        // 크기를 못 바꾸는 창(고정 크기)은 위치만 옮기고 실제 영역을 돌려준다(넘침 판정은 apply가 한다).
        match w.set_size(CGSize::new(r.w, r.h)) {
            Ok(()) | Err(AxError::NoValue) => {}
            Err(e) => return Err(to_backend(e)),
        }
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
        // Q9: 단축키 직후 작업 스레드에서 부르면 받아들여진다. 거절(false)돼도 창은 이미 놓였으므로 경고하지 않는다.
        let _ = a.activateWithOptions(NSApplicationActivationOptions::empty());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // 최종 리뷰 4: 권한이 꺼지면 "창 없음"으로 보고 모든 앱을 다시 열지 않는다
    fn soft_raises_not_trusted() {
        assert!(matches!(soft::<()>(Err(AxError::NotTrusted)), Err(BackendError::NotResponding)));
        assert!(matches!(soft::<()>(Err(AxError::NotResponding)), Err(BackendError::NotResponding)));
        assert!(matches!(soft::<()>(Err(AxError::NoValue)), Ok(None)));
        assert!(matches!(soft(Ok(1)), Ok(Some(1))));
    }
}
