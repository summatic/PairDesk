//! accordion 앞 앱 정하기와 기억(4판 3.3, D10). 메모리에만 두고 파일·로그에 남기지 않는다.

use crate::core::apply::Screen;
use crate::core::config::{AppIds, Tab};
use crate::core::tree::{Node, Path, accordions};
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
    /// 포커스 앱이 칸에 있어 앞이 되면 기억도 그 앱으로 맞춘다(검토 M1).
    pub fn resolve(
        &mut self,
        tab_index: usize,
        tab: &Tab,
    ) -> (HashMap<(Screen, Path), usize>, String) {
        let mut fronts = HashMap::new();
        let mut focus = tab.focus.clone();
        for (screen, root) in trees(tab) {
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
    fn tab(c: &Config, i: usize) -> (usize, &Tab) {
        (i, &c.tabs[i])
    }
    fn front_of(f: &mut Fronts, c: &Config, i: usize) -> (usize, String) {
        let (fronts, focus) = f.resolve(i, &c.tabs[i]);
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
        let (fronts, focus) = f.resolve(0, &c.tabs[0]);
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
}
