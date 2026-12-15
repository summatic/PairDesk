//! Task 2 실험 모드. `open dist/Pairdesk.app --args --spike <이름> [인자]`로 실행하고
//! 결과를 `~/Library/Logs/pairdesk/spike.log`에 숫자·하위 역할로만 남긴다(창 제목은 읽지 않는다).
//! Task 8에서 지운다.

use crate::platform::macos::ax::Ax;
use crate::platform::macos::permissions;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
use objc2_core_foundation::CGSize;
use objc2_foundation::NSString;
use std::fs::OpenOptions;
use std::io::Write;
use std::thread::sleep;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn log(line: &str) {
    let Some(home) = dirs::home_dir() else { return };
    let dir = home.join("Library/Logs/pairdesk");
    let _ = std::fs::create_dir_all(&dir);
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(dir.join("spike.log")) {
        let _ = writeln!(f, "{ts} {line}");
    }
}

fn pid_of(bundle: &str) -> Option<i32> {
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle));
    apps.iter().next().map(|a| a.processIdentifier())
}

fn frontmost_pid() -> Option<i32> {
    NSWorkspace::sharedWorkspace().frontmostApplication().map(|a| a.processIdentifier())
}

fn describe(w: &Ax) -> String {
    let sub = w.subrole().ok().flatten().unwrap_or_else(|| "-".into());
    let pos = w.position().map_or("? ?".into(), |p| format!("{} {}", p.x, p.y));
    let size = w.size().map_or("? ?".into(), |s| format!("{} {}", s.width, s.height));
    let flag = |n| w.bool_attr(n).ok().flatten().map_or("-", |b| if b { "1" } else { "0" });
    format!("subrole={sub} pos={pos} size={size} min={} full={} main={}", flag("AXMinimized"), flag("AXFullScreen"), flag("AXMain"))
}

pub fn run(args: &[String]) {
    let name = args.first().map(String::as_str).unwrap_or("");
    let bundle = args.get(1).cloned().unwrap_or_default();
    log(&format!("--- spike {name} {bundle} trusted={}", permissions::is_trusted()));
    if !permissions::is_trusted() {
        permissions::prompt();
        log("권한 없음: 요청 창을 띄움. 권한을 켠 뒤 다시 실행");
        return;
    }
    match name {
        "windows" => windows(&bundle),
        "activate" => activate(&bundle, args.get(2).map_or("a", String::as_str)),
        "hotkey" => hotkey(&bundle),
        "minsize" => minsize(&bundle),
        "q12" => q12(&bundle),
        "reopen" => reopen(&bundle),
        "unfull" => unfull(&bundle),
        "listen" => listen(),
        _ => log("알 수 없는 실험"),
    }
    log("--- 끝");
}

/// Q8·Q2·R10: 세 경로가 돌려주는 창의 하위 역할·위치·크기.
fn windows(bundle: &str) {
    let Some(pid) = pid_of(bundle) else { return log("실행 중 아님") };
    let app = Ax::app(pid);
    for attr in ["AXMainWindow", "AXFocusedWindow"] {
        match app.element(attr) {
            Ok(Some(w)) => log(&format!("{attr}: {}", describe(&w))),
            Ok(None) => log(&format!("{attr}: 없음")),
            Err(e) => log(&format!("{attr}: 오류 {e:?}")),
        }
    }
    log(&format!("AXWindows 개수={:?} 형식={:?}", app.count("AXWindows"), app.type_name("AXWindows")));
    if let Ok(Some(w)) = app.element("AXMainWindow") {
        log(&format!("주 창 AXFullScreen 형식={:?} AXMinimized 형식={:?}", w.type_name("AXFullScreen"), w.type_name("AXMinimized")));
    }
    match app.elements("AXWindows") {
        Ok(ws) => {
            log(&format!("AXWindows: {}개", ws.len()));
            for (i, w) in ws.iter().enumerate() {
                log(&format!("  [{i}] {}", describe(w)));
            }
        }
        Err(e) => log(&format!("AXWindows: 오류 {e:?}")),
    }
}

/// Q9: 4초 동안 다른 앱을 앞에 두게 한 뒤, 방식 a(NSRunningApplication activate) 또는
/// b(AXFrontmost + 창 AXMain)로 앞으로 가져오고, 맨 앞 앱이 바뀌었는지 3회 기록한다.
fn activate(bundle: &str, method: &str) {
    let Some(pid) = pid_of(bundle) else { return log("실행 중 아님") };
    for trial in 1..=3 {
        sleep(Duration::from_secs(4));
        let before = frontmost_pid();
        let ok = match method {
            "a" => {
                let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle));
                apps.iter().next().is_some_and(|a| a.activateWithOptions(NSApplicationActivationOptions::empty()))
            }
            _ => {
                let app = Ax::app(pid);
                let main = app.element("AXMainWindow").ok().flatten();
                let r1 = app.set_bool("AXFrontmost", true);
                let r2 = main.map(|w| w.set_bool("AXMain", true).and_then(|_| w.raise()));
                r1.is_ok() && r2.is_none_or(|r| r.is_ok())
            }
        };
        sleep(Duration::from_millis(300));
        let after = frontmost_pid();
        log(&format!("방식 {method} 시도 {trial}: 호출 결과={ok} 앞 앱 전={} 후={} 대상={pid} 성공={}", fmt(before), fmt(after), after == Some(pid)));
    }
}

fn fmt(p: Option<i32>) -> String {
    p.map_or("-".into(), |p| p.to_string())
}

/// Q11·Q9: ⌃⌥1~4를 90초 동안 등록한다. 누를 때마다 대상 앱을 방식 하나로 앞으로 가져오고 결과를 기록한다.
/// 1 = NSRunningApplication activate, 2 = AXFrontmost + AXMain + AXRaise,
/// 3 = activateFromApplication(우리 앱), 4 = 우리 앱 activate → yieldActivation → 대상 activate.
fn hotkey(bundle: &str) {
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use std::str::FromStr;
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};

    let bundle = bundle.to_string();
    let mut event_loop = EventLoopBuilder::new().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);
    // 메인 스레드에서 관리자를 만들고 등록한다. 등록을 유지하려고 이벤트 루프가 끝날 때까지 붙잡아 둔다.
    let manager = GlobalHotKeyManager::new();
    let mut ids = Vec::new();
    match &manager {
        Ok(m) => {
            for n in 1..=4 {
                let hk = HotKey::from_str(&format!("Ctrl+Alt+Digit{n}")).expect("형식");
                log(&format!("등록 ⌃⌥{n}: {:?}", m.register(hk).map_err(|e| e.to_string())));
                ids.push(hk.id());
            }
        }
        Err(e) => log(&format!("관리자 생성 실패: {e}")),
    }
    let start = Instant::now();
    let mut done = false;
    event_loop.run(move |_event, _, flow| {
        let _keep = &manager;
        if done {
            *flow = ControlFlow::Exit;
            return;
        }
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(50));
        while let Ok(e) = GlobalHotKeyEvent::receiver().try_recv() {
            if e.state != HotKeyState::Pressed {
                continue;
            }
            let Some(n) = ids.iter().position(|id| *id == e.id).map(|i| i + 1) else { continue };
            // 실제 앱 구조대로: 메인 스레드는 막지 않는다. 방식 3·4(메인 스레드 API)만 여기서 부르고,
            // 나머지 호출과 측정은 작업 스레드에서 한다.
            let before = frontmost_pid();
            let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(&bundle));
            let Some(target) = apps.iter().next() else { log("대상 실행 중 아님"); continue };
            let pid = target.processIdentifier();
            let main_ok = match n {
                3 => Some(target.activateWithOptions(NSApplicationActivationOptions::empty())),
                4 => {
                    let mtm = MainThreadMarker::new().expect("메인 스레드");
                    let me = NSApplication::sharedApplication(mtm);
                    me.yieldActivationToApplication(&target);
                    Some(target.activateFromApplication_options(&NSRunningApplication::currentApplication(), NSApplicationActivationOptions::empty()))
                }
                _ => None,
            };
            let bundle2 = bundle.clone();
            std::thread::spawn(move || {
                let ok = main_ok.unwrap_or_else(|| match n {
                    1 => {
                        let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(&bundle2));
                        apps.iter().next().is_some_and(|a| a.activateWithOptions(NSApplicationActivationOptions::empty()))
                    }
                    _ => {
                        let app = Ax::app(pid);
                        let main = app.element("AXMainWindow").ok().flatten();
                        let r = app.set_bool("AXFrontmost", true);
                        let w = main.map(|w| w.set_bool("AXMain", true).and_then(|_| w.raise()));
                        r.is_ok() && w.is_none_or(|w| w.is_ok())
                    }
                });
                let t = Instant::now();
                let mut switched = None;
                while t.elapsed() < Duration::from_millis(1500) {
                    if frontmost_pid() == Some(pid) {
                        switched = Some(t.elapsed().as_millis());
                        break;
                    }
                    sleep(Duration::from_millis(20));
                }
                let how = ["", "작업 스레드 activate", "작업 스레드 AXFrontmost", "메인 스레드 activate", "메인 스레드 yield+activateFrom"][n];
                log(&format!("⌃⌥{n} {how}: 호출 결과={ok} 앞 앱 전={} 전부터 대상={} 바뀐 시각={}", fmt(before), before == Some(pid), switched.map_or("1.5초 안에 안 바뀜".into(), |ms| format!("{ms}ms"))));
            });
        }
        if start.elapsed() > Duration::from_secs(90) {
            done = true;
            log("90초 경과, 종료");
            log("--- 끝");
            *flow = ControlFlow::Exit;
        }
    });
}

/// Q1: 창을 300×300으로 줄여 실제 최소 크기를 읽고 원래대로 되돌린다.
fn minsize(bundle: &str) {
    let Some(pid) = pid_of(bundle) else { return log("실행 중 아님") };
    let Ok(Some(w)) = Ax::app(pid).element("AXMainWindow") else { return log("주 창 없음") };
    let was_full = w.bool_attr("AXFullScreen").ok().flatten() == Some(true);
    if was_full {
        log(&format!("전체 화면 해제: {:?}", w.set_bool("AXFullScreen", false)));
        // 해제 애니메이션이 끝나 일반 창 크기가 될 때까지(크기가 1초 동안 그대로일 때까지, 최대 6초) 기다린다.
        let t = Instant::now();
        let mut last = None;
        let mut stable_since = Instant::now();
        while t.elapsed() < Duration::from_secs(6) {
            sleep(Duration::from_millis(200));
            let now = w.size().ok().map(|s| (s.width, s.height));
            if now != last {
                last = now;
                stable_since = Instant::now();
            } else if stable_since.elapsed() >= Duration::from_secs(1) {
                break;
            }
        }
        log(&format!("{}ms 뒤 일반 창: full={:?} 크기={last:?}", t.elapsed().as_millis(), w.bool_attr("AXFullScreen")));
    }
    let (Ok(p), Ok(s)) = (w.position(), w.size()) else { return log("영역을 읽지 못함") };
    log(&format!("원래: {} {} {} {}", p.x, p.y, s.width, s.height));
    let r = w.set_size(CGSize::new(300.0, 300.0));
    sleep(Duration::from_millis(300));
    let actual = w.size();
    log(&format!("300x300 요청 결과={r:?} 실제={:?}", actual.map(|a| (a.width, a.height))));
    let _ = w.set_position(p);
    let _ = w.set_size(s);
    let _ = w.set_position(p);
    sleep(Duration::from_millis(300));
    log(&format!("되돌림: {:?} {:?}", w.position().map(|a| (a.x, a.y)), w.size().map(|a| (a.width, a.height))));
    if was_full {
        log(&format!("전체 화면 복구: {:?}", w.set_bool("AXFullScreen", true)));
    }
}

/// Q12: NSWorkspace 조회, unhide, activate를 작업 스레드에서 부른다(컴파일되면 메인 스레드 표식이 필요 없다는 뜻).
fn q12(bundle: &str) {
    let bundle = bundle.to_string();
    let h = std::thread::spawn(move || {
        let ws = NSWorkspace::sharedWorkspace();
        let url = ws.URLForApplicationWithBundleIdentifier(&NSString::from_str(&bundle));
        let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(&bundle));
        let app = apps.iter().next();
        let unhide = app.as_ref().map(|a| a.unhide());
        let act = app.as_ref().map(|a| a.activateWithOptions(NSApplicationActivationOptions::empty()));
        // 실행·다시 열기 호출도 작업 스레드에서 컴파일되는지(MainThreadMarker 요구 없음) 확인한다. 실제로 부르지는 않는다.
        if std::hint::black_box(false)
            && let Some(url) = &url
        {
            let config = objc2_app_kit::NSWorkspaceOpenConfiguration::configuration();
            config.setActivates(false);
            ws.openApplicationAtURL_configuration_completionHandler(url, &config, None);
        }
        format!("작업 스레드: url={} unhide={unhide:?} activate={act:?} 앞 앱={}", url.is_some(), fmt(frontmost_pid()))
    });
    log(&h.join().unwrap_or_else(|_| "작업 스레드 패닉".into()));
}

/// 실행 중인데 창이 없는 앱에 "다시 열기"(Dock 아이콘 클릭과 같음)를 보내고 창이 생기는지 본다.
fn reopen(bundle: &str) {
    use objc2_app_kit::NSWorkspaceOpenConfiguration;
    let Some(pid) = pid_of(bundle) else { return log("실행 중 아님") };
    let ws = NSWorkspace::sharedWorkspace();
    let Some(url) = ws.URLForApplicationWithBundleIdentifier(&NSString::from_str(bundle)) else { return log("앱 경로 없음") };
    let config = NSWorkspaceOpenConfiguration::configuration();
    config.setActivates(false);
    let start = Instant::now();
    ws.openApplicationAtURL_configuration_completionHandler(&url, &config, None);
    let app = Ax::app(pid);
    while start.elapsed() < Duration::from_secs(10) {
        if let Ok(Some(w)) = app.element("AXMainWindow") {
            log(&format!("{}ms 뒤 주 창: {} 앞 앱={}", start.elapsed().as_millis(), describe(&w), fmt(frontmost_pid())));
            return;
        }
        sleep(Duration::from_millis(250));
    }
    log("10초 안에 창 없음");
}

/// 전체 화면 창을 AXFullScreen=false로 풀고, 일반 창이 될 때까지 걸린 시간과 영역을 본다.
fn unfull(bundle: &str) {
    let Some(pid) = pid_of(bundle) else { return log("실행 중 아님") };
    let app = Ax::app(pid);
    let Ok(Some(w)) = app.element("AXMainWindow") else { return log("주 창 없음") };
    log(&format!("전: {} AXWindows={:?}", describe(&w), app.count("AXWindows")));
    let start = Instant::now();
    log(&format!("AXFullScreen=false 결과={:?}", w.set_bool("AXFullScreen", false)));
    while start.elapsed() < Duration::from_secs(5) {
        sleep(Duration::from_millis(250));
        let full = w.bool_attr("AXFullScreen");
        log(&format!("{}ms: full={full:?} {} AXWindows={:?}", start.elapsed().as_millis(), describe(&w), app.count("AXWindows")));
    }
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    /// kIOHIDRequestTypeListenEvent = 1. 결과 0 = 허용, 1 = 거부, 2 = 아직 묻지 않음.
    fn IOHIDCheckAccess(request: u32) -> u32;
}

/// Q11: 입력 모니터링 권한 상태를 읽기만 한다(요청하지 않는다).
fn listen() {
    let status = unsafe { IOHIDCheckAccess(1) };
    let meaning = match status {
        0 => "허용",
        1 => "거부",
        2 => "아직 묻지 않음",
        _ => "알 수 없음",
    };
    log(&format!("입력 모니터링(IOHIDCheckAccess ListenEvent) = {status} ({meaning})"));
}
