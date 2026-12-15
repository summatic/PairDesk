//! 화면 전환 절차 (설계 6.1, 6.3, R2~R4, R8). 플랫폼 호출은 `WindowBackend`로, 시간은 `Clock`으로 주입한다.

use super::geom::{Rect, Side};
use super::layout::{Fit, TOLERANCE, fit_min_widths, overflows, within_tolerance};
pub use super::requests::CancelToken;
use std::collections::HashMap;
use std::time::Duration;

/// 실행한 앱의 창을 확인하는 간격과 최대 대기 시간 (R3).
pub const POLL: Duration = Duration::from_millis(250);
pub const WAIT_MAX: Duration = Duration::from_secs(10);

pub enum Found<W> {
    Window(W),
    NoWindow,
    FullScreen,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BackendError {
    /// AX 호출 시간 초과 등, 앱이 응답하지 않음.
    NotResponding,
    /// 앱을 실행하지 못함(설치되지 않음).
    LaunchFailed,
    /// 창이나 앱이 사라짐.
    Gone,
}

/// 운영체제별 창 조작. 창 제목과 내용은 다루지 않는다.
pub trait WindowBackend {
    type W: Clone;
    fn is_running(&self, app: &str) -> bool;
    fn launch(&self, app: &str) -> Result<(), BackendError>;
    fn find_window(&self, app: &str) -> Result<Found<Self::W>, BackendError>;
    /// 앱 숨김과 창 최소화를 푼다.
    fn prepare(&self, app: &str, w: &Self::W) -> Result<(), BackendError>;
    fn frame(&self, w: &Self::W) -> Result<Rect, BackendError>;
    /// 영역을 바꾸고 실제로 적용된 영역을 돌려준다.
    fn set_frame(&self, w: &Self::W, r: Rect) -> Result<Rect, BackendError>;
    fn raise(&self, w: &Self::W) -> Result<(), BackendError>;
    fn focus(&self, app: &str, w: &Self::W) -> Result<(), BackendError>;
}

pub trait Clock {
    fn now(&self) -> Duration;
    fn sleep(&self, d: Duration);
}

/// 실제 시계.
pub struct SystemClock(std::time::Instant);

impl Default for SystemClock {
    fn default() -> Self {
        SystemClock(std::time::Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// 전환 중 생긴 경고. 값은 앱 식별자.
#[derive(Clone, Debug, PartialEq)]
pub enum Warning {
    NotInstalled(String),
    NoWindowAfterLaunch(String),
    NoWindow(String),
    FullScreen(String),
    NotResponding(String),
    Overflow(String),
}

impl Warning {
    pub fn app(&self) -> &str {
        match self {
            Self::NotInstalled(a)
            | Self::NoWindowAfterLaunch(a)
            | Self::NoWindow(a)
            | Self::FullScreen(a)
            | Self::NotResponding(a)
            | Self::Overflow(a) => a,
        }
    }

    /// 메뉴에 보이는 문구 (설계 4절, 6.1, R3, R4).
    pub fn message(&self) -> &'static str {
        match self {
            Self::NotInstalled(_) => "설치되지 않음",
            Self::NoWindowAfterLaunch(_) => "실행 후 10초 안에 창이 나타나지 않음",
            Self::NoWindow(_) => "창을 찾지 못함 — 다른 데스크탑이나 전체 화면에 있을 수 있음",
            Self::FullScreen(_) => "전체 화면이라 옮기지 않음",
            Self::NotResponding(_) => "응답 없음",
            Self::Overflow(_) => "칸보다 넓음(최소 너비) — 짝 창을 줄여 맞춤",
        }
    }

    /// 로그용 짧은 코드 (R1).
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotInstalled(_) => "not_installed",
            Self::NoWindowAfterLaunch(_) => "no_window_after_launch",
            Self::NoWindow(_) => "no_window",
            Self::FullScreen(_) => "full_screen",
            Self::NotResponding(_) => "not_responding",
            Self::Overflow(_) => "overflow",
        }
    }
}

/// 작업 스레드에 넘기는 전환 요청. `left`·`right`는 backend가 알아보는 앱 식별자(macOS는 번들 ID).
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub preset_index: usize,
    pub left: String,
    pub right: String,
    pub split: f64,
    pub focus: Side,
    pub area: Rect,
}

/// 앱 하나의 처리 기록 (R1). 창 제목은 담지 않는다.
#[derive(Clone, Debug, PartialEq)]
pub struct LogEntry {
    pub app: String,
    pub target: Rect,
    pub actual: Option<Rect>,
    pub code: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub preset_index: usize,
    pub cancelled: bool,
    pub warnings: Vec<Warning>,
    pub log: Vec<LogEntry>,
}

struct Placed<W> {
    w: W,
    target: Rect,
    actual: Rect,
}

/// 한 번의 전환 동안의 앱 두 개(0 = 왼쪽, 1 = 오른쪽) 상태.
struct Pair<W> {
    placed: [Option<Placed<W>>; 2],
    skipped: [Option<Warning>; 2],
}

impl<W> Pair<W> {
    fn fail(&mut self, i: usize, w: Warning) {
        self.placed[i] = None;
        self.skipped[i] = Some(w);
    }
}

/// 전환을 실행한다. 앱별로 알아낸 최소 너비를 메모리에 기억한다(파일에 쓰지 않음, 6.3).
#[derive(Default)]
pub struct Applier {
    min_widths: HashMap<String, f64>,
}

fn to_warning(e: &BackendError, app: &str) -> Warning {
    match e {
        BackendError::NotResponding => Warning::NotResponding(app.into()),
        BackendError::LaunchFailed => Warning::NotInstalled(app.into()),
        BackendError::Gone => Warning::NoWindow(app.into()),
    }
}

fn slot(fit: &Fit, i: usize) -> Rect {
    if i == 0 { fit.left } else { fit.right }
}

impl Applier {
    pub fn new() -> Self {
        Self::default()
    }

    fn fit(&self, job: &Job) -> Fit {
        fit_min_widths(job.area, job.split, self.min_widths.get(&job.left).copied(), self.min_widths.get(&job.right).copied())
    }

    pub fn apply<B: WindowBackend>(&mut self, b: &B, clock: &dyn Clock, cancel: &CancelToken, job: &Job) -> Outcome {
        let apps = [job.left.as_str(), job.right.as_str()];
        let mut fit = self.fit(job);
        let mut pair: Pair<B::W> = Pair { placed: [None, None], skipped: [None, None] };
        let finish = |pair: &Pair<B::W>, fit: &Fit, cancelled: bool| Outcome {
            preset_index: job.preset_index,
            cancelled,
            warnings: if cancelled { vec![] } else { warnings(&apps, fit, pair) },
            log: log_entries(&apps, fit, pair),
        };

        // 1. 꺼진 앱 실행
        let mut waiting = [false; 2];
        for (i, app) in apps.iter().enumerate() {
            if !b.is_running(app) {
                match b.launch(app) {
                    Ok(()) => waiting[i] = true,
                    Err(e) => pair.fail(i, to_warning(&e, app)),
                }
            }
        }

        // 2. 실행한 앱의 창이 생길 때까지 함께 기다린다(합쳐서 최대 10초, R3·R4). 대기 중에 취소를 확인한다(R8).
        if waiting.contains(&true) {
            let start = clock.now();
            loop {
                for (i, app) in apps.iter().enumerate() {
                    if waiting[i] && matches!(b.find_window(app), Ok(Found::Window(_) | Found::FullScreen)) {
                        waiting[i] = false;
                    }
                }
                if !waiting.contains(&true) || clock.now().saturating_sub(start) >= WAIT_MAX {
                    break;
                }
                if cancel.is_cancelled() {
                    return finish(&pair, &fit, true);
                }
                clock.sleep(POLL);
                if cancel.is_cancelled() {
                    return finish(&pair, &fit, true);
                }
            }
            for (i, app) in apps.iter().enumerate() {
                if waiting[i] {
                    pair.fail(i, Warning::NoWindowAfterLaunch(app.to_string()));
                }
            }
        }

        // 3. 앱 하나씩 찾아서 배치. 앱 사이에서 취소를 확인한다(R8).
        for (i, app) in apps.iter().enumerate() {
            if pair.skipped[i].is_none() {
                match place(b, app, slot(&fit, i)) {
                    Ok(p) => pair.placed[i] = Some(p),
                    Err(w) => pair.fail(i, w),
                }
            }
            if cancel.is_cancelled() {
                return finish(&pair, &fit, true);
            }
        }

        // 4. 칸보다 넓은 창의 최소 너비를 기억하고, 다시 계산해 영역이 바뀐 창만 다시 설정한다(6.1 6단계).
        let mut learned = false;
        for (i, app) in apps.iter().enumerate() {
            if let Some(p) = &pair.placed[i]
                && p.actual.w > p.target.w + TOLERANCE
            {
                self.min_widths.insert(app.to_string(), p.actual.w);
                learned = true;
            }
        }
        if learned {
            fit = self.fit(job);
            for (i, app) in apps.iter().enumerate() {
                let target = slot(&fit, i);
                let Some(p) = pair.placed[i].as_mut() else { continue };
                p.target = target;
                if within_tolerance(p.actual, target) {
                    continue;
                }
                match b.set_frame(&p.w, target) {
                    Ok(actual) => p.actual = actual,
                    Err(e) => pair.fail(i, to_warning(&e, app)),
                }
            }
            if cancel.is_cancelled() {
                return finish(&pair, &fit, true);
            }
        }

        // 5. 포커스가 아닌 창 → 포커스 창 순서로 앞으로 가져오고 포커스 앱을 활성화한다(5.3; 겹치면 포커스 창이 위, 6.3).
        let focus = match job.focus {
            Side::Left => 0,
            Side::Right => 1,
        };
        for i in [1 - focus, focus] {
            if let Some(Err(e)) = pair.placed[i].as_ref().map(|p| b.raise(&p.w)) {
                pair.fail(i, to_warning(&e, apps[i]));
            }
        }
        if let Some(Err(e)) = pair.placed[focus].as_ref().map(|p| b.focus(apps[focus], &p.w)) {
            pair.fail(focus, to_warning(&e, apps[focus]));
        }

        finish(&pair, &fit, false)
    }
}

/// 창 하나를 찾아 숨김·최소화를 풀고, 2 pt 넘게 다르면 목표 영역으로 옮긴다.
fn place<B: WindowBackend>(b: &B, app: &str, target: Rect) -> Result<Placed<B::W>, Warning> {
    let w = match b.find_window(app).map_err(|e| to_warning(&e, app))? {
        Found::Window(w) => w,
        Found::NoWindow => return Err(Warning::NoWindow(app.into())),
        Found::FullScreen => return Err(Warning::FullScreen(app.into())),
    };
    b.prepare(app, &w).map_err(|e| to_warning(&e, app))?;
    let current = b.frame(&w).map_err(|e| to_warning(&e, app))?;
    let actual = if within_tolerance(current, target) {
        current
    } else {
        b.set_frame(&w, target).map_err(|e| to_warning(&e, app))?
    };
    Ok(Placed { w, target, actual })
}

/// 넘친 창이 있으면 최소 너비 경고, 실패한 앱은 그 경고.
fn overflowed<W>(fit: &Fit, pair: &Pair<W>, i: usize) -> bool {
    let flag = if i == 0 { fit.left_overflow } else { fit.right_overflow };
    pair.placed[i].as_ref().is_some_and(|p| flag || overflows(p.target, p.actual))
}

fn warnings<W>(apps: &[&str; 2], fit: &Fit, pair: &Pair<W>) -> Vec<Warning> {
    let mut out: Vec<Warning> = pair.skipped.iter().flatten().cloned().collect();
    for (i, app) in apps.iter().enumerate() {
        if overflowed(fit, pair, i) {
            out.push(Warning::Overflow(app.to_string()));
        }
    }
    out
}

fn log_entries<W>(apps: &[&str; 2], fit: &Fit, pair: &Pair<W>) -> Vec<LogEntry> {
    (0..2)
        .map(|i| {
            let code = match &pair.skipped[i] {
                Some(w) => Some(w.code()),
                None if overflowed(fit, pair, i) => Some("overflow"),
                None => None,
            };
            let target = pair.placed[i].as_ref().map_or(slot(fit, i), |p| p.target);
            LogEntry { app: apps[i].to_string(), target, actual: pair.placed[i].as_ref().map(|p| p.actual), code }
        })
        .collect()
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::requests::Mailbox;
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::time::Duration;

    const A: Rect = Rect { x: 3440., y: 530., w: 1352., h: 849. };
    const OFF: Rect = Rect { x: 0., y: 0., w: 500., h: 500. };
    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    // ---- 가짜 시계 ----
    #[derive(Default)]
    struct FakeClock {
        now: Cell<Duration>,
        sleeps: RefCell<Vec<Duration>>,
        on_sleep: RefCell<Option<Box<dyn FnMut()>>>,
    }
    impl Clock for FakeClock {
        fn now(&self) -> Duration {
            self.now.get()
        }
        fn sleep(&self, d: Duration) {
            self.sleeps.borrow_mut().push(d);
            self.now.set(self.now.get() + d);
            if let Some(f) = self.on_sleep.borrow_mut().as_mut() {
                f();
            }
        }
    }

    // ---- 가짜 backend ----
    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Window,
        NoWindow,
        FullScreen,
    }
    #[derive(Clone)]
    struct Sim {
        running: bool,
        installed: bool,
        /// 실행 뒤 창이 생기기까지 걸리는 시간. None이면 끝내 생기지 않는다.
        appear_after: Option<Duration>,
        appears_at: Duration,
        kind: Kind,
        frame: Rect,
        min_w: Option<f64>,
        fail: Option<(&'static str, BackendError)>,
    }
    impl Default for Sim {
        fn default() -> Self {
            Sim { running: true, installed: true, appear_after: Some(ms(0)), appears_at: ms(0), kind: Kind::Window, frame: OFF, min_w: None, fail: None }
        }
    }
    #[derive(Clone, Debug, PartialEq)]
    struct Call {
        m: &'static str,
        app: String,
        arg: Option<Rect>,
        t: Duration,
    }
    type SetFrameHook = Box<dyn FnMut(&str)>;
    struct Fake {
        clock: Rc<FakeClock>,
        apps: RefCell<HashMap<String, Sim>>,
        calls: RefCell<Vec<Call>>,
        on_set_frame: RefCell<Option<SetFrameHook>>,
    }
    impl Fake {
        fn new() -> Self {
            let apps = ["slack", "pickle", "muse", "chrome"].iter().map(|a| (a.to_string(), Sim::default())).collect();
            Fake { clock: Rc::new(FakeClock::default()), apps: RefCell::new(apps), calls: RefCell::new(vec![]), on_set_frame: RefCell::new(None) }
        }
        fn with(self, app: &str, f: impl FnOnce(&mut Sim)) -> Self {
            f(self.apps.borrow_mut().get_mut(app).unwrap());
            self
        }
        fn log(&self, m: &'static str, app: &str, arg: Option<Rect>) -> Option<BackendError> {
            self.calls.borrow_mut().push(Call { m, app: app.into(), arg, t: self.clock.now() });
            match &self.apps.borrow()[app].fail {
                Some((fm, e)) if *fm == m => Some(e.clone()),
                _ => None,
            }
        }
        fn calls(&self) -> Vec<Call> {
            self.calls.borrow().clone()
        }
        fn count(&self, m: &str, app: &str) -> usize {
            self.calls.borrow().iter().filter(|c| c.m == m && c.app == app).count()
        }
        fn set_frames(&self, app: &str) -> Vec<Rect> {
            self.calls.borrow().iter().filter(|c| c.m == "set_frame" && c.app == app).map(|c| c.arg.unwrap()).collect()
        }
        fn total(&self, m: &str) -> usize {
            self.calls.borrow().iter().filter(|c| c.m == m).count()
        }
        fn clear(&self) {
            self.calls.borrow_mut().clear();
        }
    }
    impl WindowBackend for Fake {
        type W = String;
        fn is_running(&self, app: &str) -> bool {
            self.log("is_running", app, None);
            self.apps.borrow()[app].running
        }
        fn launch(&self, app: &str) -> Result<(), BackendError> {
            self.log("launch", app, None);
            let now = self.clock.now();
            let mut apps = self.apps.borrow_mut();
            let s = apps.get_mut(app).unwrap();
            if !s.installed {
                return Err(BackendError::LaunchFailed);
            }
            s.running = true;
            s.appears_at = s.appear_after.map_or(Duration::MAX, |d| now + d);
            Ok(())
        }
        fn find_window(&self, app: &str) -> Result<Found<String>, BackendError> {
            if let Some(e) = self.log("find_window", app, None) {
                return Err(e);
            }
            let s = self.apps.borrow()[app].clone();
            if !s.running || self.clock.now() < s.appears_at {
                return Ok(Found::NoWindow);
            }
            Ok(match s.kind {
                Kind::Window => Found::Window(app.to_string()),
                Kind::NoWindow => Found::NoWindow,
                Kind::FullScreen => Found::FullScreen,
            })
        }
        fn prepare(&self, app: &str, _w: &String) -> Result<(), BackendError> {
            self.log("prepare", app, None).map_or(Ok(()), Err)
        }
        fn frame(&self, w: &String) -> Result<Rect, BackendError> {
            if let Some(e) = self.log("frame", w, None) {
                return Err(e);
            }
            Ok(self.apps.borrow()[w].frame)
        }
        fn set_frame(&self, w: &String, target: Rect) -> Result<Rect, BackendError> {
            let err = self.log("set_frame", w, Some(target));
            if let Some(f) = self.on_set_frame.borrow_mut().as_mut() {
                f(w);
            }
            if let Some(e) = err {
                return Err(e);
            }
            let mut apps = self.apps.borrow_mut();
            let s = apps.get_mut(w).unwrap();
            let actual = Rect { w: target.w.max(s.min_w.unwrap_or(0.)), ..target };
            s.frame = actual;
            Ok(actual)
        }
        fn raise(&self, w: &String) -> Result<(), BackendError> {
            self.log("raise", w, None).map_or(Ok(()), Err)
        }
        fn focus(&self, app: &str, _w: &String) -> Result<(), BackendError> {
            self.log("focus", app, None).map_or(Ok(()), Err)
        }
    }

    fn job(preset: usize) -> Job {
        let (left, right, split) = match preset {
            1 => ("slack", "pickle", 0.52),
            2 => ("muse", "pickle", 0.5),
            3 => ("muse", "chrome", 0.4),
            _ => unreachable!(),
        };
        Job { preset_index: preset - 1, left: left.into(), right: right.into(), split, focus: Side::Left, area: A }
    }

    fn run(f: &Fake, st: &mut Applier, preset: usize) -> Outcome {
        st.apply(f, f.clock.as_ref(), &CancelToken::never(), &job(preset))
    }

    fn methods_for(f: &Fake, app: &str) -> Vec<&'static str> {
        f.calls().iter().filter(|c| c.app == app).map(|c| c.m).collect()
    }

    #[test] // L2-A1
    fn a1_places_both_windows_half() {
        let f = Fake::new();
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(f.set_frames("slack"), [r(3440., 530., 703., 849.)]);
        assert_eq!(f.set_frames("pickle"), [r(4143., 530., 649., 849.)]);
        for app in ["slack", "pickle"] {
            let m = methods_for(&f, app);
            let p = m.iter().position(|x| *x == "prepare").unwrap();
            let s = m.iter().position(|x| *x == "set_frame").unwrap();
            assert!(p < s && f.count("prepare", app) == 1, "{app}: {m:?}");
        }
        assert!(o.warnings.is_empty() && !o.cancelled);
    }

    #[test] // L2-A2
    fn a2_launches_and_polls_every_250ms() {
        let f = Fake::new().with("pickle", |s| {
            s.running = false;
            s.appear_after = Some(ms(750));
        });
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(f.count("launch", "pickle"), 1);
        let ts: Vec<_> = f.calls().iter().filter(|c| c.app == "pickle" && c.m == "find_window").map(|c| c.t).collect();
        assert_eq!(&ts[..4], [ms(0), ms(250), ms(500), ms(750)]);
        assert!(f.clock.sleeps.borrow().iter().all(|d| *d == ms(250)));
        assert_eq!(f.set_frames("pickle"), [r(4143., 530., 649., 849.)]);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    }

    #[test] // L2-A3
    fn a3_gives_up_after_10s() {
        let started = std::time::Instant::now();
        let f = Fake::new().with("pickle", |s| {
            s.running = false;
            s.appear_after = None;
        });
        let o = run(&f, &mut Applier::new(), 1);
        assert!(f.clock.now() <= Duration::from_secs(10));
        assert!(f.count("find_window", "pickle") <= 41);
        for m in ["set_frame", "raise", "focus"] {
            assert_eq!(f.count(m, "pickle"), 0, "{m}");
        }
        assert_eq!(o.warnings, [Warning::NoWindowAfterLaunch("pickle".into())]);
        assert_eq!(o.warnings[0].message(), "실행 후 10초 안에 창이 나타나지 않음");
        assert_eq!(f.set_frames("slack").len(), 1);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test] // L2-A4
    fn a4_no_window_warns_and_skips() {
        let f = Fake::new().with("slack", |s| s.kind = Kind::NoWindow);
        let o = run(&f, &mut Applier::new(), 1);
        for m in ["prepare", "set_frame", "raise", "focus"] {
            assert_eq!(f.count(m, "slack"), 0, "{m}");
        }
        assert_eq!(o.warnings, [Warning::NoWindow("slack".into())]);
        assert_eq!(o.warnings[0].message(), "창을 찾지 못함 — 다른 데스크탑이나 전체 화면에 있을 수 있음");
        assert_eq!(f.set_frames("pickle").len(), 1);
    }

    #[test] // L2-A5
    fn a5_fullscreen_untouched() {
        let f = Fake::new().with("slack", |s| s.kind = Kind::FullScreen);
        let o = run(&f, &mut Applier::new(), 1);
        for m in ["prepare", "set_frame", "raise", "focus"] {
            assert_eq!(f.count(m, "slack"), 0, "{m}");
        }
        assert_eq!(o.warnings, [Warning::FullScreen("slack".into())]);
        assert_eq!(f.set_frames("pickle").len(), 1);
    }

    #[test] // L2-A6, R2
    fn a6_within_2pt_skips_set_frame_but_raises() {
        let f = Fake::new()
            .with("slack", |s| s.frame = r(3442., 532., 705., 847.))
            .with("pickle", |s| s.frame = r(4141., 528., 647., 851.));
        run(&f, &mut Applier::new(), 1);
        assert_eq!(f.total("set_frame"), 0);
        assert_eq!(f.total("raise"), 2);
        assert_eq!(f.count("focus", "slack"), 1);
    }

    #[test] // L2-A7, R2
    fn a7_3pt_moves_only_that_window() {
        let f = Fake::new()
            .with("slack", |s| s.frame = r(3443., 530., 703., 849.))
            .with("pickle", |s| s.frame = r(4143., 530., 649., 849.));
        run(&f, &mut Applier::new(), 1);
        assert_eq!(f.set_frames("slack").len(), 1);
        assert_eq!(f.set_frames("pickle").len(), 0);
    }

    #[test] // L2-A8
    fn a8_overflow_remembers_and_second_apply_is_still() {
        let f = Fake::new().with("muse", |s| s.min_w = Some(700.));
        let mut st = Applier::new();
        let o = run(&f, &mut st, 3);
        assert_eq!(f.set_frames("muse").len(), 1);
        assert_eq!(f.set_frames("chrome").last(), Some(&r(4140., 530., 652., 849.)));
        assert!(o.warnings.contains(&Warning::Overflow("muse".into())));
        assert_eq!(o.warnings[0].message(), "칸보다 넓음(최소 너비) — 짝 창을 줄여 맞춤");
        f.clear();
        run(&f, &mut st, 3);
        assert_eq!(f.total("set_frame"), 0);
    }

    #[test] // L2-A20
    fn a20_right_overflow_moves_left_and_shrinks_partner() {
        let f = Fake::new().with("pickle", |s| s.min_w = Some(900.));
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(f.set_frames("pickle").last(), Some(&r(3892., 530., 900., 849.)));
        assert_eq!(f.set_frames("slack").last(), Some(&r(3440., 530., 452., 849.)));
        assert!(o.warnings.contains(&Warning::Overflow("pickle".into())));
    }

    #[test] // L2-A9
    fn a9_remembered_min_width_used_from_first_target() {
        let f = Fake::new().with("muse", |s| s.min_w = Some(700.));
        let mut st = Applier::new();
        run(&f, &mut st, 3);
        f.clear();
        for app in ["muse", "pickle"] {
            f.apps.borrow_mut().get_mut(app).unwrap().frame = OFF; // 두 창 모두 목표와 다른 자리
        }
        run(&f, &mut st, 2);
        assert_eq!(f.set_frames("muse"), [r(3440., 530., 700., 849.)]);
        assert_eq!(f.set_frames("pickle"), [r(4140., 530., 652., 849.)]);
    }

    #[test] // L2-A10
    fn a10_fresh_state_has_no_memory() {
        let f = Fake::new().with("muse", |s| s.min_w = Some(700.));
        run(&f, &mut Applier::new(), 3);
        f.clear();
        f.apps.borrow_mut().get_mut("muse").unwrap().frame = OFF;
        run(&f, &mut Applier::new(), 3);
        assert_eq!(f.set_frames("muse")[0].w, 541.);
    }

    #[test] // L2-A11, 6.3 겹치면 포커스 창이 위
    fn a11_raise_non_focus_then_focus_then_activate() {
        let f = Fake::new();
        run(&f, &mut Applier::new(), 3);
        let c = f.calls();
        let last: Vec<_> = c[c.len() - 3..].iter().map(|c| (c.m, c.app.as_str())).collect();
        assert_eq!(last, [("raise", "chrome"), ("raise", "muse"), ("focus", "muse")]);
    }

    #[test] // L2-A12
    fn a12_focus_app_missing_means_no_focus() {
        let f = Fake::new().with("muse", |s| s.kind = Kind::NoWindow);
        run(&f, &mut Applier::new(), 3);
        assert_eq!(f.count("raise", "chrome"), 1);
        assert_eq!(f.total("focus"), 0);
    }

    #[test] // L2-A13, D8
    fn a13_other_apps_never_touched() {
        let f = Fake::new();
        run(&f, &mut Applier::new(), 1);
        assert!(f.calls().iter().all(|c| c.app == "slack" || c.app == "pickle"));
    }

    #[test] // L2-A14, R4
    fn a14_not_responding_skips_only_that_app() {
        for m in ["find_window", "set_frame"] {
            let f = Fake::new().with("slack", |s| s.fail = Some((m, BackendError::NotResponding)));
            let o = run(&f, &mut Applier::new(), 1);
            assert_eq!(o.warnings, [Warning::NotResponding("slack".into())], "{m}");
            assert_eq!(o.warnings[0].message(), "응답 없음");
            assert_eq!(f.count("raise", "slack") + f.count("focus", "slack"), 0, "{m}");
            assert_eq!(f.set_frames("pickle").len(), 1);
            assert_eq!(f.count("raise", "pickle"), 1);
        }
    }

    #[test] // Review Focus 1: 전환 도중 앱 종료
    fn app_quits_mid_apply() {
        let f = Fake::new().with("slack", |s| s.fail = Some(("set_frame", BackendError::Gone)));
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(o.warnings, [Warning::NoWindow("slack".into())]);
        assert_eq!(f.count("raise", "slack"), 0);
        assert_eq!(f.set_frames("pickle").len(), 1);
    }

    #[test] // L2-A17, R4
    fn a17_launch_failed_is_not_installed() {
        let f = Fake::new().with("pickle", |s| {
            s.running = false;
            s.installed = false;
        });
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(o.warnings, [Warning::NotInstalled("pickle".into())]);
        assert_eq!(o.warnings[0].message(), "설치되지 않음");
        for m in ["find_window", "set_frame", "raise"] {
            assert_eq!(f.count(m, "pickle"), 0, "{m}");
        }
        assert_eq!(f.clock.now(), ms(0));
        assert_eq!(f.set_frames("slack").len(), 1);
    }

    #[test] // L2-A18, R4
    fn a18_both_never_appear_total_within_10s() {
        let f = Fake::new()
            .with("slack", |s| {
                s.running = false;
                s.appear_after = None;
            })
            .with("pickle", |s| {
                s.running = false;
                s.appear_after = None;
            });
        let o = run(&f, &mut Applier::new(), 1);
        assert!(f.clock.now() <= Duration::from_secs(10));
        assert_eq!(o.warnings, [Warning::NoWindowAfterLaunch("slack".into()), Warning::NoWindowAfterLaunch("pickle".into())]);
    }

    #[test] // L2-A15, R8, Review Focus 2
    fn a15_cancel_during_wait_and_only_latest_runs() {
        let f = Fake::new().with("pickle", |s| {
            s.running = false;
            s.appear_after = Some(ms(2000));
        });
        let mail = Rc::new(Mailbox::new());
        mail.submit(job(1));
        let (a, tok_a) = mail.try_take().unwrap();
        let m2 = mail.clone();
        *f.clock.on_sleep.borrow_mut() = Some(Box::new(move || {
            if m2.is_idle() {
                m2.submit(job(2));
                m2.submit(job(3));
            }
        }));
        let mut st = Applier::new();
        let oa = st.apply(&f, f.clock.as_ref(), &tok_a, &a);
        assert!(oa.cancelled);
        assert!(f.clock.now() <= ms(250));
        assert_eq!(f.set_frames("pickle").len(), 0);
        *f.clock.on_sleep.borrow_mut() = None;
        let (c, tok_c) = mail.try_take().unwrap();
        assert_eq!(c.preset_index, 2, "B는 C로 바뀌어 시작되지 않는다");
        assert!(mail.try_take().is_none());
        let oc = st.apply(&f, f.clock.as_ref(), &tok_c, &c);
        assert!(!oc.cancelled && oc.preset_index == 2);
        assert_eq!(f.set_frames("muse").len(), 1);
        assert_eq!(f.set_frames("chrome").len(), 1);
    }

    #[test] // L2-A19, R8
    fn a19_inflight_call_finishes_then_cancels_between_apps() {
        let f = Fake::new();
        let mail = Rc::new(Mailbox::new());
        mail.submit(job(1));
        let (a, tok_a) = mail.try_take().unwrap();
        let m2 = mail.clone();
        *f.on_set_frame.borrow_mut() = Some(Box::new(move |app| {
            if app == "slack" && m2.is_idle() {
                m2.submit(job(3));
            }
        }));
        let mut st = Applier::new();
        let oa = st.apply(&f, f.clock.as_ref(), &tok_a, &a);
        assert!(oa.cancelled);
        assert_eq!(f.set_frames("slack").len(), 1);
        for m in ["find_window", "prepare", "set_frame", "raise", "focus"] {
            assert_eq!(f.count(m, "pickle"), 0, "{m}");
        }
        assert_eq!(f.total("raise") + f.total("focus"), 0);
        *f.on_set_frame.borrow_mut() = None;
        let (c, tok_c) = mail.try_take().unwrap();
        let oc = st.apply(&f, f.clock.as_ref(), &tok_c, &c);
        assert!(!oc.cancelled);
        assert_eq!(f.count("focus", "muse"), 1);
    }

    #[test] // L2-A16
    fn a16_outcome_has_preset_and_warnings() {
        let o = run(&Fake::new(), &mut Applier::new(), 2);
        assert_eq!((o.preset_index, o.warnings.len()), (1, 0));
        let o = run(&Fake::new().with("muse", |s| s.kind = Kind::NoWindow), &mut Applier::new(), 2);
        assert_eq!((o.preset_index, o.warnings.len()), (1, 1));
    }

    #[test] // R1: 로그는 앱 키·영역·코드만
    fn log_has_targets_actuals_and_codes() {
        let f = Fake::new().with("pickle", |s| s.kind = Kind::NoWindow);
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(o.log.len(), 2);
        assert_eq!((o.log[0].app.as_str(), o.log[0].target, o.log[0].actual, o.log[0].code), ("slack", r(3440., 530., 703., 849.), Some(r(3440., 530., 703., 849.)), None));
        assert_eq!((o.log[1].app.as_str(), o.log[1].actual, o.log[1].code), ("pickle", None, Some("no_window")));
    }
}
