//! 화면 전환 절차 (4판 설계 4.5, 3판 6.1·6.3, R2~R4, R8). 플랫폼 호출은 `WindowBackend`로, 시간은 `Clock`으로 주입한다.

use super::geom::Rect;
use super::config::Tab;
use super::layout::{ScreenInfo, TOLERANCE, pick_screens, usable_area, within_tolerance};
pub use super::requests::CancelToken;
use super::tree::{self, MinSize, Node, Slot};
use std::collections::HashMap;
use std::time::Duration;

/// 창이 준비되기를(실행·다시 열기·전체 화면 해제) 확인하는 간격과 모든 앱 합친 최대 대기 시간 (R3·R4).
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
    /// 활성화 없이 이 창을 다른 앱 창들보다 위로 올린다(4판 4.5, 실험 Q-T1 결과에 따라 구현이 달라진다).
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
    /// 최소 너비 때문에 칸을 넘음.
    Overflow(String),
    /// 최소 높이 때문에 칸을 넘음.
    OverflowHeight(String),
    /// 외장 모니터가 없어 외장 트리를 건너뜀. 값은 탭 이름(4판 3.4).
    NoExternal(String),
}

impl Warning {
    pub fn app(&self) -> &str {
        match self {
            Self::NotInstalled(a)
            | Self::NoWindowAfterLaunch(a)
            | Self::NoWindow(a)
            | Self::FullScreen(a)
            | Self::NotResponding(a)
            | Self::Overflow(a)
            | Self::OverflowHeight(a)
            | Self::NoExternal(a) => a,
        }
    }

    /// 메뉴에 보이는 문구 (3판 4절·6.1, 4판 3.4).
    pub fn message(&self) -> &'static str {
        match self {
            Self::NotInstalled(_) => "설치되지 않음",
            Self::NoWindowAfterLaunch(_) => "실행 후 10초 안에 창이 나타나지 않음",
            Self::NoWindow(_) => "창을 찾지 못함 — 다른 데스크탑에 있을 수 있음",
            Self::FullScreen(_) => "전체 화면을 풀지 못함",
            Self::NotResponding(_) => "응답 없음",
            Self::Overflow(_) => "칸보다 넓음(최소 너비) — 짝 창을 줄여 맞춤",
            Self::OverflowHeight(_) => "칸보다 높음(최소 높이) — 겹쳐 맞춤",
            Self::NoExternal(_) => "외장 모니터 없음",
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
            Self::OverflowHeight(_) => "overflow_height",
            Self::NoExternal(_) => "no_external",
        }
    }
}

/// 트리를 놓을 화면.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Screen {
    Builtin,
    External,
}

impl Screen {
    /// 로그용 이름 (4판 4.5 로그).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Builtin => "builtin",
            Self::External => "external",
        }
    }
}

/// 화면 하나와 거기 놓을 트리. 트리의 앱은 backend가 알아보는 식별자(macOS는 번들 ID).
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenJob {
    pub screen: Screen,
    /// 그 화면의 사용 영역(AX 좌표).
    pub area: Rect,
    pub root: Node,
}

/// 작업 스레드에 넘기는 전환 요청.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub tab_index: usize,
    pub screens: Vec<ScreenJob>,
    pub padding: f64,
    /// 앞으로 가져오기 순서(`tree::raise_order`). 마지막이 포커스.
    pub raise_order: Vec<String>,
    pub focus: String,
    /// 외장 모니터가 없어 외장 트리를 건너뛰었으면 그 탭 이름(경고로 알린다).
    pub skipped_external: Option<String>,
}

/// 탭의 트리들을 놓을 화면을 골라 화면별 요청으로 만든다(4판 4.1). `id`는 앱 이름 → backend 식별자.
/// 외장 트리를 놓을 화면이 없으면 그 트리는 빼고(실행·이동하지 않음) 두 번째 값이 참.
pub fn screens_for_tab(tab: &Tab, screens: &[ScreenInfo], id: &dyn Fn(&str) -> String) -> (Vec<ScreenJob>, bool) {
    let (builtin, external) = pick_screens(screens, tab.builtin.is_some());
    let mut out = Vec::new();
    if let (Some(root), Some(i)) = (&tab.builtin, builtin) {
        out.push(ScreenJob { screen: Screen::Builtin, area: usable_area(screens, i), root: root.map_apps(id) });
    }
    let mut skipped = false;
    if let Some(root) = &tab.external {
        match external {
            Some(i) => out.push(ScreenJob { screen: Screen::External, area: usable_area(screens, i), root: root.map_apps(id) }),
            None => skipped = true,
        }
    }
    (out, skipped)
}

/// 앱 하나의 처리 기록 (R1). 창 제목은 담지 않는다.
#[derive(Clone, Debug, PartialEq)]
pub struct LogEntry {
    pub screen: Screen,
    pub app: String,
    pub target: Rect,
    pub actual: Option<Rect>,
    pub code: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub tab_index: usize,
    pub cancelled: bool,
    pub warnings: Vec<Warning>,
    pub log: Vec<LogEntry>,
}

struct Placed<W> {
    w: W,
    target: Rect,
    actual: Rect,
}

/// 칸 하나: 어느 화면(그 화면 사용 영역)의 어느 칸인지.
struct Item {
    screen: Screen,
    area: Rect,
    slot: Slot,
}

/// 한 번의 전환 동안의 앱들(트리 순서) 상태.
struct Run<W> {
    items: Vec<Item>,
    placed: Vec<Option<Placed<W>>>,
    skipped: Vec<Option<Warning>>,
}

impl<W> Run<W> {
    fn fail(&mut self, i: usize, w: Warning) {
        self.placed[i] = None;
        self.skipped[i] = Some(w);
    }

    fn outcome(&self, job: &Job, cancelled: bool) -> Outcome {
        let overflow = |i: usize| -> Vec<Warning> {
            let Some(p) = &self.placed[i] else { return vec![] };
            let s = &self.items[i].slot;
            let mut out = vec![];
            if s.overflow_w || p.actual.w > p.target.w + TOLERANCE {
                out.push(Warning::Overflow(s.app.clone()));
            }
            if s.overflow_h || p.actual.h > p.target.h + TOLERANCE {
                out.push(Warning::OverflowHeight(s.app.clone()));
            }
            out
        };
        let warnings = if cancelled {
            vec![]
        } else {
            let mut w: Vec<Warning> = self.skipped.iter().flatten().cloned().collect();
            w.extend((0..self.items.len()).flat_map(overflow));
            w.extend(job.skipped_external.clone().map(Warning::NoExternal));
            w
        };
        let log = self
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let code = match &self.skipped[i] {
                    Some(w) => Some(w.code()),
                    None => overflow(i).first().map(Warning::code),
                };
                let target = self.placed[i].as_ref().map_or(it.slot.rect, |p| p.target);
                LogEntry { screen: it.screen, app: it.slot.app.clone(), target, actual: self.placed[i].as_ref().map(|p| p.actual), code }
            })
            .collect();
        Outcome { tab_index: job.tab_index, cancelled, warnings, log }
    }
}

/// 전환을 실행한다. 앱별로 알아낸 최소 크기를 메모리에 기억한다(파일에 쓰지 않음, 4.3).
#[derive(Default)]
pub struct Applier {
    min_sizes: HashMap<String, MinSize>,
}

fn to_warning(e: &BackendError, app: &str) -> Warning {
    match e {
        BackendError::NotResponding => Warning::NotResponding(app.into()),
        BackendError::LaunchFailed => Warning::NotInstalled(app.into()),
        BackendError::Gone => Warning::NoWindow(app.into()),
    }
}

impl Applier {
    pub fn new() -> Self {
        Self::default()
    }

    /// 모든 화면 트리를 칸 좌표로(트리 순서, 내장 → 외장).
    fn items(&self, job: &Job) -> Vec<Item> {
        let mins = |a: &str| self.min_sizes.get(a).copied().unwrap_or_default();
        job.screens
            .iter()
            .flat_map(|s| {
                tree::layout(&s.root, s.area, job.padding, &mins).into_iter().map(|slot| Item { screen: s.screen, area: s.area, slot })
            })
            .collect()
    }

    /// 칸보다 큰 실제 크기를 최소 크기로 배운다. 화면 사용 영역 이상인 값은 최소가 아니다(창이 바뀌었거나 전체 화면에서 막 풀림) — 배우지 않는다.
    fn learn<W>(&mut self, run: &Run<W>) -> bool {
        let mut learned = false;
        for (it, p) in run.items.iter().zip(&run.placed) {
            let Some(p) = p else { continue };
            let m = self.min_sizes.entry(it.slot.app.clone()).or_default();
            if p.actual.w > p.target.w + TOLERANCE && p.actual.w < it.area.w - TOLERANCE && p.actual.w > m.w {
                m.w = p.actual.w;
                learned = true;
            }
            if p.actual.h > p.target.h + TOLERANCE && p.actual.h < it.area.h - TOLERANCE && p.actual.h > m.h {
                m.h = p.actual.h;
                learned = true;
            }
        }
        learned
    }

    pub fn apply<B: WindowBackend>(&mut self, b: &B, clock: &dyn Clock, cancel: &CancelToken, job: &Job) -> Outcome {
        let items = self.items(job);
        let n = items.len();
        let apps: Vec<String> = items.iter().map(|it| it.slot.app.clone()).collect();
        let mut run: Run<B::W> = Run { items, placed: (0..n).map(|_| None).collect(), skipped: vec![None; n] };

        if cancel.is_cancelled() {
            return run.outcome(job, true);
        }

        // 1. 꺼진 앱 실행
        let mut wait: Vec<Wait> = vec![Wait::default(); n];
        for (i, app) in apps.iter().enumerate() {
            if !b.is_running(app) {
                match b.launch(app) {
                    Ok(()) => wait[i].launched = true,
                    Err(e) => run.fail(i, to_warning(&e, app)),
                }
            }
        }

        // 2·3. 모든 앱의 창을 함께 기다리며, 준비된 창은 바로 배치한다(합쳐서 최대 10초, R3·R4).
        //      그사이 전체 화면은 풀고, 실행 중인데 창이 없는 앱은 다시 연다(사용자 결정 2026-12-15).
        //      앱 사이와 대기 중에 취소를 확인한다(R8).
        let start = clock.now();
        let mut done: Vec<bool> = run.skipped.iter().map(Option::is_some).collect();
        while done.contains(&false) {
            for (i, app) in apps.iter().enumerate() {
                if done[i] || clock.now().saturating_sub(start) >= WAIT_MAX {
                    continue;
                }
                match wait[i].poll(b, app) {
                    Poll::Waiting => continue,
                    Poll::Ready(w) => match place(b, app, w, run.items[i].slot.rect) {
                        Ok(p) => run.placed[i] = Some(p),
                        Err(w) => run.fail(i, w),
                    },
                    Poll::Skip(w) => run.fail(i, w),
                }
                done[i] = true;
                if cancel.is_cancelled() {
                    return run.outcome(job, true);
                }
            }
            if !done.contains(&false) || clock.now().saturating_sub(start) >= WAIT_MAX {
                break;
            }
            if cancel.is_cancelled() {
                return run.outcome(job, true);
            }
            clock.sleep(POLL);
            if cancel.is_cancelled() {
                return run.outcome(job, true);
            }
        }
        for (i, app) in apps.iter().enumerate() {
            if !done[i] {
                run.fail(i, wait[i].timed_out(app));
            }
        }

        // 4. 칸보다 큰 창의 최소 크기를 배우고, 다시 계산해 영역이 바뀐 창만 다시 설정한다.
        //    새로 배운 것이 없을 때까지, 최대 창 수만큼 (4.3).
        for _ in 0..n {
            if !self.learn(&run) {
                break;
            }
            let fresh = self.items(job);
            for (i, it) in fresh.into_iter().enumerate() {
                let target = it.slot.rect;
                run.items[i] = it;
                let Some(p) = run.placed[i].as_mut() else { continue };
                p.target = target;
                if within_tolerance(p.actual, target) {
                    continue;
                }
                match b.set_frame(&p.w, target) {
                    Ok(actual) => p.actual = actual,
                    Err(e) => run.fail(i, to_warning(&e, &apps[i])),
                }
            }
            if cancel.is_cancelled() {
                return run.outcome(job, true);
            }
        }

        // 5. 정해 둔 순서대로 앞으로 가져오고(겹치면 뒤에 올린 창이 위), 포커스 앱을 활성화한다(4.5, 3판 Q9).
        for app in &job.raise_order {
            let Some(i) = apps.iter().position(|a| a == app) else { continue };
            if let Some(Err(e)) = run.placed[i].as_ref().map(|p| b.raise(&p.w)) {
                run.fail(i, to_warning(&e, app));
            }
        }
        if let Some(i) = apps.iter().position(|a| *a == job.focus)
            && let Some(Err(e)) = run.placed[i].as_ref().map(|p| b.focus(&job.focus, &p.w))
        {
            run.fail(i, to_warning(&e, &job.focus));
        }

        run.outcome(job, false)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::requests::Mailbox;
    use crate::core::tree::{Dir, Kind as Layout};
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
        min_h: Option<f64>,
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
        plus_w: f64,
    }
    impl Default for Sim {
        fn default() -> Self {
            Sim { running: true, installed: true, appear_after: Some(ms(0)), appears_at: ms(0), kind: Kind::Window, frame: OFF, min_w: None, min_h: None, fail: None, unfull_after: Some(ms(400)), unfull_at: None, gap_while_unfull: false, opens_as: Kind::Window, fail_until: None, find_cost: ms(0), plus_w: 0. }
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
            let apps = ["slack", "pickle", "muse", "chrome", "a", "b", "c", "d"].iter().map(|a| (a.to_string(), Sim::default())).collect();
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
            let actual = Rect { w: target.w.max(s.min_w.unwrap_or(0.)) + s.plus_w, h: target.h.max(s.min_h.unwrap_or(0.)), ..target };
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

    fn app(a: &str) -> Node {
        Node::App(a.into())
    }
    fn h(children: Vec<(Node, f64)>) -> Node {
        Node::Container { kind: Layout::Tiles, dir: Dir::H, children }
    }
    fn v(children: Vec<(Node, f64)>) -> Node {
        Node::Container { kind: Layout::Tiles, dir: Dir::V, children }
    }

    /// 내장 화면 하나에 트리 하나인 요청. 앞으로 가져오기 순서는 `tree::raise_order`(accordion 앞 앱은 첫 앱).
    fn tab_job(tab_index: usize, root: Node, focus: &str) -> Job {
        let raise_order = tree::raise_order(&[&root], &|_, _| 0, focus);
        Job { tab_index, screens: vec![ScreenJob { screen: Screen::Builtin, area: A, root }], padding: 30., raise_order, focus: focus.into(), skipped_external: None }
    }

    /// 기본 설정 파일에서 읽은 탭 1~3 (4판 3.2: 3판 프리셋과 같은 좌표, 합격 기준 S1-L2-R3). 가짜 backend는 앱 이름을 식별자로 쓴다.
    fn job(tab: usize) -> Job {
        let cfg = crate::core::config::parse(crate::core::config::DEFAULT_TOML, |_| true).config;
        let t = &cfg.tabs[tab - 1];
        let mut j = tab_job(tab - 1, t.builtin.clone().unwrap(), &t.focus);
        j.padding = cfg.accordion_padding;
        j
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

    #[test] // 최종 리뷰 5: 화면 사용 영역과 같은 너비(전체 화면에서 막 풀린 창 등)도 최소 너비로 기억하지 않는다
    fn area_wide_is_not_remembered() {
        let f = Fake::new().with("muse", |s| s.min_w = Some(1352.));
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
        assert_eq!(c.tab_index, 2, "B는 C로 바뀌어 시작되지 않는다");
        assert!(mail.try_take().is_none());
        let oc = st.apply(&f, f.clock.as_ref(), &tok_c, &c);
        assert!(!oc.cancelled && oc.tab_index == 2);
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
        assert_eq!((o.tab_index, o.warnings.len()), (1, 0));
        let o = run(&Fake::new().with("muse", |s| s.kind = Kind::NoWindow), &mut Applier::new(), 2);
        assert_eq!((o.tab_index, o.warnings.len()), (1, 1));
    }

    #[test] // R1: 로그는 앱 키·영역·코드만
    fn log_has_targets_actuals_and_codes() {
        let f = Fake::new().with("pickle", |s| s.kind = Kind::NoWindow);
        let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(o.log.len(), 2);
        assert_eq!((o.log[0].app.as_str(), o.log[0].target, o.log[0].actual, o.log[0].code), ("slack", r(3440., 530., 703., 849.), Some(r(3440., 530., 703., 849.)), None));
        assert_eq!((o.log[1].app.as_str(), o.log[1].actual, o.log[1].code), ("pickle", None, Some("no_window")));
    }

    // ---- 4판: 앱 N개 ----

    fn frame_of(f: &Fake, a: &str) -> Rect {
        f.apps.borrow()[a].frame
    }

    #[test]
    fn three_apps_one_tab() {
        let f = Fake::new();
        let j = tab_job(3, h(vec![(app("muse"), 0.4), (v(vec![(app("pickle"), 1.), (app("chrome"), 1.)]), 0.6)]), "muse");
        let o = Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
        assert_eq!(f.set_frames("muse"), [r(3440., 530., 541., 849.)]);
        assert_eq!(f.set_frames("pickle"), [r(3981., 530., 811., 425.)]);
        assert_eq!(f.set_frames("chrome"), [r(3981., 955., 811., 424.)]);
        assert_eq!(o.log.iter().map(|e| e.app.as_str()).collect::<Vec<_>>(), ["muse", "pickle", "chrome"]);
    }

    #[test]
    fn raise_follows_job_order() {
        let f = Fake::new();
        let mut j = tab_job(0, h(vec![(app("muse"), 1.), (app("slack"), 1.), (app("chrome"), 1.)]), "muse");
        j.raise_order = vec!["slack".into(), "chrome".into(), "muse".into()];
        Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        let tail: Vec<(&str, String)> = f.calls().iter().rev().take(4).rev().map(|c| (c.m, c.app.clone())).collect();
        assert_eq!(tail, [("raise", "slack".into()), ("raise", "chrome".into()), ("raise", "muse".into()), ("focus", "muse".into())]);
    }

    #[test]
    fn overflow_learning_converges_in_one_apply() {
        let f = Fake::new().with("a", |s| s.min_w = Some(500.)).with("b", |s| s.min_w = Some(300.));
        let j = tab_job(0, h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 2.)]), "a");
        let mut st = Applier::new();
        let o = st.apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert_eq!(frame_of(&f, "a"), r(3440., 530., 500., 849.));
        assert_eq!(frame_of(&f, "b"), r(3940., 530., 300., 849.));
        assert_eq!(frame_of(&f, "c"), r(4240., 530., 552., 849.));
        assert!(o.warnings.contains(&Warning::Overflow("a".into())) && o.warnings.contains(&Warning::Overflow("b".into())));
        assert!(!o.warnings.contains(&Warning::Overflow("c".into())));
        f.clear();
        st.apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert_eq!(f.total("set_frame"), 0, "두 번째 전환은 창을 움직이지 않는다");
    }

    #[test] // Review Focus 5
    fn min_learned_in_one_tab_used_in_another() {
        let f = Fake::new().with("muse", |s| s.min_w = Some(700.));
        let mut st = Applier::new();
        run(&f, &mut st, 3);
        f.clear();
        run(&f, &mut st, 2);
        assert_eq!(f.count("set_frame", "muse"), 0, "탭 3에서 놓인 자리 그대로");
        assert_eq!(f.set_frames("pickle"), [r(4140., 530., 652., 849.)], "첫 목표부터 배운 최소 너비 반영");
    }

    #[test]
    fn height_overflow_warns() {
        let f = Fake::new().with("pickle", |s| s.min_h = Some(600.)).with("chrome", |s| s.min_h = Some(652.));
        let j = tab_job(0, v(vec![(app("pickle"), 1.), (app("chrome"), 1.)]), "pickle");
        let o = Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert_eq!(frame_of(&f, "pickle"), r(3440., 530., 1352., 600.));
        assert_eq!(frame_of(&f, "chrome"), r(3440., 727., 1352., 652.));
        assert!(o.warnings.contains(&Warning::OverflowHeight("pickle".into())));
        assert!(o.warnings.contains(&Warning::OverflowHeight("chrome".into())));
        assert_eq!(Warning::OverflowHeight("x".into()).message(), "칸보다 높음(최소 높이) — 겹쳐 맞춤");
        assert!(!o.warnings.iter().any(|w| matches!(w, Warning::Overflow(_))));
    }

    #[test]
    fn taller_than_area_is_not_remembered() {
        let f = Fake::new().with("pickle", |s| s.min_h = Some(2000.));
        let mut st = Applier::new();
        run(&f, &mut st, 1);
        f.clear();
        run(&f, &mut st, 1);
        assert_eq!(f.set_frames("pickle"), [r(4143., 530., 649., 849.)], "화면보다 높은 값은 배우지 않아 같은 목표를 다시 준다");
    }

    #[test]
    fn log_entries_carry_screen() {
        let f = Fake::new();
        let mut j = job(1);
        j.screens.push(ScreenJob { screen: Screen::External, area: r(0., 0., 3440., 1410.), root: app("chrome") });
        let o = Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        let screens: Vec<(&str, Screen)> = o.log.iter().map(|e| (e.app.as_str(), e.screen)).collect();
        assert_eq!(screens, [("slack", Screen::Builtin), ("pickle", Screen::Builtin), ("chrome", Screen::External)]);
        assert_eq!(f.set_frames("chrome"), [r(0., 0., 3440., 1410.)]);
    }

    /// 3판(90b3696) 호출 기록 고정값과 비교 (4판 합격 기준 S1-L2-R5). 고정값은 3판 코드에서
    /// `WRITE_GOLDEN=1 cargo test golden_v3_calls`로 만든다. 시나리오: (1) 창이 다른 곳 (2) 이미 제자리(두 번째 전환)
    /// (3) 포커스 아닌 앱이 꺼져 있고 750 ms 뒤 창 (4) 왼쪽 앱 최소 너비 700.
    #[test]
    fn golden_v3_calls() {
        let mut out = String::new();
        for tab in 1..=3 {
            let (l, r) = [("slack", "pickle"), ("muse", "pickle"), ("muse", "chrome")][tab - 1];
            for sc in 1..=4 {
                let f = match sc {
                    3 => Fake::new().with(r, |s| {
                        s.running = false;
                        s.appear_after = Some(ms(750));
                    }),
                    4 => Fake::new().with(l, |s| s.min_w = Some(700.)),
                    _ => Fake::new(),
                };
                let mut st = Applier::new();
                let mut o = run(&f, &mut st, tab);
                if sc == 2 {
                    f.clear();
                    o = run(&f, &mut st, tab);
                }
                out.push_str(&format!("== tab {tab} scenario {sc}\n"));
                for c in f.calls() {
                    out.push_str(&format!("{} {} {:?}\n", c.m, c.app, c.arg));
                }
                out.push_str(&format!("warnings {:?}\n", o.warnings));
            }
        }
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/core/testdata/apply_calls_v3.txt");
        if std::env::var("WRITE_GOLDEN").is_ok() {
            std::fs::create_dir_all(std::path::Path::new(path).parent().unwrap()).unwrap();
            std::fs::write(path, &out).unwrap();
        } else {
            assert_eq!(out, std::fs::read_to_string(path).unwrap());
        }
    }

    // ================= 평가자 1단계 시험 =================
    fn q1(f: Fake) -> Fake {
        f.with("slack", |s| { s.min_w = Some(694.); s.min_h = Some(400.); })
         .with("chrome", |s| { s.min_w = Some(620.); s.min_h = Some(652.); })
         .with("muse", |s| { s.min_w = Some(480.); s.min_h = Some(512.); })
         .with("pickle", |s| { s.min_w = Some(375.); s.min_h = Some(600.); })
    }
    fn a1tab() -> Job { tab_job(0, h(vec![(app("muse"), 1.), (app("pickle"), 1.), (app("chrome"), 1.)]), "pickle") }
    fn go(f: &Fake, st: &mut Applier, j: &Job) -> Outcome { st.apply(f, f.clock.as_ref(), &CancelToken::never(), j) }
    fn tail(f: &Fake, n: usize) -> Vec<(&'static str, String)> { let c = f.calls(); c[c.len() - n..].iter().map(|c| (c.m, c.app.clone())).collect() }
    fn t(m: &'static str, a: &str) -> (&'static str, String) { (m, a.to_string()) }

    #[test] fn e_a1() {
        let f = Fake::new();
        let o = go(&f, &mut Applier::new(), &a1tab());
        for a in ["muse", "pickle", "chrome"] { assert_eq!((f.count("prepare", a), f.count("set_frame", a)), (1, 1), "{a}"); }
        assert_eq!(f.set_frames("muse"), [r(3440., 530., 451., 849.)]);
        assert_eq!(f.set_frames("pickle"), [r(3891., 530., 450., 849.)]);
        assert_eq!(f.set_frames("chrome"), [r(4341., 530., 451., 849.)]);
        assert_eq!(tail(&f, 4), [t("raise", "muse"), t("raise", "chrome"), t("raise", "pickle"), t("focus", "pickle")]);
        assert!(o.warnings.is_empty());
    }
    #[test] fn e_a2() { let f = Fake::new(); go(&f, &mut Applier::new(), &a1tab()); assert_eq!(methods_for(&f, "slack").len(), 0); }
    #[test] fn e_a3() {
        let f = Fake::new().with("muse", |s| { s.running = false; s.appear_after = Some(ms(500)); }).with("chrome", |s| { s.running = false; s.appear_after = Some(ms(1250)); });
        let o = go(&f, &mut Applier::new(), &a1tab());
        assert_eq!((f.count("launch", "muse"), f.count("launch", "chrome")), (1, 1));
        assert!(f.clock.sleeps.borrow().iter().all(|d| *d == ms(250)));
        let mt = f.calls().into_iter().find(|c| c.m == "set_frame" && c.app == "muse").unwrap().t;
        assert!(mt < ms(1250), "{mt:?}");
        for a in ["muse", "pickle", "chrome"] { assert_eq!(f.count("set_frame", a), 1, "{a}"); }
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
        assert!(f.clock.now() <= ms(1500), "{:?}", f.clock.now());
    }
    #[test] fn e_a4() {
        let started = std::time::Instant::now();
        let mut f = Fake::new();
        for a in ["slack", "muse", "pickle", "chrome"] { f = f.with(a, |s| { s.running = false; s.appear_after = None; }); }
        let j = tab_job(0, h(vec![(app("slack"), 1.), (app("muse"), 1.), (app("pickle"), 1.), (app("chrome"), 1.)]), "slack");
        let o = go(&f, &mut Applier::new(), &j);
        assert!(f.clock.now() <= Duration::from_secs(10), "{:?}", f.clock.now());
        assert_eq!(o.warnings, ["slack", "muse", "pickle", "chrome"].map(|a| Warning::NoWindowAfterLaunch(a.into())));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    #[test] fn e_a5() {
        let f = Fake::new().with("chrome", |s| { s.running = false; s.appear_after = Some(ms(2000)); });
        let mail = Rc::new(Mailbox::new());
        mail.submit(a1tab());
        let (a, tok) = mail.try_take().unwrap();
        let m2 = mail.clone();
        let submitted = Rc::new(Cell::new(None));
        let sub2 = submitted.clone();
        let clk = f.clock.clone();
        *f.clock.on_sleep.borrow_mut() = Some(Box::new(move || { if m2.is_idle() && clk.now() >= ms(500) { m2.submit(job(1)); sub2.set(Some(clk.now())); } }));
        let mut st = Applier::new();
        let oa = st.apply(&f, f.clock.as_ref(), &tok, &a);
        assert!(oa.cancelled);
        let at = submitted.get().unwrap();
        assert!(f.clock.now() - at <= ms(250));
        assert_eq!(f.count("set_frame", "muse"), 1, "뮤즈는 취소 전에 배치");
        assert!(f.calls().iter().filter(|c| c.t >= at).all(|c| !matches!(c.m, "set_frame" | "raise" | "focus")));
        assert_eq!(f.total("raise") + f.total("focus"), 0);
        *f.clock.on_sleep.borrow_mut() = None;
        f.clear();
        let (b, tb) = mail.try_take().unwrap();
        let ob = st.apply(&f, f.clock.as_ref(), &tb, &b);
        assert!(!ob.cancelled && ob.tab_index == 0);
        assert_eq!(tail(&f, 3), [t("raise", "pickle"), t("raise", "slack"), t("focus", "slack")]);
    }
    #[test] fn e_a6() {
        let f = Fake::new().with("pickle", |s| s.kind = Kind::NoWindow);
        let o = go(&f, &mut Applier::new(), &a1tab());
        let raises: Vec<_> = f.calls().iter().filter(|c| c.m == "raise").map(|c| c.app.clone()).collect();
        assert_eq!(raises, ["muse", "chrome"]);
        assert_eq!(f.total("focus"), 0);
        assert_eq!(o.warnings.iter().filter(|w| w.app() == "pickle").count(), 1);
    }
    #[test] fn e_a7() {
        let f = Fake::new().with("a", |s| s.min_w = Some(600.)).with("b", |s| s.min_w = Some(380.));
        let j = tab_job(0, h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 1.)]), "a");
        let mut st = Applier::new();
        go(&f, &mut st, &j);
        assert_eq!(frame_of(&f, "a"), r(3440., 530., 600., 849.)); println!("A7 a set_frames {:?} b {:?} c {:?}", f.set_frames("a"), f.set_frames("b"), f.set_frames("c"));
        assert_eq!(frame_of(&f, "b"), r(4040., 530., 380., 849.));
        assert_eq!(frame_of(&f, "c"), r(4420., 530., 372., 849.)); assert_eq!(f.set_frames("c").last(), Some(&r(4420., 530., 372., 849.)));
        assert_eq!(f.set_frames("a").len(), 1);
        f.clear(); go(&f, &mut st, &j); assert_eq!(f.total("set_frame"), 0);
    }
    #[test] fn e_a8() {
        let f = Fake::new().with("a", |s| s.plus_w = 10.);
        let j = tab_job(0, h(vec![(app("a"), 1.), (app("b"), 1.), (app("c"), 1.)]), "a");
        go(&f, &mut Applier::new(), &j);
        assert!(f.set_frames("a").len() <= 4, "{}", f.set_frames("a").len());
        println!("A8 a set_frame count {}", f.set_frames("a").len());
    }
    #[test] fn e_a9() {
        let f = q1(Fake::new());
        let o = go(&f, &mut Applier::new(), &tab_job(0, v(vec![(app("muse"), 1.), (app("slack"), 1.)]), "muse"));
        assert_eq!(frame_of(&f, "muse"), r(3440., 530., 1352., 512.)); assert_eq!(f.set_frames("muse").len(), 1); println!("A9 muse {:?} slack {:?}", f.set_frames("muse"), f.set_frames("slack"));
        assert_eq!(f.set_frames("slack").last(), Some(&r(3440., 979., 1352., 400.)));
        assert_eq!(tail(&f, 3), [t("raise", "slack"), t("raise", "muse"), t("focus", "muse")]);
        assert!(o.warnings.iter().any(|w| matches!(w, Warning::OverflowHeight(_))));
        assert!(o.warnings.iter().any(|w| w.message().starts_with("칸보다 높음(최소 높이)")));
    }
    #[test] fn e_a10() {
        let f = Fake::new().with("muse", |s| s.min_w = Some(700.));
        let mut st = Applier::new();
        run(&f, &mut st, 3);
        f.clear();
        f.apps.borrow_mut().get_mut("muse").unwrap().frame = OFF;
        go(&f, &mut st, &tab_job(0, h(vec![(app("muse"), 1.), (app("pickle"), 1.), (app("chrome"), 1.)]), "muse"));
        assert_eq!(f.set_frames("muse"), [r(3440., 530., 700., 849.)]);
        assert_eq!(f.set_frames("pickle").last(), Some(&r(4140., 530., 326., 849.)));
        assert_eq!(f.set_frames("chrome").last(), Some(&r(4466., 530., 326., 849.)));
        println!("A10 pickle {:?} chrome {:?}", f.set_frames("pickle"), f.set_frames("chrome"));
    }
    #[test] fn e_a11() {
        let f = Fake::new().with("muse", |s| s.frame = r(3442., 532., 449., 851.)).with("pickle", |s| s.frame = r(3889., 528., 452., 847.)).with("chrome", |s| s.frame = r(4343., 530., 449., 849.));
        go(&f, &mut Applier::new(), &a1tab());
        assert_eq!((f.total("set_frame"), f.total("raise"), f.total("focus")), (0, 3, 1));
    }
    #[test] fn e_a12() {
        let f = Fake::new().with("chrome", |s| s.fail = Some(("find_window", BackendError::NotResponding)));
        let o = go(&f, &mut Applier::new(), &a1tab());
        assert_eq!(o.warnings, [Warning::NotResponding("chrome".into())]);
        assert_eq!(f.count("set_frame", "chrome") + f.count("raise", "chrome"), 0);
        for a in ["muse", "pickle"] { assert_eq!((f.count("set_frame", a), f.count("raise", a)), (1, 1)); }
        assert_eq!(f.count("focus", "pickle"), 1);
    }
    #[test] fn e_a13() {
        let f = Fake::new().with("pickle", |s| { s.running = false; s.installed = false; });
        let o = go(&f, &mut Applier::new(), &a1tab());
        assert_eq!(o.warnings, [Warning::NotInstalled("pickle".into())]);
        for m in ["find_window", "set_frame", "raise", "focus"] { assert_eq!(f.count(m, "pickle"), 0, "{m}"); }
        assert_eq!((f.count("raise", "muse"), f.count("raise", "chrome"), f.total("focus")), (1, 1, 0));
    }
    #[test] fn e_a14() {
        let f = Fake::new().with("pickle", |s| { s.kind = Kind::FullScreen; s.unfull_after = None; }).with("chrome", |s| { s.kind = Kind::Closed; s.appear_after = Some(ms(266)); });
        let o = go(&f, &mut Applier::new(), &a1tab());
        assert_eq!(f.count("exit_full_screen", "pickle"), 1);
        assert!(o.warnings.contains(&Warning::FullScreen("pickle".into())));
        assert_eq!(f.count("launch", "chrome"), 1);
        assert_eq!(f.set_frames("chrome"), [r(4341., 530., 451., 849.)]);
        let li = f.calls().iter().position(|c| c.m == "launch").unwrap();
        let si = f.calls().iter().position(|c| c.m == "set_frame" && c.app == "chrome").unwrap();
        assert!(li < si);
        assert!(f.clock.now() <= Duration::from_secs(10));
    }
    #[test] fn e_a15() {
        let f = Fake::new();
        let mut st = Applier::new();
        run(&f, &mut st, 1);
        assert_eq!(f.set_frames("pickle"), [r(4143., 530., 649., 849.)]);
        f.clear();
        run(&f, &mut st, 2);
        assert_eq!(f.set_frames("pickle"), [r(4116., 530., 676., 849.)]);
        assert_eq!(methods_for(&f, "slack").len(), 0);
    }
    #[test] fn e_a16() {
        let o = go(&Fake::new(), &mut Applier::new(), &a1tab());
        assert_eq!((o.tab_index, o.warnings.len()), (0, 0));
        let o = go(&Fake::new().with("chrome", |s| s.kind = Kind::NoWindow), &mut Applier::new(), &a1tab());
        assert_eq!(o.warnings.iter().map(|w| w.app().to_string()).collect::<Vec<_>>(), ["chrome"]);
    }
    #[test] fn e_m9() {
        let j = tab_job(0, h(vec![(app("a"), 0.5), (app("b"), 0.5)]), "a");
        // (1) 800 기억
        let f = Fake::new().with("a", |s| s.min_w = Some(800.));
        let mut st = Applier::new(); go(&f, &mut st, &j); f.clear();
        f.apps.borrow_mut().get_mut("a").unwrap().frame = OFF; f.apps.borrow_mut().get_mut("a").unwrap().min_w = None;
        go(&f, &mut st, &j); assert_eq!(f.set_frames("a")[0].w, 800.);
        // (2) 1400 기억 안 함
        let f = Fake::new().with("a", |s| s.min_w = Some(1400.));
        let mut st = Applier::new(); go(&f, &mut st, &j); f.clear();
        f.apps.borrow_mut().get_mut("a").unwrap().frame = OFF; f.apps.borrow_mut().get_mut("a").unwrap().min_w = None;
        go(&f, &mut st, &j); assert_eq!(f.set_frames("a")[0].w, 676.);
        // (3) 높이 900 기억 안 함
        let f = Fake::new().with("a", |s| s.min_h = Some(900.));
        let mut st = Applier::new(); go(&f, &mut st, &j); f.clear();
        f.apps.borrow_mut().get_mut("a").unwrap().frame = OFF; f.apps.borrow_mut().get_mut("a").unwrap().min_h = None;
        go(&f, &mut st, &j); assert_eq!(f.set_frames("a")[0].h, 849.);
    }
    // ---- 01 세부 ----
    #[test] fn e01_a3_launch_once() { let f = Fake::new().with("pickle", |s| { s.running = false; s.appear_after = None; }); run(&f, &mut Applier::new(), 1); assert_eq!(f.count("launch", "pickle"), 1); assert!(f.count("find_window", "pickle") <= 41); }
    #[test] fn e01_a4_details() {
        let f = Fake::new().with("slack", |s| s.kind = Kind::NoWindow); let o = run(&f, &mut Applier::new(), 1);
        assert_eq!(f.count("exit_full_screen", "slack"), 0); assert!(f.clock.sleeps.borrow().iter().all(|d| *d == ms(250)));
        assert!(!o.warnings[0].message().contains("전체 화면")); assert_eq!(f.count("raise", "pickle"), 1);
    }
    #[test] fn e01_a21_details() {
        let f = Fake::new().with("chrome", |s| { s.kind = Kind::Closed; s.appear_after = Some(ms(266)); });
        run(&f, &mut Applier::new(), 3);
        let fw: Vec<_> = f.calls().iter().filter(|c| c.app == "chrome" && c.m == "find_window").map(|c| c.t).collect();
        assert!(fw.windows(2).all(|w| w[1] - w[0] == ms(250)), "{fw:?}");
        let c = f.calls(); let first_fw = c.iter().position(|c| c.app == "chrome" && c.m == "find_window").unwrap();
        let l = c.iter().position(|c| c.app == "chrome" && c.m == "launch").unwrap(); assert_eq!(l, first_fw + 1);
        assert_eq!(f.count("raise", "chrome"), 1);
    }
    #[test] fn e01_a22_details() { let f = Fake::new().with("slack", |s| { s.kind = Kind::FullScreen; s.unfull_after = None; }); run(&f, &mut Applier::new(), 1); assert_eq!(f.count("prepare", "slack"), 0); assert_eq!(f.count("raise", "pickle"), 1); }
    #[test] fn e01_a23_details() {
        let f = Fake::new().with("pickle", |s| { s.running = false; s.appear_after = Some(ms(500)); s.kind = Kind::FullScreen; });
        run(&f, &mut Applier::new(), 1);
        let p: Vec<_> = f.calls().into_iter().filter(|c| c.app == "pickle" && matches!(c.m, "launch" | "exit_full_screen" | "set_frame")).collect();
        assert_eq!(p.iter().map(|c| c.m).collect::<Vec<_>>(), ["launch", "exit_full_screen", "set_frame"]);
        assert!(p[2].t >= p[1].t + ms(400));
    }
    #[test] fn e01_a24_details() { let f = Fake::new().with("slack", |s| { s.kind = Kind::FullScreen; s.fail = Some(("exit_full_screen", BackendError::NotResponding)); }); run(&f, &mut Applier::new(), 1); assert_eq!(f.count("raise", "pickle"), 1); }
    #[test] fn e01_a25_details() { let f = Fake::new().with("slack", |s| { s.kind = Kind::FullScreen; s.unfull_after = None; }).with("pickle", |s| s.kind = Kind::NoWindow); let o = run(&f, &mut Applier::new(), 1); assert_eq!(o.warnings[1].message(), "창을 찾지 못함 — 다른 데스크탑에 있을 수 있음"); }

    // ---- 4판 외장 화면 트리 (05 S2-L2-A*) ----

    const E: Rect = Rect { x: 0., y: 25., w: 3440., h: 1415. };
    fn ext_screen() -> ScreenInfo {
        ScreenInfo { builtin: false, frame_cocoa: r(0., 0., 3440., 1440.), visible_cocoa: r(0., 0., 3440., 1415.) }
    }
    /// 외장(주 화면, 높이 1440) 오른쪽의 내장 화면 — AX 영역 A.
    fn mbp_screen() -> ScreenInfo {
        ScreenInfo { builtin: true, frame_cocoa: r(3440., 61., 1352., 878.), visible_cocoa: r(3440., 61., 1352., 849.) }
    }
    /// 외장 없이 내장 화면만(주 화면).
    fn mbp_screen_alone() -> ScreenInfo {
        ScreenInfo { builtin: true, frame_cocoa: r(0., 0., 1352., 878.), visible_cocoa: r(0., 0., 1352., 849.) }
    }
    fn tab_of(toml_tab: &str) -> crate::core::config::Tab {
        let text = format!(
            "[apps]\nslack = {{ macos = \"slack\" }}\nchrome = {{ macos = \"chrome\" }}\nmuse = {{ macos = \"muse\" }}\npickle = {{ macos = \"pickle\" }}\n[[tabs]]\nname = \"뮤즈 – 크롬 / 피클\"\nhotkey = \"Ctrl+Alt+Digit4\"\n{toml_tab}\n"
        );
        let l = crate::core::config::parse(&text, |_| true);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        l.config.tabs[0].clone()
    }
    /// 탭과 화면 목록으로 전환 요청을 만든다(앱 키를 그대로 식별자로).
    fn screen_job(tab: &crate::core::config::Tab, screens: &[ScreenInfo]) -> Job {
        let (jobs, skipped) = screens_for_tab(tab, screens, &|a| a.to_string());
        let roots: Vec<&Node> = jobs.iter().map(|j| &j.root).collect();
        let focus = tree::focus_or_first(&roots, &tab.focus).unwrap_or_default();
        let raise_order = tree::raise_order(&roots, &|_, _| 0, &focus);
        Job { tab_index: 3, screens: jobs, padding: 30., raise_order, focus, skipped_external: skipped.then(|| tab.name.clone()) }
    }
    fn a1_tab() -> crate::core::config::Tab {
        tab_of("focus = \"muse\"\nbuiltin = { layout = \"h_tiles\", children = [{ app = \"muse\", size = 0.4 }, { app = \"chrome\", size = 0.6 }] }\nexternal = { layout = \"h_tiles\", children = [{ app = \"pickle\" }] }")
    }

    #[test] // S2-L2-A1
    fn builtin_and_external_trees_in_one_job() {
        let f = Fake::new();
        let j = screen_job(&a1_tab(), &[ext_screen(), mbp_screen()]);
        let o = Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
        assert_eq!(f.set_frames("muse"), [r(3440., 530., 541., 849.)]);
        assert_eq!(f.set_frames("chrome"), [r(3981., 530., 811., 849.)]);
        assert_eq!(f.set_frames("pickle"), [E]);
        let tail: Vec<(&str, String)> = f.calls().iter().rev().take(4).rev().map(|c| (c.m, c.app.clone())).collect();
        assert_eq!(tail, [("raise", "chrome".into()), ("raise", "pickle".into()), ("raise", "muse".into()), ("focus", "muse".into())]);
        let screens: Vec<Screen> = o.log.iter().map(|e| e.screen).collect();
        assert_eq!(screens, [Screen::Builtin, Screen::Builtin, Screen::External]);
    }

    #[test] // S2-L2-A2
    fn vertical_split_fits_on_external() {
        let f = Fake::new();
        let tab = tab_of("focus = \"muse\"\nbuiltin = { layout = \"h_tiles\", children = [{ app = \"muse\" }] }\nexternal = { layout = \"v_tiles\", children = [{ app = \"pickle\" }, { app = \"chrome\" }] }");
        let o = Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &screen_job(&tab, &[ext_screen(), mbp_screen()]));
        assert_eq!(f.set_frames("pickle"), [r(0., 25., 3440., 708.)]);
        assert_eq!(f.set_frames("chrome"), [r(0., 733., 3440., 707.)]);
        assert!(o.warnings.is_empty());
    }

    #[test] // S2-L2-A3, Review Focus 2
    fn missing_monitor_skips_external_tree_and_warns_once() {
        let f = Fake::new();
        let o = Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &screen_job(&a1_tab(), &[mbp_screen_alone()]));
        assert_eq!(f.set_frames("muse"), [r(0., 29., 541., 849.)]);
        assert!(methods_for(&f, "pickle").is_empty(), "건너뛴 트리의 앱은 실행·이동하지 않는다");
        assert_eq!(o.warnings, [Warning::NoExternal("뮤즈 – 크롬 / 피클".into())]);
        assert!(!o.cancelled);
        assert!(o.log.iter().all(|e| e.app != "pickle"));
    }

    #[test] // S2-L2-S6, Review Focus 2
    fn external_only_tab_without_monitor_moves_nothing() {
        let f = Fake::new();
        let tab = tab_of("focus = \"pickle\"\nexternal = { layout = \"h_tiles\", children = [{ app = \"pickle\" }] }");
        let j = screen_job(&tab, &[mbp_screen_alone()]);
        assert!(j.screens.is_empty());
        let o = Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert!(f.calls().is_empty(), "{:?}", f.calls());
        assert_eq!(o.warnings, [Warning::NoExternal("뮤즈 – 크롬 / 피클".into())]);
    }

    #[test] // S2-L2-A4
    fn window_on_external_is_moved_into_builtin_cell() {
        let f = Fake::new().with("chrome", |s| s.frame = r(100., 100., 800., 600.)).with("slack", |s| s.frame = r(200., 200., 800., 600.));
        run(&f, &mut Applier::new(), 3);
        assert_eq!(f.set_frames("chrome"), [r(3981., 530., 811., 849.)]);
        assert!(methods_for(&f, "slack").is_empty());
    }

    #[test] // S2-L2-A5
    fn learning_on_external_uses_its_area() {
        let f = Fake::new().with("pickle", |s| s.min_w = Some(1500.));
        let tab = tab_of("focus = \"chrome\"\nexternal = { layout = \"h_tiles\", children = [{ app = \"pickle\", size = 0.4 }, { app = \"chrome\", size = 0.6 }] }");
        let j = screen_job(&tab, &[ext_screen(), mbp_screen()]);
        let mut st = Applier::new();
        st.apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert_eq!(f.set_frames("chrome").last(), Some(&r(1500., 25., 1940., 1415.)));
        f.clear();
        st.apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert_eq!(f.total("set_frame"), 0);
    }

    #[test]
    fn cancelled_job_has_no_external_warning() {
        let f = Fake::new();
        let j = screen_job(&a1_tab(), &[mbp_screen_alone()]);
        let m: Mailbox<u8> = Mailbox::new();
        m.submit(1);
        let (_, cancel) = m.take();
        m.submit(2);
        let o = Applier::new().apply(&f, f.clock.as_ref(), &cancel, &j);
        assert!(o.cancelled && o.warnings.is_empty());
    }

    // ================= 평가자 2단계 시험 =================
    fn b_alone_criterion() -> ScreenInfo {
        ScreenInfo { builtin: true, frame_cocoa: r(3440., 61., 1352., 878.), visible_cocoa: r(3440., 61., 1352., 849.) }
    }
    #[test] fn e2_a1() {
        let f = Fake::new();
        let j = screen_job(&a1_tab(), &[ext_screen(), mbp_screen()]);
        assert_eq!(j.screens.iter().map(|s| s.area).collect::<Vec<_>>(), [A, E]);
        let o = Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert!(o.warnings.is_empty());
        assert_eq!(f.set_frames("muse"), [r(3440., 530., 541., 849.)]);
        assert_eq!(f.set_frames("chrome"), [r(3981., 530., 811., 849.)]);
        assert_eq!(f.set_frames("pickle"), [r(0., 25., 3440., 1415.)]);
        assert_eq!((f.count("raise", "chrome"), f.count("raise", "pickle"), f.count("raise", "muse")), (1, 1, 1));
        let c = f.calls();
        let pos = |m: &str, a: &str| c.iter().position(|x| x.m == m && x.app == a).unwrap();
        assert!(pos("raise", "chrome") < pos("raise", "muse") && pos("raise", "pickle") < pos("raise", "muse"));
        let n = c.len();
        assert_eq!((c[n - 2].m, c[n - 2].app.as_str(), c[n - 1].m, c[n - 1].app.as_str()), ("raise", "muse", "focus", "muse"));
    }
    #[test] fn e2_a2_q1_known() {
        let f = q1(Fake::new());
        let mut st = Applier::new();
        for (a, w, h) in [("slack", 694., 400.), ("chrome", 620., 652.), ("muse", 480., 512.), ("pickle", 375., 600.)] {
            st.min_sizes.insert(a.into(), MinSize { w, h });
        }
        let tab = tab_of("focus = \"muse\"\nbuiltin = { layout = \"h_tiles\", children = [{ app = \"muse\" }] }\nexternal = { layout = \"v_tiles\", children = [{ app = \"pickle\" }, { app = \"chrome\" }] }");
        let o = st.apply(&f, f.clock.as_ref(), &CancelToken::never(), &screen_job(&tab, &[ext_screen(), mbp_screen()]));
        assert_eq!(f.set_frames("pickle"), [r(0., 25., 3440., 708.)]);
        assert_eq!(f.set_frames("chrome"), [r(0., 733., 3440., 707.)]);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    }
    fn a3_check(screens: &[ScreenInfo]) {
        let f = Fake::new();
        let j = screen_job(&a1_tab(), screens);
        let area = j.screens[0].area;
        assert_eq!(j.screens.len(), 1);
        let o = Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert_eq!(f.set_frames("muse"), [r(area.x, area.y, 541., 849.)]);
        assert_eq!(f.set_frames("chrome"), [r(area.x + 541., area.y, 811., 849.)]);
        assert!(methods_for(&f, "pickle").is_empty(), "{:?}", methods_for(&f, "pickle"));
        assert_eq!(o.warnings.len(), 1);
        assert!(o.warnings[0].message().starts_with("외장 모니터 없음"));
        assert_eq!(o.warnings[0], Warning::NoExternal("뮤즈 – 크롬 / 피클".into()));
        assert!(!o.cancelled);
        let mut s = crate::app::state::MenuState { trusted: true, tabs: vec![], last_applied: None, warnings: vec![], config_errors: vec![] };
        crate::app::state::on_outcome(&mut s, &o, &|a| a.to_string());
        assert_eq!(s.last_applied, Some(3));
        assert_eq!(s.warnings.len(), 1);
        assert!(s.warnings[0].starts_with("외장 모니터 없음") && s.warnings[0].contains("뮤즈 – 크롬 / 피클"), "{:?}", s.warnings);
    }
    #[test] fn e2_a3_criterion_b() { a3_check(&[b_alone_criterion()]); }
    #[test] fn e2_a3_b_as_primary() { a3_check(&[mbp_screen_alone()]); }
    #[test] fn e2_a4() {
        let f = Fake::new().with("chrome", |s| s.frame = r(100., 100., 800., 600.)).with("slack", |s| s.frame = r(300., 300., 800., 600.));
        let o = run(&f, &mut Applier::new(), 3);
        assert_eq!(f.set_frames("chrome"), [r(3981., 530., 811., 849.)]);
        assert!(methods_for(&f, "slack").is_empty());
        assert!(o.warnings.is_empty());
    }
    #[test] fn e2_a5() {
        let f = Fake::new().with("pickle", |s| s.min_w = Some(1500.));
        let tab = tab_of("focus = \"chrome\"\nexternal = { layout = \"h_tiles\", children = [{ app = \"pickle\", size = 0.4 }, { app = \"chrome\", size = 0.6 }] }");
        let j = screen_job(&tab, &[ext_screen(), mbp_screen()]);
        assert_eq!(j.screens.len(), 1);
        assert_eq!(j.screens[0].area, E);
        let mut st = Applier::new();
        st.apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert_eq!(f.set_frames("pickle")[0].w, 1376.);
        assert_eq!(f.set_frames("chrome").last(), Some(&r(1500., 25., 1940., 1415.)));
        f.clear();
        st.apply(&f, f.clock.as_ref(), &CancelToken::never(), &j);
        assert_eq!(f.total("set_frame"), 0);
    }

    #[test] // Task 2 리뷰 Important 1
    fn focus_in_skipped_tree_moves_to_first_placed_app() {
        let f = Fake::new();
        let tab = tab_of("focus = \"pickle\"\nbuiltin = { layout = \"h_tiles\", children = [{ app = \"muse\", size = 0.4 }, { app = \"chrome\", size = 0.6 }] }\nexternal = { layout = \"h_tiles\", children = [{ app = \"pickle\" }] }");
        Applier::new().apply(&f, f.clock.as_ref(), &CancelToken::never(), &screen_job(&tab, &[mbp_screen_alone()]));
        let tail: Vec<(&str, String)> = f.calls().iter().rev().take(3).rev().map(|c| (c.m, c.app.clone())).collect();
        assert_eq!(tail, [("raise", "chrome".into()), ("raise", "muse".into()), ("focus", "muse".into())]);
    }

    // ================= 평가자 3단계 시험 =================
    const T4_BUILTIN: &str = "builtin = { layout = \"h_tiles\", children = [{ layout = \"h_accordion\", size = 0.54, children = [{ app = \"muse\" }, { app = \"slack\" }] }, { app = \"chrome\", size = 0.46 }] }";
    /// Fronts::resolve → tree::raise_order → Job (Task 6 연결을 평가자가 흉내).
    fn e3_job(tab: &crate::core::config::Tab, fronts: &mut crate::app::fronts::Fronts) -> (Job, HashMap<(Screen, tree::Path), usize>) {
        let (jobs, skipped) = screens_for_tab(tab, &[ext_screen(), mbp_screen()], &|a| a.to_string());
        assert_eq!(jobs[0].area, A);
        let screens: Vec<Screen> = jobs.iter().map(|j| j.screen).collect();
        let (fr, focus) = fronts.resolve(3, tab, &screens);
        let roots: Vec<(Screen, &Node)> = jobs.iter().map(|j| (j.screen, &j.root)).collect();
        let raise_order = crate::app::fronts::raise_order(&roots, &fr, &focus);
        (Job { tab_index: 3, screens: jobs, padding: 30., raise_order, focus, skipped_external: skipped.then(|| tab.name.clone()) }, fr)
    }
    fn e3_tab(focus: &str) -> crate::core::config::Tab { tab_of(&format!("focus = \"{focus}\"\n{T4_BUILTIN}")) }
    fn e3_run(focus: &str, mem: Option<&str>) -> (Fake, usize) {
        let tab = e3_tab(focus);
        let mut fronts = crate::app::fronts::Fronts::default();
        if let Some(m) = mem { fronts.remember(Some((3, &tab)), Some(m)); }
        let (j, fr) = e3_job(&tab, &mut fronts);
        let f = Fake::new();
        let o = go(&f, &mut Applier::new(), &j);
        assert!(!o.cancelled && o.warnings.is_empty(), "{:?}", o.warnings);
        (f, fr[&(Screen::Builtin, vec![0])])
    }
    #[test] fn e3_f1() {
        let (f, front) = e3_run("muse", None);
        assert_eq!(tail(&f, 4), [t("raise", "slack"), t("raise", "chrome"), t("raise", "muse"), t("focus", "muse")]);
        assert_eq!(front, 0, "앞 앱 = 뮤즈");
    }
    #[test] fn e3_f2() {
        let (f, front) = e3_run("muse", Some("slack"));
        assert_eq!(tail(&f, 4), [t("raise", "muse"), t("raise", "chrome"), t("raise", "slack"), t("focus", "slack")]);
        assert_eq!(f.count("focus", "muse"), 0);
        assert_eq!(front, 1);
        let (g, _) = e3_run("muse", None);
        for a in ["muse", "slack", "chrome"] { assert_eq!(f.set_frames(a), g.set_frames(a), "{a}"); }
        assert_eq!(f.set_frames("muse"), [r(3440., 530., 700., 849.)]);
        assert_eq!(f.set_frames("slack"), [r(3470., 530., 700., 849.)]);
    }
    #[test] fn e3_f3() {
        let (f, _) = e3_run("chrome", None);
        assert_eq!(tail(&f, 4), [t("raise", "slack"), t("raise", "muse"), t("raise", "chrome"), t("focus", "chrome")]);
    }
    #[test] fn e3_f4() {
        let (f, _) = e3_run("chrome", Some("slack"));
        assert_eq!(tail(&f, 4), [t("raise", "muse"), t("raise", "slack"), t("raise", "chrome"), t("focus", "chrome")]);
    }
    fn q1_known(st: &mut Applier) {
        for (a, w, h) in [("slack", 694., 400.), ("chrome", 620., 652.), ("muse", 480., 512.), ("pickle", 375., 600.)] {
            st.min_sizes.insert(a.into(), MinSize { w, h });
        }
    }
    #[test] fn e3_k3_apply() {
        let f = q1(Fake::new());
        let mut st = Applier::new();
        q1_known(&mut st);
        let (j, _) = e3_job(&e3_tab("muse"), &mut crate::app::fronts::Fronts::default());
        let o = go(&f, &mut st, &j);
        assert_eq!(f.set_frames("muse"), [r(3440., 530., 700., 849.)]);
        assert_eq!(f.set_frames("slack"), [r(3470., 530., 700., 849.)]);
        assert_eq!(f.set_frames("chrome"), [r(4170., 530., 622., 849.)]);
        assert!(o.warnings.is_empty(), "{:?}", o.warnings);
    }
    fn k5_job() -> Job {
        let tab = tab_of("focus = \"muse\"\nbuiltin = { layout = \"h_tiles\", children = [{ layout = \"h_accordion\", size = 0.3, children = [{ app = \"muse\" }, { app = \"slack\" }] }, { app = \"chrome\", size = 0.7 }] }");
        e3_job(&tab, &mut crate::app::fronts::Fronts::default()).0
    }
    #[test] fn e3_k5_known_apply() {
        let f = q1(Fake::new());
        let mut st = Applier::new();
        q1_known(&mut st);
        let o = go(&f, &mut st, &k5_job());
        assert_eq!(frame_of(&f, "muse"), r(3440., 530., 694., 849.));
        assert_eq!(frame_of(&f, "slack"), r(3470., 530., 694., 849.));
        assert_eq!(frame_of(&f, "chrome"), r(4164., 530., 628., 849.));
        assert!(o.warnings.iter().any(|w| w.message().starts_with("칸보다 넓음(최소 너비)")), "{:?}", o.warnings);
    }
    #[test] fn e3_k5_unknown_apply() {
        let f = q1(Fake::new());
        let mut st = Applier::new();
        let j = k5_job();
        go(&f, &mut st, &j);
        assert_eq!(frame_of(&f, "muse"), r(3440., 530., 694., 849.));
        assert_eq!(frame_of(&f, "slack"), r(3470., 530., 694., 849.));
        assert_eq!(frame_of(&f, "chrome"), r(4164., 530., 628., 849.));
        f.clear();
        go(&f, &mut st, &j);
        assert_eq!(f.total("set_frame"), 0);
    }
}
