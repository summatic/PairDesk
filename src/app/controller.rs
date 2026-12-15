//! 탭 전환 흐름(4판 4.5의 1~3, D10, R6). 플랫폼 호출은 `Env`로 받아 메뉴 막대 없이 시험한다.

use super::fronts::{self, Fronts, app_key};
use super::hotkeys::display_label;
use super::state::{MenuState, TabLine, on_outcome};
use crate::core::apply::{Job, LogEntry, Outcome, screens_for_tab};
use crate::core::config::Config;
use crate::core::layout::ScreenInfo;
use crate::core::tree::{self, Node};

/// 메인 스레드에서 부르는 플랫폼 호출.
pub trait Env {
    fn trusted(&mut self) -> bool;
    /// 탭을 바꾸는 순간 맨 앞 앱 번들 ID(한 번). 기억 갱신에만 쓴다(D10).
    fn frontmost_bundle(&mut self) -> Option<String>;
    fn screens(&mut self) -> Vec<ScreenInfo>;
    /// 작업 스레드로 전환 요청을 보낸다(이전 요청은 취소, R8).
    fn submit(&mut self, job: Job);
}

pub struct Controller {
    pub config: Config,
    pub menu: MenuState,
    fronts: Fronts,
}

/// 메뉴에 보이는 앱 이름(설정의 앱 키 → 한국어 이름, 모르면 키 그대로).
pub fn display_name(key: &str) -> String {
    match key {
        "slack" => "Slack".into(),
        "chrome" => "크롬".into(),
        "muse" => "뮤즈".into(),
        "pickle" => "피클".into(),
        other => other.into(),
    }
}

impl Controller {
    /// `hotkeys_ok`는 탭 순서대로 단축키 등록 성공 여부.
    pub fn new(config: Config, config_errors: Vec<String>, hotkeys_ok: Vec<bool>) -> Self {
        let tabs = config
            .tabs
            .iter()
            .zip(hotkeys_ok.iter().chain(std::iter::repeat(&false)))
            .map(|(t, ok)| TabLine {
                name: t.name.clone(),
                hotkey: display_label(&t.hotkey),
                hotkey_ok: *ok,
            })
            .collect();
        let menu = MenuState {
            trusted: true,
            tabs,
            last_applied: None,
            warnings: vec![],
            config_errors,
        };
        Controller {
            config,
            menu,
            fronts: Fronts::default(),
        }
    }

    fn bundle(&self, key: &str) -> String {
        self.config
            .apps
            .get(key)
            .and_then(|a| a.macos.clone())
            .unwrap_or_default()
    }

    fn key_of(&self, bundle: &str) -> String {
        app_key(&self.config.apps, bundle).unwrap_or_else(|| bundle.to_string())
    }

    /// 메뉴를 열 때: 권한만 다시 확인한다(맨 앞 앱은 읽지 않음).
    pub fn menu_opened(&mut self, env: &mut dyn Env) {
        self.menu.trusted = env.trusted();
    }

    /// 단축키·메뉴로 탭 `index`를 고름. 권한이 없으면 중단(✓는 그대로, R6).
    pub fn switch(&mut self, env: &mut dyn Env, index: usize) {
        self.menu.trusted = env.trusted();
        if !self.menu.trusted || index >= self.config.tabs.len() {
            return;
        }
        let front = env
            .frontmost_bundle()
            .and_then(|b| app_key(&self.config.apps, &b));
        let last = self
            .menu
            .last_applied
            .and_then(|i| self.config.tabs.get(i).map(|t| (i, t)));
        self.fronts.remember(last, front.as_deref());
        let tab = &self.config.tabs[index];
        let id = |k: &str| self.bundle(k);
        let (jobs, skipped) = screens_for_tab(tab, &env.screens(), &id);
        let placed: Vec<_> = jobs.iter().map(|j| j.screen).collect();
        let (front_map, focus_key) = self.fronts.resolve(index, tab, &placed);
        let roots: Vec<_> = jobs.iter().map(|j| (j.screen, &j.root)).collect();
        let trees: Vec<&Node> = jobs.iter().map(|j| &j.root).collect();
        let focus = tree::focus_or_first(&trees, &self.bundle(&focus_key)).unwrap_or_default();
        let raise_order = fronts::raise_order(&roots, &front_map, &focus);
        let job = Job {
            tab_index: index,
            screens: jobs,
            padding: self.config.accordion_padding,
            raise_order,
            focus,
            skipped_external: skipped.then(|| tab.name.clone()),
        };
        env.submit(job);
    }

    /// "마지막 탭 다시 맞추기".
    pub fn reapply(&mut self, env: &mut dyn Env) {
        if let Some(i) = self.menu.last_applied {
            self.switch(env, i);
        }
    }

    /// 전환 결과: 메뉴(✓·경고)를 바꾸고, 앱 키로 바꾼 로그 항목을 돌려준다(번들 ID는 로그에 남기지 않음).
    pub fn applied(&mut self, o: &Outcome) -> Vec<LogEntry> {
        let apps = &self.config.apps;
        on_outcome(&mut self.menu, o, &|b| {
            display_name(&app_key(apps, b).unwrap_or_else(|| b.to_string()))
        });
        o.log
            .iter()
            .map(|e| LogEntry {
                app: self.key_of(&e.app),
                ..e.clone()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apply::{LogEntry, Outcome, Screen, Warning};
    use crate::core::geom::Rect;
    use crate::core::layout::ScreenInfo;

    const APPS: &str = "[apps]\nslack = { macos = \"com.tinyspeck.slackmacgap\" }\nchrome = { macos = \"com.google.Chrome\" }\nmuse = { macos = \"com.meta.endo\" }\npickle = { macos = \"com.pickle.desktop\" }\n";
    const T4: &str = "builtin = { layout = \"h_tiles\", children = [{ layout = \"h_accordion\", size = 0.54, children = [{ app = \"muse\" }, { app = \"slack\" }] }, { app = \"chrome\", size = 0.46 }] }";

    /// 탭 0 = Slack–피클(accordion 없음), 탭 1 = 탭 4(focus muse), 탭 2 = 외장 트리만(pickle).
    fn controller() -> Controller {
        let text = format!(
            "{APPS}[[tabs]]\nname = \"Slack – 피클\"\nhotkey = \"Ctrl+Alt+Digit1\"\nfocus = \"slack\"\nbuiltin = {{ layout = \"h_tiles\", children = [{{ app = \"slack\" }}, {{ app = \"pickle\" }}] }}\n\
             [[tabs]]\nname = \"탭 4\"\nhotkey = \"Ctrl+Alt+Digit4\"\nfocus = \"muse\"\n{T4}\n\
             [[tabs]]\nname = \"외장\"\nhotkey = \"Ctrl+Alt+Digit5\"\nfocus = \"pickle\"\nexternal = {{ layout = \"h_tiles\", children = [{{ app = \"pickle\" }}] }}\n"
        );
        let l = crate::core::config::parse(&text, |_| true);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        Controller::new(l.config, vec![], vec![true; 3])
    }

    fn builtin_only() -> Vec<ScreenInfo> {
        let f = Rect {
            x: 0.,
            y: 0.,
            w: 1352.,
            h: 878.,
        };
        vec![ScreenInfo {
            builtin: true,
            frame_cocoa: f,
            visible_cocoa: Rect { h: 849., ..f },
        }]
    }

    #[derive(Default)]
    struct FakeEnv {
        trusted: bool,
        front: Option<String>,
        calls: Vec<&'static str>,
        jobs: Vec<Job>,
    }
    impl Env for FakeEnv {
        fn trusted(&mut self) -> bool {
            self.calls.push("trusted");
            self.trusted
        }
        fn frontmost_bundle(&mut self) -> Option<String> {
            self.calls.push("frontmost");
            self.front.clone()
        }
        fn screens(&mut self) -> Vec<ScreenInfo> {
            self.calls.push("screens");
            builtin_only()
        }
        fn submit(&mut self, job: Job) {
            self.calls.push("submit");
            self.jobs.push(job);
        }
    }
    fn env(front: Option<&str>) -> FakeEnv {
        FakeEnv {
            trusted: true,
            front: front.map(str::to_string),
            ..Default::default()
        }
    }
    fn done(c: &mut Controller, tab: usize) {
        c.applied(&Outcome {
            tab_index: tab,
            cancelled: false,
            warnings: vec![],
            log: vec![],
        });
    }
    fn last_job(e: &FakeEnv) -> &Job {
        e.jobs.last().expect("요청 있음")
    }

    #[test] // S3-L2-D1 (1)~(4), S3-L1-4
    fn frontmost_read_once_before_submit() {
        let mut c = controller();
        let mut e = env(Some("com.meta.endo"));
        c.switch(&mut e, 1);
        assert_eq!(e.calls, ["trusted", "frontmost", "screens", "submit"]);
        e.calls.clear();
        done(&mut c, 1);
        c.reapply(&mut e);
        assert_eq!(e.calls, ["trusted", "frontmost", "screens", "submit"]);
        e.calls.clear();
        c.menu_opened(&mut e);
        assert_eq!(
            e.calls,
            ["trusted"],
            "메뉴를 열기만 하면 맨 앞 앱을 읽지 않는다"
        );
    }

    #[test] // S3-L2-D2·D3: 다른 탭에 갔다 와도 떠날 때 앞 앱이 유지된다
    fn front_app_survives_round_trip() {
        let mut c = controller();
        let mut e = env(Some("com.tinyspeck.slackmacgap"));
        c.switch(&mut e, 1);
        assert_eq!(
            last_job(&e).focus,
            "com.meta.endo",
            "적용한 탭이 없으면 기억 없음 → 포커스 뮤즈"
        );
        done(&mut c, 1);
        c.switch(&mut e, 0); // 맨 앞이 Slack인 채로 탭 1로
        done(&mut c, 0);
        c.switch(&mut e, 1); // 다시 탭 4
        let j = last_job(&e);
        assert_eq!(
            j.focus, "com.tinyspeck.slackmacgap",
            "떠날 때 앞이던 Slack이 앞·포커스"
        );
        assert_eq!(
            j.raise_order.last().map(String::as_str),
            Some("com.tinyspeck.slackmacgap")
        );
    }

    #[test] // S3-L2-D5 (가)(나): 취소·권한 중단은 마지막 적용 탭을 옮기지 않는다
    fn cancelled_or_untrusted_keeps_last_tab() {
        let mut c = controller();
        let mut e = env(Some("com.meta.endo"));
        c.switch(&mut e, 1);
        done(&mut c, 1);
        c.applied(&Outcome {
            tab_index: 0,
            cancelled: true,
            warnings: vec![],
            log: vec![],
        });
        assert_eq!(c.menu.last_applied, Some(1));
        e.trusted = false;
        e.calls.clear();
        c.switch(&mut e, 0);
        assert_eq!(
            e.calls,
            ["trusted"],
            "권한이 없으면 맨 앞 앱도 읽지 않고 요청도 없다"
        );
        assert!(!c.menu.trusted);
        assert_eq!(c.menu.last_applied, Some(1));
        // 그 뒤 맨 앞이 Slack이면 여전히 탭 4의 칸에 기억된다.
        e.trusted = true;
        e.front = Some("com.tinyspeck.slackmacgap".into());
        c.switch(&mut e, 0);
        done(&mut c, 0);
        c.switch(&mut e, 1);
        assert_eq!(last_job(&e).focus, "com.tinyspeck.slackmacgap");
    }

    #[test] // 4.1·S2-L2-S6: 외장 모니터가 없으면 외장 트리만 있는 탭은 빈 요청 + 경고 이름
    fn missing_monitor_job() {
        let mut c = controller();
        let mut e = env(None);
        c.switch(&mut e, 2);
        let j = last_job(&e);
        assert!(j.screens.is_empty() && j.raise_order.is_empty());
        assert_eq!(j.skipped_external.as_deref(), Some("외장"));
    }

    #[test] // S3-L1-5, 02 L1-9·L1-12: 로그에는 앱 키만(번들 ID 없음), 메뉴에는 표시 이름
    fn log_and_menu_use_keys_not_bundle_ids() {
        let mut c = controller();
        let r = Rect {
            x: 0.,
            y: 0.,
            w: 1.,
            h: 1.,
        };
        let o = Outcome {
            tab_index: 0,
            cancelled: false,
            warnings: vec![Warning::NotResponding("com.pickle.desktop".into())],
            log: vec![LogEntry {
                screen: Screen::Builtin,
                app: "com.pickle.desktop".into(),
                target: r,
                actual: None,
                code: Some("not_responding"),
            }],
        };
        let log = c.applied(&o);
        assert_eq!(log[0].app, "pickle");
        assert_eq!(c.menu.warnings, ["피클: 응답 없음"]);
        assert_eq!(c.menu.last_applied, Some(0));
    }

    #[test] // 4.5 순서: Job은 번들 ID로, 기억이 없으면 포커스 칸 안 포커스 앱이 앞
    fn job_uses_bundle_ids() {
        let mut c = controller();
        let mut e = env(None);
        c.switch(&mut e, 1);
        let j = last_job(&e);
        assert_eq!(
            j.raise_order,
            [
                "com.tinyspeck.slackmacgap",
                "com.google.Chrome",
                "com.meta.endo"
            ]
        );
        assert_eq!(j.tab_index, 1);
        assert_eq!(j.screens.len(), 1);
    }
}
