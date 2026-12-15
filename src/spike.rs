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
        "stack" => stack(&args[1..]),
        "apply" => apply_spike(&bundle),
        "front" => front(args.get(1).is_some_and(|a| a == "notray")),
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

// ---- 4판 Task 3 실험: Q-T1(accordion 겹침 순서), Q-T3(맨 앞 앱 읽기) ----

/// 화면에 보이는 일반 창(layer 0)의 소유 pid를 위에서 아래 순서로. 창 이름·내용은 읽지 않는다.
fn window_order() -> Vec<i32> {
    use objc2_core_foundation::{CFDictionary, CFNumber};
    use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowLayer, kCGWindowOwnerPID};
    let Some(list) = CGWindowListCopyWindowInfo(CGWindowListOption::OptionOnScreenOnly, kCGNullWindowID) else { return vec![] };
    let num = |d: &CFDictionary, key: &objc2_core_foundation::CFString| -> Option<i32> {
        // SAFETY: 창 정보 사전의 값은 CFNumber다(문서). 키는 CoreGraphics 상수.
        let v = unsafe { d.value((key as *const objc2_core_foundation::CFString).cast()) };
        (!v.is_null()).then(|| unsafe { &*v.cast::<CFNumber>() }).and_then(|n| n.as_i32())
    };
    (0..list.count())
        .filter_map(|i| {
            // SAFETY: 배열 원소는 CFDictionary다(문서).
            let d = unsafe { &*list.value_at_index(i).cast::<CFDictionary>() };
            let (layer, pid) = unsafe { (num(d, kCGWindowLayer), num(d, kCGWindowOwnerPID)) };
            (layer == Some(0)).then_some(pid).flatten()
        })
        .collect()
}

/// 겹침 순서를 글자로: A·B·C는 실험 앱, 그 밖은 '.'(앞 12개).
fn order_line(pids: &[Option<i32>; 3]) -> String {
    window_order()
        .iter()
        .take(12)
        .map(|p| match pids.iter().position(|q| *q == Some(*p)) {
            Some(0) => 'A',
            Some(1) => 'B',
            Some(2) => 'C',
            _ => '.',
        })
        .collect()
}

fn front_letter(pids: &[Option<i32>; 3]) -> char {
    let f = frontmost_pid();
    match pids.iter().position(|q| q.is_some() && *q == f) {
        Some(0) => 'A',
        Some(1) => 'B',
        Some(2) => 'C',
        _ => '.',
    }
}

fn activate_bundle(bundle: &str) -> bool {
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(bundle));
    apps.iter().next().is_some_and(|a| a.activateWithOptions(NSApplicationActivationOptions::empty()))
}

fn first_window(pid: i32) -> Option<Ax> {
    let app = Ax::app(pid);
    app.element("AXMainWindow").ok().flatten().or_else(|| app.elements("AXWindows").ok()?.into_iter().next())
}

/// 단축키 ⌃⌥1~4를 `secs`초 동안 등록하고, 누를 때마다 메인 스레드에서 `on(번호)`를 부른다.
/// `tray`가 있으면 메뉴 막대에 그 이름들로 메뉴 항목을 만들고, 고르면 `on(10 + 순번)`.
fn press_loop(secs: u64, tray: &[&str], mut on: impl FnMut(usize) + 'static) {
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
    use std::str::FromStr;
    use tao::event::{Event, StartCause};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};

    let mut event_loop = EventLoopBuilder::new().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);
    let manager = GlobalHotKeyManager::new().expect("단축키 관리자");
    let mut ids = Vec::new();
    for n in 1..=4 {
        let hk = HotKey::from_str(&format!("Ctrl+Alt+Digit{n}")).expect("형식");
        log(&format!("등록 ⌃⌥{n}: {:?}", manager.register(hk).map_err(|e| e.to_string())));
        ids.push(hk.id());
    }
    let names: Vec<String> = tray.iter().map(|s| s.to_string()).collect();
    let mut items: Vec<MenuItem> = Vec::new();
    let mut icon = None;
    let start = Instant::now();
    let mut ended = false;
    event_loop.run(move |event, _, flow| {
        let _keep = (&manager, &icon);
        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(50));
        if let Event::NewEvents(StartCause::Init) = event
            && !names.is_empty()
        {
            let menu = Menu::new();
            for n in &names {
                let it = MenuItem::new(n, true, None);
                menu.append(&it).expect("메뉴");
                items.push(it);
            }
            icon = tray_icon::TrayIconBuilder::new().with_title("PD실험").with_menu(Box::new(menu)).build().ok();
            log(&format!("메뉴 막대 아이콘: {}", icon.is_some()));
        }
        while let Ok(e) = GlobalHotKeyEvent::receiver().try_recv() {
            log(&format!("단축키 신호 {:?} 등록됨={}", e.state, ids.contains(&e.id)));
            if e.state == HotKeyState::Pressed
                && let Some(i) = ids.iter().position(|id| *id == e.id)
            {
                on(i + 1);
            }
        }
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            if let Some(i) = items.iter().position(|it| *it.id() == e.id) {
                on(10 + i);
            }
        }
        if start.elapsed() > Duration::from_secs(secs) {
            if !ended {
                ended = true;
                log(&format!("{secs}초 경과, 종료"));
                log("--- 끝");
            }
            *flow = ControlFlow::Exit;
        }
    });
}

/// Q-T1. 실험 앱 A·B(창을 같은 자리에 계단으로)와 C(다른 앱).
/// 누를 때마다 먼저 "B가 A 위, C가 맨 앞"으로 맞춘 뒤 방식을 하나 해 보고 겹침 순서를 기록한다.
/// ⌃⌥1 = 방식 a: B 창 AXRaise → A 창 AXRaise → C 활성화. ⌃⌥2 = 방식 b: B·A·C 앱을 차례로 활성화.
/// ⌃⌥3 = 방식 a에서 C 활성화 없이(비활성 앱 AXRaise만). 기대: A가 B보다 위.
fn stack(bundles: &[String]) {
    if bundles.len() < 3 {
        log("번들 ID 셋이 필요");
        return;
    }
    let b: Vec<String> = bundles[..3].to_vec();
    press_loop(240, &[], move |n| {
        let b = b.clone();
        std::thread::spawn(move || {
            let pids = [pid_of(&b[0]), pid_of(&b[1]), pid_of(&b[2])];
            let (Some(pa), Some(pb)) = (pids[0], pids[1]) else { log("A·B 실행 중 아님"); return };
            let (Some(wa), Some(wb)) = (first_window(pa), first_window(pb)) else { log("A·B 창 없음"); return };
            let pause = || sleep(Duration::from_millis(400));
            // 준비: 계단 자리, A → B → C 순으로 활성화해 B가 A 위, C가 맨 앞.
            let _ = wb.set_position(objc2_core_foundation::CGPoint { x: 200., y: 200. });
            let _ = wa.set_position(objc2_core_foundation::CGPoint { x: 260., y: 240. });
            for s in [&b[0], &b[1], &b[2]] {
                activate_bundle(s);
                pause();
            }
            log(&format!("⌃⌥{n} 준비 뒤 순서={} 앞={}", order_line(&pids), front_letter(&pids)));
            let how = match n {
                1 | 3 => {
                    let r = (wb.raise().is_ok(), wa.raise().is_ok());
                    if n == 1 {
                        activate_bundle(&b[2]);
                    }
                    format!("방식 a AXRaise B·A={r:?}{}", if n == 1 { " → C 활성화" } else { " (C 활성화 없음)" })
                }
                2 => {
                    let r: Vec<bool> = [&b[1], &b[0], &b[2]].iter().map(|s| activate_bundle(s)).collect();
                    format!("방식 b 활성화 B·A·C={r:?}")
                }
                _ => return,
            };
            pause();
            let order = order_line(&pids);
            let a_above = order.find('A').zip(order.find('B')).map(|(a, b)| a < b);
            log(&format!("⌃⌥{n} {how}: 순서={order} 앞={} A가 B 위={a_above:?}", front_letter(&pids)));
        });
    });
}

/// Q-T3. 단축키(⌃⌥1)와 메뉴 막대 메뉴 항목을 누를 때 메인 스레드에서 맨 앞 앱을 한 번 읽어
/// "누르기 직전 맨 앞 앱"인지, Pairdesk(이 실험 앱)로 바뀌는지를 기록한다. 번들 ID는 실험 기록에만 남긴다.
fn front(no_tray: bool) {
    let me = NSRunningApplication::currentApplication().processIdentifier();
    let menu: &[&str] = if no_tray { &[] } else { &["탭 T 고르기", "탭 U 고르기"] };
    press_loop(240, menu, move |n| {
        let app = NSWorkspace::sharedWorkspace().frontmostApplication();
        let id = app.as_ref().and_then(|a| a.bundleIdentifier()).map_or("-".into(), |s| s.to_string());
        let is_me = app.map(|a| a.processIdentifier()) == Some(me);
        let how = if n >= 10 { format!("메뉴 {}", n - 9) } else { format!("⌃⌥{n}") };
        log(&format!("{how}: 맨 앞 앱={id} 이 앱={is_me}"));
    });
}

/// Task 5 실행 확인: `--spike apply <설정 파일>`. ⌃⌥N을 누르면 그 설정의 N번째 탭을 실제 backend로 적용하고
/// 로그 항목(화면·앱 키·목표·실제·코드)과 경고를 기록한다. 시험용 앱(텍스트 편집기·미리보기)만 쓴다.
fn apply_spike(path: &str) {
    use crate::app::fronts::{Fronts, raise_order};
    use crate::core::apply::{Applier, CancelToken, Job, SystemClock, screens_for_tab};
    use crate::platform::macos::{backend::MacBackend, screens};
    use objc2::MainThreadMarker;
    use std::sync::{Arc, Mutex};

    let Ok(text) = std::fs::read_to_string(path) else { return log("설정 파일을 읽지 못함") };
    let loaded = crate::core::config::parse(&text, |_| true);
    if !loaded.errors.is_empty() {
        return log(&format!("설정 오류 {}개", loaded.errors.len()));
    }
    let config = loaded.config;
    let applier = Arc::new(Mutex::new(Applier::new()));
    let mut fronts = Fronts::default();
    press_loop(1200, &[], move |n| {
        if n == 4 {
            // 진단: 시험 앱 창 상태(숫자·하위 역할만).
            for (k, a) in &config.apps {
                let Some(b) = a.macos.as_deref() else { continue };
                let Some(r) = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(b)).iter().next() else {
                    log(&format!("상태 {k}: 실행 중 아님"));
                    continue;
                };
                let el = Ax::app(r.processIdentifier());
                let main = el.element("AXMainWindow").ok().flatten().map(|w| describe(&w));
                log(&format!("상태 {k}: 숨김={} 창 수={:?} 주 창={}", r.isHidden(), el.count("AXWindows"), main.unwrap_or_else(|| "없음".into())));
            }
            return;
        }
        let Some(tab) = config.tabs.get(n - 1) else { return };
        let mtm = MainThreadMarker::new().expect("메인 스레드");
        let ids = |k: &str| config.apps.get(k).and_then(|a| a.macos.clone()).unwrap_or_default();
        let (jobs, skipped) = screens_for_tab(tab, &screens::screens(mtm), &ids);
        let placed: Vec<_> = jobs.iter().map(|j| j.screen).collect();
        let (front_map, focus) = fronts.resolve(n - 1, tab, &placed);
        let roots: Vec<_> = jobs.iter().map(|j| (j.screen, &j.root)).collect();
        let tree_roots: Vec<_> = jobs.iter().map(|j| &j.root).collect();
        let focus = crate::core::tree::focus_or_first(&tree_roots, &ids(&focus)).unwrap_or_default();
        let job = Job {
            tab_index: n - 1,
            raise_order: raise_order(&roots, &front_map, &focus),
            screens: jobs,
            padding: config.accordion_padding,
            focus,
            skipped_external: skipped.then(|| tab.name.clone()),
        };
        // 번들 ID → 앱 키(기록에는 앱 키만).
        let keys: Vec<(String, String)> = config.apps.iter().filter_map(|(k, a)| a.macos.clone().map(|b| (b, k.clone()))).collect();
        let applier = applier.clone();
        std::thread::spawn(move || {
            let t = Instant::now();
            let o = applier.lock().expect("잠금").apply(&MacBackend, &SystemClock::default(), &CancelToken::never(), &job);
            let key = |b: &str| keys.iter().find(|(id, _)| id == b).map_or("?".to_string(), |(_, k)| k.clone());
            for e in &o.log {
                let a = e.actual.map_or("-".into(), |r| format!("{} {} {} {}", r.x, r.y, r.w, r.h));
                log(&format!("탭{n} {} {} 목표 {} {} {} {} 실제 {a} {}", e.screen.code(), key(&e.app), e.target.x, e.target.y, e.target.w, e.target.h, e.code.unwrap_or("ok")));
            }
            for w in &o.warnings {
                log(&format!("탭{n} 경고 {} {}", key(w.app()), w.code()));
            }
            log(&format!("탭{n} 끝 {}ms 취소={}", t.elapsed().as_millis(), o.cancelled));
        });
    });
}
