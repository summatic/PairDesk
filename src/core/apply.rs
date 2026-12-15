//! 화면 전환 절차 (설계 6.1, 6.3, R2~R4, R8). 플랫폼 호출은 `WindowBackend`로, 시간은 `Clock`으로 주입한다.

use super::geom::{Rect, Side};
use super::layout::{Fit, TOLERANCE, fit_min_widths, overflows, within_tolerance};
pub use super::requests::CancelToken;
use std::collections::HashMap;
use std::time::Duration;

/// 창이 준비되기를(실행·다시 열기·전체 화면 해제) 확인하는 간격과 두 앱 합친 최대 대기 시간 (R3·R4).
pub const POLL: Duration = Duration::from_millis(250);
pub const WAIT_MAX: Duration = Duration::from_secs(10);

pub enum Found<W> {
    Window(W),
    NoWindow,
    FullScreen(W),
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
    /// 꺼진 앱은 실행하고, 실행 중인데 창이 없는 앱은 새 창을 연다(다시 열기). 앞으로 가져오기는 요청하지 않는다.
    fn launch(&self, app: &str) -> Result<(), BackendError>;
    fn find_window(&self, app: &str) -> Result<Found<Self::W>, BackendError>;
    /// 앱 숨김과 창 최소화를 푼다.
    fn prepare(&self, app: &str, w: &Self::W) -> Result<(), BackendError>;
    /// 전체 화면 해제를 요청한다. 끝났는지는 `find_window`로 확인한다.
    fn exit_full_screen(&self, w: &Self::W) -> Result<(), BackendError>;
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
            Self::NoWindow(_) => "창을 찾지 못함 — 다른 데스크탑에 있을 수 있음",
            Self::FullScreen(_) => "전체 화면을 풀지 못함",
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

        if cancel.is_cancelled() {
            return finish(&pair, &fit, true);
        }

        // 1. 꺼진 앱 실행
        let mut wait: [Wait; 2] = Default::default();
        for (i, app) in apps.iter().enumerate() {
            if !b.is_running(app) {
                match b.launch(app) {
                    Ok(()) => wait[i].launched = true,
                    Err(e) => pair.fail(i, to_warning(&e, app)),
                }
            }
        }

        // 2·3. 두 앱의 창을 함께 기다리며, 준비된 창은 바로 배치한다(합쳐서 최대 10초, R3·R4).
        //      그사이 전체 화면은 풀고, 실행 중인데 창이 없는 앱은 다시 연다(사용자 결정 2026-12-15).
        //      앱 사이와 대기 중에 취소를 확인한다(R8).
        let start = clock.now();
        let mut done = [pair.skipped[0].is_some(), pair.skipped[1].is_some()];
        while done.contains(&false) {
            for (i, app) in apps.iter().enumerate() {
                if done[i] || clock.now().saturating_sub(start) >= WAIT_MAX {
                    continue;
                }
                match wait[i].poll(b, app) {
                    Poll::Waiting => continue,
                    Poll::Ready(w) => match place(b, app, w, slot(&fit, i)) {
                        Ok(p) => pair.placed[i] = Some(p),
                        Err(w) => pair.fail(i, w),
                    },
                    Poll::Skip(w) => pair.fail(i, w),
                }
                done[i] = true;
                if cancel.is_cancelled() {
                    return finish(&pair, &fit, true);
                }
            }
            if !done.contains(&false) || clock.now().saturating_sub(start) >= WAIT_MAX {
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
            if !done[i] {
                pair.fail(i, wait[i].timed_out(app));
            }
        }

        // 4. 칸보다 넓은 창의 최소 너비를 기억하고, 다시 계산해 영역이 바뀐 창만 다시 설정한다(6.1 6단계).
        let mut learned = false;
        for (i, app) in apps.iter().enumerate() {
            // 화면 영역보다 넓은 값은 최소 너비가 아니다(창이 바뀌었거나 전체 화면이 됨) — 기억하지 않는다.
            if let Some(p) = &pair.placed[i]
                && p.actual.w > p.target.w + TOLERANCE
                && p.actual.w <= job.area.w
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

/// 창을 한 번 확인한 결과.
enum Poll<W> {
    /// 일반 창을 찾았다. 바로 배치한다.
    Ready(W),
    /// 실행·다시 열기·전체 화면 해제가 끝나기를 기다린다.
    Waiting,
    /// 이 앱은 건너뛴다.
    Skip(Warning),
}

/// 창이 준비되기를 기다리는 앱 하나의 상태. 실행·다시 열기·전체 화면 해제는 앱마다 한 번만 요청한다.
#[derive(Clone, Default)]
struct Wait {
    /// 꺼져 있어서 실행했다.
    launched: bool,
    /// 실행 중인데 창이 없어서 다시 열었다.
    reopened: bool,
    /// 전체 화면 해제를 요청했다.
    unfull: bool,
    /// 막 실행한 앱에서 마지막으로 난 오류(기다리는 동안 참는다).
    last_err: Option<BackendError>,
}

impl Wait {
    fn poll<B: WindowBackend>(&mut self, b: &B, app: &str) -> Poll<B::W> {
        match b.find_window(app) {
            Ok(Found::Window(w)) => Poll::Ready(w),
            Ok(Found::FullScreen(w)) => {
                if !self.unfull {
                    self.unfull = true;
                    if let Err(e) = b.exit_full_screen(&w) {
                        return Poll::Skip(to_warning(&e, app));
                    }
                }
                Poll::Waiting
            }
            // 해제하는 동안 창이 잠깐 안 잡힐 수 있다. 그때 다시 열면 창이 하나 더 생기므로 기다리기만 한다.
            Ok(Found::NoWindow) if self.launched || self.reopened || self.unfull => Poll::Waiting,
            Ok(Found::NoWindow) => {
                self.reopened = true;
                match b.launch(app) {
                    Ok(()) => Poll::Waiting,
                    // 실행 중인 앱이라 "설치되지 않음"은 맞지 않는다.
                    Err(BackendError::LaunchFailed) => Poll::Skip(Warning::NoWindow(app.into())),
                    Err(e) => Poll::Skip(to_warning(&e, app)),
                }
            }
            // 막 실행한 앱은 손쉬운 사용 요소가 아직 준비되지 않았을 수 있어 계속 기다린다.
            Err(e) if self.launched => {
                self.last_err = Some(e);
                Poll::Waiting
            }
            Err(e) => Poll::Skip(to_warning(&e, app)),
        }
    }

    /// 10초 안에 창이 준비되지 않았을 때의 경고.
    fn timed_out(&self, app: &str) -> Warning {
        if self.unfull {
            Warning::FullScreen(app.into())
        } else if let Some(e) = &self.last_err {
            to_warning(e, app)
        } else if self.launched {
            Warning::NoWindowAfterLaunch(app.into())
        } else {
            Warning::NoWindow(app.into())
        }
    }
}

/// 찾은 창의 숨김·최소화를 풀고, 2 pt 넘게 다르면 목표 영역으로 옮긴다.
fn place<B: WindowBackend>(b: &B, app: &str, w: B::W, target: Rect) -> Result<Placed<B::W>, Warning> {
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
        /// 다른 데스크탑 등: 다시 열어도 창이 잡히지 않는다.
        NoWindow,
        /// 실행 중이지만 창이 닫혀 있다. launch(다시 열기) 뒤 appear_after가 지나면 창이 생긴다.
        Closed,
        /// 전체 화면. exit_full_screen 뒤 unfull_after가 지나면 일반 창이 된다.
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
        /// 전체 화면 해제에 걸리는 시간. None이면 끝내 풀리지 않는다.
        unfull_after: Option<Duration>,
        unfull_at: Option<Duration>,
        /// 해제를 요청한 뒤 끝날 때까지 창이 잠깐 안 잡힌다(NoWindow).
        gap_while_unfull: bool,
        /// Closed 앱을 다시 열었을 때 생기는 창의 상태.
        opens_as: Kind,
        /// `fail`을 이 시각까지만 낸다. None이면 계속.
        fail_until: Option<Duration>,
        /// find_window 한 번에 걸리는 시간(AX 시간 초과 흉내).
        find_cost: Duration,
    }
    impl Default for Sim {
        fn default() -> Self {
            Sim { running: true, installed: true, appear_after: Some(ms(0)), appears_at: ms(0), kind: Kind::Window, frame: OFF, min_w: None, fail: None, unfull_after: Some(ms(400)), unfull_at: None, gap_while_unfull: false, opens_as: Kind::Window, fail_until: None, find_cost: ms(0) }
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
            let s = &self.apps.borrow()[app];
            match &s.fail {
                Some((fm, e)) if *fm == m && s.fail_until.is_none_or(|t| self.clock.now() < t) => Some(e.clone()),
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
            if s.kind == Kind::Closed {
                s.kind = s.opens_as;
            }
            Ok(())
        }
        fn find_window(&self, app: &str) -> Result<Found<String>, BackendError> {
            let err = self.log("find_window", app, None);
            let s = self.apps.borrow()[app].clone();
            self.clock.now.set(self.clock.now() + s.find_cost);
            if let Some(e) = err {
                return Err(e);
            }
            if !s.running || self.clock.now() < s.appears_at {
                return Ok(Found::NoWindow);
            }
            Ok(match s.kind {
                Kind::Window => Found::Window(app.to_string()),
                Kind::NoWindow | Kind::Closed => Found::NoWindow,
                Kind::FullScreen if s.unfull_at.is_some_and(|t| self.clock.now() >= t) => Found::Window(app.to_string()),
                Kind::FullScreen if s.unfull_at.is_some() && s.gap_while_unfull => Found::NoWindow,
                Kind::FullScreen => Found::FullScreen(app.to_string()),
            })
        }
        fn prepare(&self, app: &str, _w: &String) -> Result<(), BackendError> {
            self.log("prepare", app, None).map_or(Ok(()), Err)
        }
        fn exit_full_screen(&self, w: &String) -> Result<(), BackendError> {
            if let Some(e) = self.log("exit_full_screen", w, None) {
                return Err(e);
            }
            let now = self.clock.now();
            let mut apps = self.apps.borrow_mut();
            let s = apps.get_mut(w).unwrap();
            s.unfull_at = s.unfull_after.map(|d| now + d);
            Ok(())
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
            assert_eq!(f.count("find_window", app), 1, "{app}: 찾은 창을 그대로 배치");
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

    #[test] // L2-A4: 다시 열어도 창이 잡히지 않으면(다른 데스크탑) 10초 뒤 그 앱만 건너뛴다
    fn a4_no_window_reopens_once_then_warns_and_skips() {
        let f = Fake::new().with("slack", |s| s.kind = Kind::NoWindow);
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(f.count("launch", "slack"), 1, "다시 열기는 한 번만");
        for m in ["prepare", "set_frame", "raise", "focus"] {
            assert_eq!(f.count(m, "slack"), 0, "{m}");
        }
        assert!(f.clock.now() <= Duration::from_secs(10));
        assert_eq!(o.warnings, [Warning::NoWindow("slack".into())]);
        assert_eq!(o.warnings[0].message(), "창을 찾지 못함 — 다른 데스크탑에 있을 수 있음");
        assert_eq!(f.set_frames("pickle").len(), 1);
    }

    #[test] // 사용자 결정 2026-12-15: 실행 중인데 창이 없는 앱은 다시 열어 새 창을 배치한다
    fn closed_window_is_reopened_then_placed() {
        let f = Fake::new().with("chrome", |s| {
            s.kind = Kind::Closed;
            s.appear_after = Some(ms(266));
        });
        let o = run(&f, &mut Applier::new(), 3);
        assert_eq!(f.count("launch", "chrome"), 1);
        let launch_at = f.calls().iter().position(|c| c.m == "launch").unwrap();
        let set_at = f.calls().iter().position(|c| c.m == "set_frame" && c.app == "chrome").unwrap();
        assert!(launch_at < set_at);
        assert_eq!(f.set_frames("chrome"), [r(3981., 530., 811., 849.)]);
        assert!(f.clock.sleeps.borrow().iter().all(|d| *d == ms(250)));
        assert_eq!(f.count("focus", "muse"), 1);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    }

    #[test] // L2-A5, 사용자 결정 2026-12-15: 전체 화면은 풀고 배치한다
    fn a5_fullscreen_is_exited_then_placed() {
        let f = Fake::new().with("slack", |s| s.kind = Kind::FullScreen);
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(f.count("exit_full_screen", "slack"), 1);
        assert_eq!(f.count("launch", "slack"), 0, "전체 화면 앱은 다시 열지 않는다");
        let set = f.calls().into_iter().find(|c| c.m == "set_frame" && c.app == "slack").expect("slack 배치");
        assert!(set.t >= ms(400), "해제가 끝난 뒤 배치: {:?}", set.t);
        assert_eq!(set.arg, Some(r(3440., 530., 703., 849.)));
        assert_eq!(f.count("focus", "slack"), 1);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    }

    #[test] // 전체 화면이 끝내 풀리지 않으면 10초 안에 그 앱만 건너뛴다
    fn fullscreen_that_never_exits_warns() {
        let f = Fake::new().with("slack", |s| {
            s.kind = Kind::FullScreen;
            s.unfull_after = None;
        });
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(f.count("exit_full_screen", "slack"), 1, "해제 요청은 한 번만");
        assert_eq!(f.count("launch", "slack"), 0);
        for m in ["prepare", "set_frame", "raise", "focus"] {
            assert_eq!(f.count(m, "slack"), 0, "{m}");
        }
        assert!(f.clock.now() <= Duration::from_secs(10));
        assert_eq!(o.warnings, [Warning::FullScreen("slack".into())]);
        assert_eq!(o.warnings[0].message(), "전체 화면을 풀지 못함");
        assert_eq!(f.set_frames("pickle").len(), 1);
    }

    #[test] // 실행한 앱이 전체 화면으로 뜨면 그것도 풀고 배치한다
    fn launched_app_opening_fullscreen_is_exited() {
        let f = Fake::new().with("pickle", |s| {
            s.running = false;
            s.appear_after = Some(ms(500));
            s.kind = Kind::FullScreen;
        });
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!((f.count("launch", "pickle"), f.count("exit_full_screen", "pickle")), (1, 1));
        assert_eq!(f.set_frames("pickle"), [r(4143., 530., 649., 849.)]);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    }

    #[test] // 리뷰 I1: 해제하는 동안 창이 잠깐 안 잡혀도 다시 열지 않는다(창이 늘어나지 않게)
    fn no_reopen_while_exiting_fullscreen() {
        let f = Fake::new().with("chrome", |s| {
            s.kind = Kind::FullScreen;
            s.gap_while_unfull = true;
        });
        let o = run(&f, &mut Applier::new(), 3);
        assert_eq!(f.count("launch", "chrome"), 0);
        assert_eq!(f.set_frames("chrome").len(), 1);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    }

    #[test] // 다시 연 창이 전체 화면으로 뜨면 그것도 푼다
    fn reopened_window_in_fullscreen_is_exited() {
        let f = Fake::new().with("chrome", |s| {
            s.kind = Kind::Closed;
            s.opens_as = Kind::FullScreen;
        });
        let o = run(&f, &mut Applier::new(), 3);
        assert_eq!((f.count("launch", "chrome"), f.count("exit_full_screen", "chrome")), (1, 1));
        assert_eq!(f.set_frames("chrome").len(), 1);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    }

    #[test] // 리뷰 I2·Minor 1: 먼저 준비된 창은 다른 앱을 기다리지 않고 바로 배치한다
    fn ready_window_is_placed_without_waiting_for_partner() {
        let f = Fake::new().with("pickle", |s| {
            s.running = false;
            s.appear_after = Some(ms(8000));
        });
        run(&f, &mut Applier::new(), 1);
        let slack = f.calls().into_iter().find(|c| c.m == "set_frame" && c.app == "slack").unwrap();
        assert_eq!(slack.t, ms(0));
        assert_eq!(f.set_frames("pickle").len(), 1);
    }

    #[test] // 리뷰 I2: 화면 영역보다 넓은 실제 크기는 최소 너비로 기억하지 않는다
    fn wider_than_area_is_not_remembered() {
        let f = Fake::new().with("muse", |s| s.min_w = Some(2000.));
        let mut st = Applier::new();
        run(&f, &mut st, 3);
        f.clear();
        f.apps.borrow_mut().get_mut("muse").unwrap().min_w = None;
        f.apps.borrow_mut().get_mut("muse").unwrap().frame = OFF;
        run(&f, &mut st, 3);
        assert_eq!(f.set_frames("muse"), [r(3440., 530., 541., 849.)]);
    }

    #[test] // 리뷰 I3: 막 실행한 앱이 잠시 응답하지 않아도 기다렸다가 배치한다
    fn launched_app_error_then_recovers() {
        let f = Fake::new().with("pickle", |s| {
            s.running = false;
            s.fail = Some(("find_window", BackendError::NotResponding));
            s.fail_until = Some(ms(600));
        });
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(f.set_frames("pickle").len(), 1);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    }

    #[test] // 리뷰 I3: 응답 없는 앱 호출이 오래 걸려도 대기는 10초(+진행 중 호출 하나) 안에 끝나고 경고는 마지막 오류
    fn slow_not_responding_launched_app_respects_cap() {
        let f = Fake::new().with("pickle", |s| {
            s.running = false;
            s.fail = Some(("find_window", BackendError::NotResponding));
            s.find_cost = ms(1000);
        });
        let o = run(&f, &mut Applier::new(), 1);
        assert!(f.clock.now() <= WAIT_MAX + ms(1000), "{:?}", f.clock.now());
        assert_eq!(o.warnings, [Warning::NotResponding("pickle".into())]);
    }

    #[test] // Minor 3: 실행 중인 앱을 다시 열지 못하면 "설치되지 않음"이 아니라 창을 찾지 못함
    fn reopen_failure_is_no_window() {
        let f = Fake::new().with("chrome", |s| {
            s.kind = Kind::Closed;
            s.installed = false; // 가짜 launch는 이때 LaunchFailed를 낸다
        });
        let o = run(&f, &mut Applier::new(), 3);
        assert_eq!(o.warnings, [Warning::NoWindow("chrome".into())]);
    }

    #[test] // 혼합 시간 초과: 해제 실패와 다른 데스크탑이 함께 10초 안에 끝나고 경고는 앱별로
    fn mixed_timeouts_end_within_10s() {
        let f = Fake::new()
            .with("slack", |s| {
                s.kind = Kind::FullScreen;
                s.unfull_after = None;
            })
            .with("pickle", |s| s.kind = Kind::NoWindow);
        let o = run(&f, &mut Applier::new(), 1);
        assert!(f.clock.now() <= WAIT_MAX);
        assert_eq!(o.warnings, [Warning::FullScreen("slack".into()), Warning::NoWindow("pickle".into())]);
    }

    #[test] // R8: 해제를 기다리는 중 취소되면 배치하지 않고 더 요청하지 않는다
    fn cancel_while_exiting_fullscreen() {
        let f = Fake::new().with("slack", |s| s.kind = Kind::FullScreen).with("pickle", |s| s.kind = Kind::Closed);
        let mail = Rc::new(Mailbox::new());
        mail.submit(job(1));
        let (a, tok) = mail.try_take().unwrap();
        let m2 = mail.clone();
        *f.clock.on_sleep.borrow_mut() = Some(Box::new(move || {
            if m2.is_idle() {
                m2.submit(job(2));
            }
        }));
        let o = Applier::new().apply(&f, f.clock.as_ref(), &tok, &a);
        assert!(o.cancelled);
        assert_eq!(f.count("exit_full_screen", "slack"), 1);
        assert_eq!(f.total("set_frame") + f.total("raise") + f.total("focus"), 0);
        assert_eq!(f.count("launch", "pickle"), 1, "취소 전에 한 번만");
    }

    #[test] // Minor 2: 이미 취소된 요청은 앱을 실행하지 않는다
    fn already_cancelled_does_nothing() {
        let f = Fake::new().with("pickle", |s| s.running = false);
        let mail = Mailbox::new();
        mail.submit(job(1));
        let (a, tok) = mail.try_take().unwrap();
        mail.submit(job(2));
        let o = Applier::new().apply(&f, f.clock.as_ref(), &tok, &a);
        assert!(o.cancelled);
        assert_eq!(f.total("launch"), 0);
    }

    #[test] // 전체 화면 해제 요청이 실패하면 그 앱만 건너뛴다(R4)
    fn exit_full_screen_error_skips_app() {
        let f = Fake::new().with("slack", |s| {
            s.kind = Kind::FullScreen;
            s.fail = Some(("exit_full_screen", BackendError::NotResponding));
        });
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(o.warnings, [Warning::NotResponding("slack".into())]);
        assert_eq!(f.clock.now(), ms(0), "기다리지 않는다");
        for m in ["launch", "prepare", "set_frame", "raise", "focus"] {
            assert_eq!(f.count(m, "slack"), 0, "{m}");
        }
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
