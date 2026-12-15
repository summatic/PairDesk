//! accordion 앞 앱 정하기와 기억(4판 3.3, D10). 메모리에만 두고 파일·로그에 남기지 않는다.

use crate::core::apply::Screen;
use crate::core::config::{AppIds, Tab};
use crate::core::tree::{self, Node, Path, accordions};
use std::collections::{BTreeMap, HashMap};

/// (탭 번호, 화면, accordion 경로) → 기억한 앞 앱 키.
#[derive(Default)]
pub struct Fronts {
    memory: HashMap<(usize, Screen, Path), String>,
}

fn trees(tab: &Tab) -> impl Iterator<Item = (Screen, &Node)> {
    [
        (Screen::Builtin, &tab.builtin),
        (Screen::External, &tab.external),
    ]
    .into_iter()
    .filter_map(|(s, n)| n.as_ref().map(|n| (s, n)))
}

impl Fronts {
    /// 탭을 바꾸거나 다시 맞추기 직전에 한 번 부른다. 맨 앞 앱(앱 키)이 마지막으로 적용한 탭의
    /// accordion에 있으면 그 칸의 앞 앱으로 기억한다. 그 밖의 경우는 아무것도 바꾸지 않는다.
    pub fn remember(&mut self, last_tab: Option<(usize, &Tab)>, frontmost_app: Option<&str>) {
        let (Some((i, tab)), Some(front)) = (last_tab, frontmost_app) else {
            return;
        };
        for (screen, root) in trees(tab) {
            for (path, pair) in accordions(root) {
                if pair.iter().any(|a| a == front) {
                    self.memory.insert((i, screen, path), front.to_string());
                }
            }
        }
    }

    /// 이번 전환의 accordion별 앞 앱 번호(0|1)와 최종 포커스 앱(3.3 규칙 1~3).
    /// `placed`는 이번에 놓이는 화면(외장 모니터가 없어 건너뛴 트리는 빼고, 4.1).
    /// 포커스 앱이 칸에 있어 앞이 되면 기억도 그 앱으로 맞춘다(검토 M1).
    /// 메인 스레드에서 전환 요청을 만들 때 부른다(`Fronts`는 동기화하지 않음).
    pub fn resolve(
        &mut self,
        tab_index: usize,
        tab: &Tab,
        placed: &[Screen],
    ) -> (HashMap<(Screen, Path), usize>, String) {
        let mut fronts = HashMap::new();
        let mut focus = tab.focus.clone();
        // 한 탭에 같은 앱은 한 번뿐이라(설정 검증) 포커스 앱은 칸 하나에만 있고, 아래에서 많아야 한 번 바뀐다.
        for (screen, root) in trees(tab).filter(|(s, _)| placed.contains(s)) {
            for (path, pair) in accordions(root) {
                let key = (tab_index, screen, path.clone());
                let focus_in = pair.iter().position(|a| *a == tab.focus);
                let front = match self
                    .memory
                    .get(&key)
                    .and_then(|m| pair.iter().position(|a| a == m))
                {
                    Some(k) => {
                        if focus_in.is_some() {
                            focus = pair[k].clone();
                        }
                        k
                    }
                    None => match focus_in {
                        Some(k) => {
                            self.memory.insert(key, pair[k].clone());
                            k
                        }
                        None => 0,
                    },
                };
                fronts.insert((screen, path), front);
            }
        }
        (fronts, focus)
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.memory.is_empty()
    }
}

/// 앞으로 가져오기 순서(`tree::raise_order`). `roots`는 전환 요청의 화면 순서 그대로(화면, 트리)이고,
/// 트리 순서 번호가 아니라 화면 종류로 `resolve`의 앞 앱을 찾는다(건너뛴 화면이 있으면 번호가 밀림).
pub fn raise_order(
    roots: &[(Screen, &Node)],
    fronts: &HashMap<(Screen, Path), usize>,
    focus: &str,
) -> Vec<String> {
    let trees: Vec<&Node> = roots.iter().map(|(_, n)| *n).collect();
    tree::raise_order(
        &trees,
        &|si, p| fronts.get(&(roots[si].0, p.clone())).copied().unwrap_or(0),
        focus,
    )
}

/// 맨 앞 앱 번들 ID → 설정의 앱 키. 설정에 없는 앱(Pairdesk 자신 포함)은 없음(기억하지 않음).
pub fn app_key(apps: &BTreeMap<String, AppIds>, bundle: &str) -> Option<String> {
    apps.iter()
        .find(|(_, ids)| ids.macos.as_deref() == Some(bundle))
        .map(|(k, _)| k.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apply::Screen;
    use crate::core::config::{Config, Tab, parse};

    const APPS: &str = "[apps]\nslack = { macos = \"com.tinyspeck.slackmacgap\" }\nchrome = { macos = \"com.google.Chrome\" }\nmuse = { macos = \"com.meta.endo\" }\npickle = { macos = \"pickle\" }\n";
    const T4: &str = "builtin = { layout = \"h_tiles\", children = [{ layout = \"h_accordion\", size = 0.54, children = [{ app = \"muse\" }, { app = \"slack\" }] }, { app = \"chrome\", size = 0.46 }] }";

    /// 탭 0 = 탭 1(accordion 없음), 탭 1 = 탭 4(focus muse), 탭 2 = 탭 4와 같은 트리(focus chrome), 탭 3 = 탭 4와 같은 트리·같은 포커스.
    fn config() -> Config {
        let text = format!(
            "{APPS}[[tabs]]\nname = \"1\"\nhotkey = \"Ctrl+Alt+Digit1\"\nfocus = \"slack\"\nbuiltin = {{ layout = \"h_tiles\", children = [{{ app = \"slack\" }}, {{ app = \"pickle\" }}] }}\n\
             [[tabs]]\nname = \"4\"\nhotkey = \"Ctrl+Alt+Digit4\"\nfocus = \"muse\"\n{T4}\n\
             [[tabs]]\nname = \"4c\"\nhotkey = \"Ctrl+Alt+Digit6\"\nfocus = \"chrome\"\n{T4}\n\
             [[tabs]]\nname = \"5\"\nhotkey = \"Ctrl+Alt+Digit5\"\nfocus = \"muse\"\n{T4}\n"
        );
        let l = parse(&text, |_| true);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        l.config
    }
    const BOTH: [Screen; 2] = [Screen::Builtin, Screen::External];
    fn tab(c: &Config, i: usize) -> (usize, &Tab) {
        (i, &c.tabs[i])
    }
    fn front_of(f: &mut Fronts, c: &Config, i: usize) -> (usize, String) {
        let (fronts, focus) = f.resolve(i, &c.tabs[i], &BOTH);
        assert_eq!(fronts.len(), 1);
        (fronts[&(Screen::Builtin, vec![0])], focus)
    }

    #[test] // 3.3 규칙 2, S3-L2-F1
    fn default_front_is_focus_in_cell() {
        let c = config();
        assert_eq!(front_of(&mut Fronts::default(), &c, 1), (0, "muse".into()));
    }

    #[test] // 3.3 규칙 1, S3-L2-F2, D3
    fn remembered_front_wins_and_focus_follows() {
        let c = config();
        let mut f = Fronts::default();
        f.remember(Some(tab(&c, 1)), Some("slack"));
        assert_eq!(front_of(&mut f, &c, 1), (1, "slack".into()));
    }

    #[test] // 3.3 규칙 3, S3-L2-F3·F4
    fn focus_outside_cell_uses_memory_or_first() {
        let c = config();
        let mut f = Fronts::default();
        assert_eq!(front_of(&mut f, &c, 2), (0, "chrome".into()));
        f.remember(Some(tab(&c, 2)), Some("slack"));
        assert_eq!(front_of(&mut f, &c, 2), (1, "chrome".into()));
    }

    #[test] // 검토 M1: 포커스가 앞이 되면 기억도 포커스로
    fn focus_front_is_remembered() {
        let c = config();
        let mut f = Fronts::default();
        f.remember(Some(tab(&c, 1)), Some("slack"));
        f.remember(Some(tab(&c, 1)), Some("muse"));
        assert_eq!(front_of(&mut f, &c, 1), (0, "muse".into()));
        // 기억 없는 탭 4c(focus chrome)는 첫 앱이 앞이고 기억은 그대로 비어 있다.
        let mut g = Fronts::default();
        front_of(&mut g, &c, 2);
        assert!(g.is_empty());
        front_of(&mut g, &c, 1);
        assert!(!g.is_empty(), "포커스가 칸에 있어 앞이 되면 기억한다");
    }

    #[test] // S3-L2-D4 (2)(3)(4)
    fn frontmost_not_in_accordion_ignored() {
        let c = config();
        let mut f = Fronts::default();
        f.remember(Some(tab(&c, 1)), Some("slack"));
        for front in [Some("chrome"), Some("pickle"), None] {
            f.remember(Some(tab(&c, 1)), front);
        }
        assert_eq!(front_of(&mut f, &c, 1), (1, "slack".into()));
    }

    #[test] // S3-L2-D2·D3
    fn remember_uses_last_applied_tab_only() {
        let c = config();
        let mut f = Fronts::default();
        f.remember(None, Some("slack"));
        assert_eq!(
            front_of(&mut f, &c, 1),
            (0, "muse".into()),
            "적용한 탭이 없으면 기억 없음"
        );
        f.remember(Some(tab(&c, 1)), Some("slack"));
        f.remember(Some(tab(&c, 0)), Some("slack"));
        assert_eq!(
            front_of(&mut f, &c, 1),
            (1, "slack".into()),
            "탭 1에는 accordion이 없어 탭 4 기억 그대로"
        );
    }

    #[test] // S3-L2-D5 (다)
    fn memory_is_per_tab_and_path() {
        let c = config();
        let mut f = Fronts::default();
        f.remember(Some(tab(&c, 1)), Some("slack"));
        assert_eq!(
            front_of(&mut f, &c, 3),
            (0, "muse".into()),
            "같은 트리라도 탭 번호가 다르면 따로"
        );
        assert_eq!(
            front_of(&mut Fronts::default(), &c, 1),
            (0, "muse".into()),
            "새 상태 객체는 비어 있다"
        );
    }

    #[test]
    fn external_accordion_is_keyed_by_screen() {
        let text = format!(
            "{APPS}[[tabs]]\nname = \"e\"\nhotkey = \"Ctrl+Alt+Digit7\"\nfocus = \"chrome\"\nbuiltin = {{ layout = \"h_tiles\", children = [{{ app = \"chrome\" }}] }}\nexternal = {{ layout = \"v_accordion\", children = [{{ app = \"muse\" }}, {{ app = \"slack\" }}] }}\n"
        );
        let c = parse(&text, |_| true).config;
        let mut f = Fronts::default();
        f.remember(Some((0, &c.tabs[0])), Some("slack"));
        let (fronts, focus) = f.resolve(0, &c.tabs[0], &BOTH);
        assert_eq!(fronts.get(&(Screen::External, vec![])), Some(&1));
        assert_eq!(focus, "chrome");
    }

    #[test] // S3-L2-D4 (3)(4): 설정에 없는 앱·Pairdesk 자신은 앱 키 없음
    fn bundle_to_app_key() {
        let c = config();
        assert_eq!(
            app_key(&c.apps, "com.tinyspeck.slackmacgap").as_deref(),
            Some("slack")
        );
        assert_eq!(app_key(&c.apps, "com.apple.TextEdit"), None);
        assert_eq!(app_key(&c.apps, "com.hanseok.pairdesk"), None);
    }

    fn ext_tab(focus: &str) -> Config {
        let text = format!(
            "{APPS}[[tabs]]\nname = \"e\"\nhotkey = \"Ctrl+Alt+Digit7\"\nfocus = \"{focus}\"\nbuiltin = {{ layout = \"h_tiles\", children = [{{ app = \"chrome\" }}, {{ layout = \"h_accordion\", children = [{{ app = \"pickle\" }}, {{ app = \"slack\" }}] }}] }}\nexternal = {{ layout = \"v_accordion\", children = [{{ app = \"muse\" }}, {{ app = \"slack2\" }}] }}\n"
        );
        let text = text.replace(
            "pickle = { macos = \"pickle\" }\n",
            "pickle = { macos = \"pickle\" }\nslack2 = { macos = \"s2\" }\n",
        );
        let l = parse(&text, |_| true);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        l.config
    }

    #[test] // Task 4 리뷰 Important 1: 건너뛴 화면의 칸은 정하지도 기억하지도 않는다
    fn skipped_screen_is_not_resolved() {
        let c = ext_tab("muse");
        let mut f = Fronts::default();
        f.remember(Some((0, &c.tabs[0])), Some("slack2"));
        let (fronts, focus) = f.resolve(0, &c.tabs[0], &[Screen::Builtin]);
        assert_eq!(
            fronts.keys().map(|k| k.0).collect::<Vec<_>>(),
            [Screen::Builtin]
        );
        assert_eq!(
            focus, "muse",
            "놓이지 않는 칸의 기억이 포커스를 바꾸지 않는다"
        );
        let mut g = Fronts::default();
        g.resolve(0, &c.tabs[0], &[Screen::Builtin]);
        assert!(g.is_empty(), "놓이지 않는 칸에 포커스 기억을 쓰지 않는다");
    }

    #[test] // Task 4 리뷰 Important 6: 칸이 여럿이면 기억은 칸마다 따로
    fn two_accordions_remembered_separately() {
        let c = ext_tab("chrome");
        let mut f = Fronts::default();
        f.remember(Some((0, &c.tabs[0])), Some("slack2"));
        let (fronts, _) = f.resolve(0, &c.tabs[0], &BOTH);
        assert_eq!(fronts[&(Screen::External, vec![])], 1);
        assert_eq!(fronts[&(Screen::Builtin, vec![1])], 0);
    }

    #[test] // Task 4 리뷰 Important 2: Job 화면 순서 번호 → (화면, 경로) 앞 앱
    fn raise_order_maps_screen_positions() {
        let c = ext_tab("chrome");
        let mut f = Fronts::default();
        f.remember(Some((0, &c.tabs[0])), Some("slack2"));
        let (fronts, focus) = f.resolve(0, &c.tabs[0], &[Screen::External]);
        assert_eq!(focus, "chrome");
        let ext = c.tabs[0].external.as_ref().unwrap();
        // 외장 트리만 놓일 때 그 트리는 순서 번호 0이지만 External 기억(앞 = slack2)으로 찾아야 한다:
        // 뒤 앱 muse 먼저, 그다음 앞 앱 slack2.
        assert_eq!(
            raise_order(&[(Screen::External, ext)], &fronts, "chrome"),
            ["muse", "slack2"]
        );
    }
}

#[cfg(test)]
mod eval_stage3 {
    use super::*;
    use crate::core::config::{Config, DEFAULT_TOML, load_or_create, parse};

    /// 기본 탭 1~3 + 탭 4(내장만) + 탭 5(탭 4와 같은 트리, focus chrome, ⌃⌥5). 번호는 0부터.
    fn text() -> String {
        let t4 = "builtin = { layout = \"h_tiles\", children = [{ layout = \"h_accordion\", size = 0.54, children = [{ app = \"muse\" }, { app = \"slack\" }] }, { app = \"chrome\", size = 0.46 }] }";
        format!("{DEFAULT_TOML}\n[[tabs]]\nname = \"t4\"\nhotkey = \"Ctrl+Alt+Digit4\"\nfocus = \"muse\"\n{t4}\n\n[[tabs]]\nname = \"t5\"\nhotkey = \"Ctrl+Alt+Digit5\"\nfocus = \"chrome\"\n{t4}\n")
    }
    fn cfg() -> Config {
        let l = parse(&text(), |_| true);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(l.config.tabs.len(), 5);
        l.config
    }
    const T1: usize = 0;
    const T4: usize = 3;
    const T5: usize = 4;
    fn key(c: &Config, bundle: &str) -> Option<String> { app_key(&c.apps, bundle) }
    /// 단축키 처리 흉내: 맨 앞 앱 읽기 → remember(마지막 적용 탭) → resolve(새 탭). 마지막 적용 탭을 갱신.
    fn press(f: &mut Fronts, c: &Config, last: &mut Option<usize>, bundle: &str, to: usize) -> (usize, String) {
        let k = key(c, bundle);
        f.remember(last.map(|i| (i, &c.tabs[i])), k.as_deref());
        let (fr, focus) = f.resolve(to, &c.tabs[to], &[Screen::Builtin, Screen::External]);
        *last = Some(to);
        (fr.get(&(Screen::Builtin, vec![0])).copied().unwrap_or(usize::MAX), focus)
    }
    fn mem(f: &Fronts, tab: usize) -> Option<&str> { f.memory.get(&(tab, Screen::Builtin, vec![0])).map(|s| s.as_str()) }
    const SLACK: &str = "com.tinyspeck.slackmacgap";

    #[test] fn s3_d2() {
        let c = cfg();
        let mut f = Fronts::default();
        let mut last = None;
        assert!(f.is_empty());
        assert_eq!(press(&mut f, &c, &mut last, SLACK, T4), (0, "muse".into()));
    }
    #[test] fn s3_d3() {
        let c = cfg();
        let mut f = Fronts::default();
        let mut last = None;
        press(&mut f, &c, &mut last, "com.meta.endo", T4);
        press(&mut f, &c, &mut last, SLACK, T1);
        assert_eq!(mem(&f, T4), Some("slack"));
        assert_eq!(press(&mut f, &c, &mut last, SLACK, T4), (1, "slack".into()));
        assert_eq!(mem(&f, T4), Some("slack"));
    }
    #[test] fn s3_d4() {
        let c = cfg();
        // (1)
        let mut f = Fronts::default();
        let mut last = None;
        press(&mut f, &c, &mut last, "x", T4);
        assert_eq!(mem(&f, T4), Some("muse"));
        assert_eq!(press(&mut f, &c, &mut last, SLACK, T4), (1, "slack".into()));
        assert_eq!(mem(&f, T4), Some("slack"));
        // (2)(3)(4)
        for b in ["com.google.Chrome", "com.apple.TextEdit", "com.hanseok.pairdesk"] {
            let mut f = Fronts::default();
            let mut last = None;
            press(&mut f, &c, &mut last, "x", T4);
            assert_eq!(mem(&f, T4), Some("muse"));
            let k = key(&c, b);
            f.remember(Some((T4, &c.tabs[T4])), k.as_deref());
            assert_eq!(mem(&f, T4), Some("muse"), "{b}");
            assert_eq!(f.memory.len(), 1, "{b}");
        }
    }
    #[test] fn s3_d5_c() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        std::fs::write(&p, text()).unwrap();
        let before = std::fs::read(&p).unwrap();
        let c = load_or_create(&p, |_| true).config;
        let mut f = Fronts::default();
        let mut last = None;
        press(&mut f, &c, &mut last, "x", T4);
        press(&mut f, &c, &mut last, SLACK, T4);
        assert_eq!(mem(&f, T4), Some("slack"));
        // 탭 5는 기억을 나눠 쓰지 않음
        assert_eq!(mem(&f, T5), None);
        assert_eq!(press(&mut f, &c, &mut last, "x", T5), (0, "chrome".into()));
        // (다) 새 상태 객체
        let g = Fronts::default();
        assert!(g.is_empty());
        assert_eq!(std::fs::read(&p).unwrap(), before);
    }
}
