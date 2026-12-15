//! 메뉴에 보일 상태와 메뉴 내용(순수 함수). 실제 메뉴 위젯은 app::mod가 이 목록으로 만든다 (설계 4절, R6, R7).

use crate::core::apply::{Outcome, Warning};

/// 탭 메뉴 줄 하나.
#[derive(Clone, Debug, PartialEq)]
pub struct TabLine {
    pub name: String,
    /// 표시용 단축키(예: ⌃⌥1).
    pub hotkey: String,
    /// 단축키 등록에 성공했는가.
    pub hotkey_ok: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuState {
    pub trusted: bool,
    pub tabs: Vec<TabLine>,
    /// ✓를 붙일 마지막으로 적용한 탭.
    pub last_applied: Option<usize>,
    /// 직전 전환의 경고 문구(앱 이름 포함).
    pub warnings: Vec<String>,
    pub config_errors: Vec<String>,
}

impl MenuState {
    /// 아이콘에 느낌표를 붙일지: 권한이 없거나 직전 전환에 문제가 있으면.
    pub fn alert(&self) -> bool {
        !self.trusted || !self.warnings.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MenuItemSpec {
    Tab { index: usize, label: String, accel: String, checked: bool },
    Reapply { enabled: bool },
    Warning(String),
    OpenPermission,
    OpenConfig,
    Quit,
    Separator,
}

pub const PERMISSION_LABEL: &str = "⚠ 손쉬운 사용 권한 필요…";
pub const REAPPLY_LABEL: &str = "마지막 탭 다시 맞추기";
pub const OPEN_CONFIG_LABEL: &str = "설정 파일 열기";
pub const QUIT_LABEL: &str = "종료";

/// 목업(설계 4절) 순서의 메뉴 내용.
pub fn menu_model(s: &MenuState) -> Vec<MenuItemSpec> {
    let mut items: Vec<MenuItemSpec> = s
        .tabs
        .iter()
        .enumerate()
        .map(|(i, p)| MenuItemSpec::Tab {
            index: i,
            label: format!("{}  {}", i + 1, p.name),
            accel: p.hotkey.clone(),
            checked: s.last_applied == Some(i),
        })
        .collect();
    items.push(MenuItemSpec::Separator);
    items.push(MenuItemSpec::Reapply { enabled: s.last_applied.is_some() });
    items.push(MenuItemSpec::Separator);
    if !s.trusted {
        items.push(MenuItemSpec::OpenPermission);
    }
    items.extend(s.warnings.iter().map(|w| MenuItemSpec::Warning(format!("⚠ {w}"))));
    items.extend(
        s.tabs
            .iter()
            .filter(|p| !p.hotkey_ok)
            .map(|p| MenuItemSpec::Warning(format!("⚠ 단축키 {} 사용 불가 — 다른 앱이 사용 중", p.hotkey))),
    );
    items.extend(s.config_errors.iter().map(|e| MenuItemSpec::Warning(format!("⚠ 설정: {e}"))));
    items.push(MenuItemSpec::OpenConfig);
    items.push(MenuItemSpec::Quit);
    items
}

/// 전환 결과를 반영한다: ✓를 옮기고 경고를 새 목록으로 바꾼다(R6). 취소된 전환은 반영하지 않는다.
pub fn on_outcome(s: &mut MenuState, o: &Outcome, app_name: &dyn Fn(&str) -> String) {
    if o.cancelled {
        return;
    }
    s.last_applied = Some(o.tab_index);
    s.warnings = o.warnings.iter().map(|w| warning_line(w, app_name)).collect();
}

/// 경고 한 줄. 앱 경고는 "앱 이름: 문구", 외장 없음은 탭 이름을 넣은 문장(4판 3.4).
fn warning_line(w: &Warning, app_name: &dyn Fn(&str) -> String) -> String {
    match w {
        Warning::NoExternal(tab) => format!("{} — \"{tab}\"의 외장 트리를 건너뜀", w.message()),
        _ => format!("{}: {}", app_name(w.app()), w.message()),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> MenuState {
        MenuState {
            trusted: true,
            tabs: vec![
                TabLine { name: "Slack – 피클".into(), hotkey: "⌃⌥1".into(), hotkey_ok: true },
                TabLine { name: "뮤즈 – 피클".into(), hotkey: "⌃⌥2".into(), hotkey_ok: true },
                TabLine { name: "뮤즈 – 크롬".into(), hotkey: "⌃⌥3".into(), hotkey_ok: true },
            ],
            last_applied: None,
            warnings: vec![],
            config_errors: vec![],
        }
    }

    fn name(app: &str) -> String {
        match app {
            "com.pickle.desktop" => "피클".into(),
            other => other.into(),
        }
    }

    fn outcome(tab_index: usize, warnings: Vec<Warning>) -> Outcome {
        Outcome { tab_index, cancelled: false, warnings, log: vec![] }
    }

    fn warning_lines(items: &[MenuItemSpec]) -> Vec<String> {
        items.iter().filter_map(|i| if let MenuItemSpec::Warning(t) = i { Some(t.clone()) } else { None }).collect()
    }

    #[test] // 목업: 탭 세 줄, 다시 맞추기, 설정 열기, 종료
    fn default_menu_layout() {
        let items = menu_model(&base());
        assert_eq!(
            items,
            [
                MenuItemSpec::Tab { index: 0, label: "1  Slack – 피클".into(), accel: "⌃⌥1".into(), checked: false },
                MenuItemSpec::Tab { index: 1, label: "2  뮤즈 – 피클".into(), accel: "⌃⌥2".into(), checked: false },
                MenuItemSpec::Tab { index: 2, label: "3  뮤즈 – 크롬".into(), accel: "⌃⌥3".into(), checked: false },
                MenuItemSpec::Separator,
                MenuItemSpec::Reapply { enabled: false },
                MenuItemSpec::Separator,
                MenuItemSpec::OpenConfig,
                MenuItemSpec::Quit,
            ]
        );
        assert!(!base().alert());
    }

    #[test] // R7
    fn reapply_enabled_after_first_apply() {
        let mut s = base();
        on_outcome(&mut s, &outcome(0, vec![]), &name);
        assert!(menu_model(&s).contains(&MenuItemSpec::Reapply { enabled: true }));
    }

    #[test] // 권한 없음: 권한 줄이 경고 맨 앞, 아이콘 느낌표
    fn untrusted_shows_permission_line() {
        let mut s = base();
        s.trusted = false;
        let items = menu_model(&s);
        let sep = items.iter().rposition(|i| *i == MenuItemSpec::Separator).unwrap();
        assert_eq!(items[sep + 1], MenuItemSpec::OpenPermission);
        assert!(s.alert());
    }

    #[test] // R6
    fn checkmark_moves_even_with_warnings_and_warnings_are_named() {
        let mut s = base();
        on_outcome(&mut s, &outcome(1, vec![Warning::NoWindow("com.pickle.desktop".into())]), &name);
        let items = menu_model(&s);
        assert!(matches!(items[1], MenuItemSpec::Tab { checked: true, .. }));
        assert!(matches!(items[0], MenuItemSpec::Tab { checked: false, .. }));
        assert_eq!(warning_lines(&items), ["⚠ 피클: 창을 찾지 못함 — 다른 데스크탑에 있을 수 있음"]);
        assert!(s.alert());
    }

    #[test] // R6
    fn warnings_replaced_each_apply() {
        let mut s = base();
        on_outcome(&mut s, &outcome(1, vec![Warning::Overflow("com.pickle.desktop".into())]), &name);
        on_outcome(&mut s, &outcome(0, vec![]), &name);
        assert!(warning_lines(&menu_model(&s)).is_empty());
        assert!(matches!(menu_model(&s)[0], MenuItemSpec::Tab { checked: true, .. }));
    }

    #[test] // R6: 취소된 전환은 아무것도 바꾸지 않는다
    fn cancelled_outcome_changes_nothing() {
        let mut s = base();
        on_outcome(&mut s, &outcome(0, vec![]), &name);
        let mut o = outcome(2, vec![Warning::NoWindow("x".into())]);
        o.cancelled = true;
        on_outcome(&mut s, &o, &name);
        assert_eq!(s.last_applied, Some(0));
        assert!(s.warnings.is_empty());
    }

    #[test] // L2-1
    fn failed_hotkey_line_and_tab_still_clickable() {
        let mut s = base();
        s.tabs[1].hotkey_ok = false;
        let items = menu_model(&s);
        assert_eq!(warning_lines(&items), ["⚠ 단축키 ⌃⌥2 사용 불가 — 다른 앱이 사용 중"]);
        assert!(matches!(&items[1], MenuItemSpec::Tab { index: 1, .. }));
    }

    #[test] // L2-2
    fn no_hotkey_line_when_all_registered() {
        assert!(warning_lines(&menu_model(&base())).is_empty());
    }

    #[test] // R5: 설정 오류 줄
    fn config_errors_shown() {
        let mut s = base();
        s.config_errors = vec!["「뮤즈 – 피클」: focus는 이 탭의 앱이어야 함".into()];
        assert_eq!(warning_lines(&menu_model(&s)), ["⚠ 설정: 「뮤즈 – 피클」: focus는 이 탭의 앱이어야 함"]);
    }

    #[test] // 4판 3.4, 05 S2-L3-2 문구
    fn no_external_line_names_the_tab() {
        let mut s = base();
        on_outcome(&mut s, &outcome(2, vec![Warning::NoExternal("뮤즈 – 크롬".into())]), &name);
        assert_eq!(warning_lines(&menu_model(&s)), ["⚠ 외장 모니터 없음 — \"뮤즈 – 크롬\"의 외장 트리를 건너뜀"]);
    }
}
