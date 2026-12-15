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
    fn submit(&mut self, job: Job, seq: u64);
}

pub struct Controller {
    pub config: Config,
    pub menu: MenuState,
    fronts: Fronts,
    /// 마지막으로 보낸 요청 번호와, 결과(성공·실패)가 돌아온 마지막 요청 번호.
    submitted: u64,
    finished: u64,
}

/// 작업 스레드가 전환 중 멈췄을 때 메뉴 경고 줄.
pub const FAILED_LINE: &str = "전환 중 내부 오류 — 다시 눌러 주세요";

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
            submitted: 0,
            finished: 0,
        }
    }

    fn bundle(&self, key: &str) -> String {
        self.config
            .apps
            .get(key)
            .and_then(|a| a.macos.clone())
            .unwrap_or_default()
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
        // 보낸 전환이 아직 끝나지 않았으면 맨 앞 앱은 그 전환이 올린 앱일 수 있으므로 기억하지 않는다(리뷰 S1).
        if self.finished == self.submitted {
            self.fronts.remember(last, front.as_deref());
        }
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
        self.submitted += 1;
        env.submit(job, self.submitted);
    }

    /// "마지막 탭 다시 맞추기".
    pub fn reapply(&mut self, env: &mut dyn Env) {
        if let Some(i) = self.menu.last_applied {
            self.switch(env, i);
        }
    }

    /// 작업 스레드가 요청 `seq`를 처리하다 멈춤: ✓는 그대로 두고 경고만 띄운다.
    pub fn failed(&mut self, seq: u64) {
        self.finished = self.finished.max(seq);
        self.menu.warnings = vec![FAILED_LINE.into()];
    }

    /// 전환 결과: 메뉴(✓·경고)를 바꾸고, 앱 키로 바꾼 로그 항목을 돌려준다(번들 ID는 로그에 남기지 않음).
    pub fn applied(&mut self, o: &Outcome, seq: u64) -> Vec<LogEntry> {
        self.finished = self.finished.max(seq);
        let apps = &self.config.apps;
        on_outcome(&mut self.menu, o, &|b| {
            display_name(&app_key(apps, b).unwrap_or_else(|| b.to_string()))
        });
        o.log
            .iter()
            .map(|e| LogEntry {
                // 설정에 없는 번들 ID는 로그에 남기지 않는다(app-safety).
                app: app_key(&self.config.apps, &e.app).unwrap_or_else(|| "?".into()),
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
        seqs: Vec<u64>,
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
        fn submit(&mut self, job: Job, seq: u64) {
            self.calls.push("submit");
            self.jobs.push(job);
            self.seqs.push(seq);
        }
    }
    fn env(front: Option<&str>) -> FakeEnv {
        FakeEnv {
            trusted: true,
            front: front.map(str::to_string),
            ..Default::default()
        }
    }
    /// 마지막으로 보낸 요청이 끝남.
    fn done(c: &mut Controller, e: &FakeEnv, tab: usize) {
        let seq = *e.seqs.last().expect("보낸 요청");
        c.applied(
            &Outcome {
                tab_index: tab,
                cancelled: false,
                warnings: vec![],
                log: vec![],
            },
            seq,
        );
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
        done(&mut c, &e, 1);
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
        done(&mut c, &e, 1);
        c.switch(&mut e, 0); // 맨 앞이 Slack인 채로 탭 1로
        done(&mut c, &e, 0);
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
        done(&mut c, &e, 1);
        c.applied(
            &Outcome {
                tab_index: 0,
                cancelled: true,
                warnings: vec![],
                log: vec![],
            },
            0,
        );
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
        done(&mut c, &e, 0);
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
        let log = c.applied(&o, 0);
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

    #[test] // 리뷰 S1: 전환이 끝나기 전에 다시 누르면, 코드가 올린 앱을 기억하지 않는다(D10 "떠날 때")
    fn no_memory_while_switch_in_flight() {
        let mut c = controller();
        let mut e = env(None);
        c.switch(&mut e, 1);
        done(&mut c, &e, 1);
        e.front = Some("com.meta.endo".into()); // 사용자가 뮤즈를 앞에 두고 탭 1로
        c.switch(&mut e, 0);
        e.front = Some("com.tinyspeck.slackmacgap".into()); // 탭 1 전환이 Slack을 올리는 중에 다시 탭 4
        c.switch(&mut e, 1);
        assert_eq!(last_job(&e).focus, "com.meta.endo", "전환 중 맨 앞 앱은 기억하지 않는다");
        done(&mut c, &e, 1);
        e.front = Some("com.tinyspeck.slackmacgap".into());
        c.switch(&mut e, 1); // 끝난 뒤에는 다시 기억한다
        assert_eq!(last_job(&e).focus, "com.tinyspeck.slackmacgap");
    }

    #[test] // 리뷰 S2: 작업 스레드가 전환에 실패하면 경고를 띄우고 ✓는 그대로
    fn worker_failure_warns() {
        let mut c = controller();
        let mut e = env(None);
        c.switch(&mut e, 1);
        done(&mut c, &e, 1);
        c.switch(&mut e, 0);
        c.failed(*e.seqs.last().unwrap());
        assert_eq!(c.menu.last_applied, Some(1));
        assert_eq!(c.menu.warnings, [FAILED_LINE]);
        assert!(c.menu.alert());
        e.front = Some("com.tinyspeck.slackmacgap".into());
        c.switch(&mut e, 1);
        assert_eq!(last_job(&e).focus, "com.tinyspeck.slackmacgap", "실패 뒤에도 기억은 다시 동작");
    }

    // ---- 평가자 시험(Task 6 판정, _workspace/11) ----
    fn cancelled(c: &mut Controller, tab: usize, seq: u64) {
        c.applied(&Outcome { tab_index: tab, cancelled: true, warnings: vec![], log: vec![] }, seq);
    }

    #[test] // 03 L2-1·L2-2 전체 사슬: 등록기 → Controller::new → menu_model
    fn eval6_hotkey_fail_chain() {
        use crate::app::hotkeys::{Registrar, register_all};
        use crate::app::state::{MenuItemSpec, menu_model};
        struct R(Option<&'static str>, u32);
        impl Registrar for R {
            fn register(&mut self, h: &str) -> Option<u32> {
                if Some(h) == self.0 {
                    return None;
                }
                self.1 += 1;
                Some(self.1)
            }
        }
        for (fail, n) in [(Some("Ctrl+Alt+Digit2"), 1usize), (None, 0)] {
            let l = crate::core::config::parse(crate::core::config::DEFAULT_TOML, |_| true);
            assert!(l.errors.is_empty());
            let hk: Vec<String> = l.config.tabs.iter().map(|t| t.hotkey.clone()).collect();
            let hk: Vec<&str> = hk.iter().map(String::as_str).collect();
            let ids = register_all(&mut R(fail, 0), &hk);
            let c = Controller::new(l.config, vec![], ids.iter().map(Option::is_some).collect());
            let items = menu_model(&c.menu);
            let warns: Vec<String> =
                items.iter().filter_map(|i| if let MenuItemSpec::Warning(t) = i { Some(t.clone()) } else { None }).collect();
            let hw: Vec<&String> = warns.iter().filter(|w| w.contains("단축키")).collect();
            assert_eq!(hw.len(), n, "{warns:?}");
            if n == 1 {
                assert_eq!(hw[0], "⚠ 단축키 ⌃⌥2 사용 불가 — 다른 앱이 사용 중");
                assert!(ids[0].is_some() && ids[2].is_some() && ids[1].is_none());
            }
            let tabs: Vec<usize> =
                items.iter().filter_map(|i| if let MenuItemSpec::Tab { index, .. } = i { Some(*index) } else { None }).collect();
            assert_eq!(tabs, [0, 1, 2]);
        }
    }

    #[test] // S3-L2-D1: 단축키·메뉴 탭 줄(둘 다 switch)·다시 맞추기는 submit 전에 한 번, 메뉴 열기·결과 처리 중 0회
    fn eval6_d1_calls() {
        let mut c = controller();
        let mut e = env(Some("com.tinyspeck.slackmacgap"));
        c.switch(&mut e, 1);
        done(&mut c, &e, 1);
        e.calls.clear();
        for step in 0..3 {
            match step {
                0 => c.switch(&mut e, 0),
                1 => c.switch(&mut e, 1),
                _ => c.reapply(&mut e),
            }
            assert_eq!(e.calls.iter().filter(|x| **x == "frontmost").count(), 1, "step {step}: {:?}", e.calls);
            let fi = e.calls.iter().position(|x| *x == "frontmost").unwrap();
            let si = e.calls.iter().position(|x| *x == "submit").unwrap();
            assert!(fi < si);
            e.calls.clear();
            done(&mut c, &e, if step == 0 { 0 } else { 1 });
            cancelled(&mut c, 1, 0);
            assert!(e.calls.is_empty(), "결과 처리 중 호출 없음");
        }
        c.menu_opened(&mut e);
        assert!(!e.calls.contains(&"frontmost"));
        e.calls.clear();
        e.trusted = false;
        c.reapply(&mut e);
        assert_eq!(e.calls, ["trusted"], "권한이 없으면 다시 맞추기도 읽지 않음");
    }

    #[test] // S3-L2-D5 (가), 2026-12-15 바뀐 기준: 취소 뒤 다른 전환이 진행 중이면 기억하지 않음
    fn eval6_d5_ga() {
        let mut c = controller();
        let mut e = env(Some("com.meta.endo"));
        c.switch(&mut e, 1);
        done(&mut c, &e, 1);
        e.front = Some("com.google.Chrome".into());
        c.switch(&mut e, 0); // 탭 1 요청
        c.switch(&mut e, 2); // 탭 2 요청이 탭 1 요청을 취소
        cancelled(&mut c, 0, e.seqs[1]);
        assert_eq!(c.menu.last_applied, Some(1));
        e.front = Some("com.tinyspeck.slackmacgap".into());
        c.switch(&mut e, 2); // 탭 2 요청은 아직 진행 중 → 기억하지 않음
        done(&mut c, &e, 2);
        e.front = None;
        c.switch(&mut e, 1);
        assert_eq!(last_job(&e).focus, "com.meta.endo", "탭 4 기억 = 뮤즈 그대로");
    }

    #[test] // S3-L2-D5 (나): 권한 중단 뒤에도 마지막 적용 탭 = 4
    fn eval6_d5_na() {
        let mut c = controller();
        let mut e = env(Some("com.meta.endo"));
        c.switch(&mut e, 1);
        done(&mut c, &e, 1);
        e.trusted = false;
        e.front = Some("com.google.Chrome".into());
        c.switch(&mut e, 0);
        assert_eq!(c.menu.last_applied, Some(1));
        assert_eq!(e.jobs.len(), 1);
        e.trusted = true;
        e.front = Some("com.tinyspeck.slackmacgap".into());
        c.switch(&mut e, 2);
        done(&mut c, &e, 2);
        e.front = None;
        c.switch(&mut e, 1);
        assert_eq!(last_job(&e).focus, "com.tinyspeck.slackmacgap");
        assert_eq!(last_job(&e).raise_order.last().map(String::as_str), Some("com.tinyspeck.slackmacgap"));
    }

    #[test] // S3-L1-5: 맨 앞 앱 번들 ID(설정에 없는 앱 포함)는 Job·메뉴로 새지 않음
    fn eval6_front_bundle_not_leaked() {
        let mut c = controller();
        let mut e = env(Some("com.apple.TextEdit"));
        c.switch(&mut e, 1);
        done(&mut c, &e, 1);
        c.switch(&mut e, 0);
        assert!(!format!("{:?}", last_job(&e)).contains("TextEdit"));
        assert!(!format!("{:?}", crate::app::state::menu_model(&c.menu)).contains("TextEdit"));
    }
}
