//! 설정 파일 읽기와 검증 (4판 설계 4.4, 3판 R5).
//!
//! 맨 위는 `deny_unknown_fields`로 읽어 오타를 파일 전체 오류로 알린다. `[[tabs]]`는 일반 TOML 값으로
//! 먼저 읽고 탭마다 따로 변환·검증해, 틀린 탭만 빼고 나머지를 쓴다(4.4 구현 제약).

use super::tree::{Dir, Kind, Node};
use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::path::Path;

/// 설정 파일이 없을 때 만드는 기본 설정 (4.4, 3.2).
pub const DEFAULT_TOML: &str = r#"# Pairdesk 설정. 바꾼 뒤 앱을 다시 켜면 적용된다.
accordion_padding = 30     # 쌓기 칸의 띠 너비(pt), 0~100

[apps]
slack  = { macos = "com.tinyspeck.slackmacgap" }
chrome = { macos = "com.google.Chrome" }
muse   = { macos = "com.meta.endo" }
pickle = { macos = "com.pickle.desktop" }

[[tabs]]
name = "Slack – 피클"
hotkey = "Ctrl+Alt+Digit1"
focus = "slack"
builtin = { layout = "h_tiles", children = [
  { app = "slack", size = 0.52 },
  { app = "pickle", size = 0.48 },
] }

[[tabs]]
name = "뮤즈 – 피클"
hotkey = "Ctrl+Alt+Digit2"
focus = "muse"
builtin = { layout = "h_tiles", children = [
  { app = "muse", size = 0.5 },
  { app = "pickle", size = 0.5 },
] }

[[tabs]]
name = "뮤즈 – 크롬"
hotkey = "Ctrl+Alt+Digit3"
focus = "muse"
builtin = { layout = "h_tiles", children = [
  { app = "muse", size = 0.4 },
  { app = "chrome", size = 0.6 },
] }

# (예시) 외장 모니터까지 쓰는 탭. 쓰려면 아래 줄들의 '#'을 지운다.
# [[tabs]]
# name = "뮤즈·Slack – 크롬 / 피클"
# hotkey = "Ctrl+Alt+Digit4"
# focus = "muse"
# builtin = { layout = "h_tiles", children = [
#   { layout = "h_accordion", size = 0.54, children = [{ app = "muse" }, { app = "slack" }] },
#   { app = "chrome", size = 0.46 },
# ] }
# external = { layout = "h_tiles", children = [{ app = "pickle" }] }
"#;

pub const PADDING_DEFAULT: f64 = 30.0;
pub const PADDING_MAX: f64 = 100.0;
pub const MAX_TABS: usize = 9;
pub const MAX_DEPTH: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub apps: BTreeMap<String, AppIds>,
    pub tabs: Vec<Tab>,
    pub accordion_padding: f64,
}

/// 앱 이름 하나의 운영체제별 식별자. macOS는 번들 ID.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AppIds {
    pub macos: Option<String>,
}

/// 탭 하나: 화면별 창 트리. 트리의 앱은 `[apps]`의 앱 이름.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub name: String,
    pub hotkey: String,
    pub focus: String,
    pub builtin: Option<Node>,
    pub external: Option<Node>,
}

impl Config {
    /// 앱 이름(`slack` 등)의 macOS 번들 ID.
    #[cfg(test)]
    pub fn bundle_id(&self, app: &str) -> Option<&str> {
        self.apps.get(app)?.macos.as_deref()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConfigError {
    /// 문법 오류, 맨 위의 알 수 없는 키 등 — 파일 전체를 기본값으로.
    Syntax(String),
    Io(String),
    PaddingOutOfRange,
    NoTabs,
    /// 탭 안의 알 수 없는 키·틀린 값 형식.
    BadTabFormat {
        tab: String,
        detail: String,
    },
    UnknownApp {
        tab: String,
        app: String,
    },
    DuplicateApp {
        tab: String,
        app: String,
    },
    BadNode {
        tab: String,
    },
    BadLayout {
        tab: String,
        layout: String,
    },
    EmptyTiles {
        tab: String,
    },
    BadAccordion {
        tab: String,
    },
    TooDeep {
        tab: String,
    },
    BadSize {
        tab: String,
    },
    BadFocus {
        tab: String,
    },
    NoTree {
        tab: String,
    },
    BadName {
        tab: String,
    },
    BadHotkey {
        tab: String,
    },
    DuplicateHotkey {
        tab: String,
    },
    TooManyTabs {
        tab: String,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(e) => write!(f, "설정 파일 문법 오류 — 기본값 사용: {e}"),
            Self::Io(e) => write!(f, "설정 파일을 읽지 못함 — 기본값 사용: {e}"),
            Self::PaddingOutOfRange => {
                write!(f, "accordion_padding은 0~{PADDING_MAX} — 기본값 사용")
            }
            Self::NoTabs => write!(f, "[[tabs]]가 없음 — 기본값 사용"),
            Self::BadTabFormat { tab, detail } => write!(f, "「{tab}」: 형식 오류 {detail}"),
            Self::UnknownApp { tab, app } => write!(f, "「{tab}」: [apps]에 없는 앱 이름 {app}"),
            Self::DuplicateApp { tab, app } => write!(f, "「{tab}」: 앱 {app}이(가) 두 번 나옴"),
            Self::BadNode { tab } => write!(f, "「{tab}」: 칸마다 app이나 layout 중 하나만"),
            Self::BadLayout { tab, layout } => {
                write!(
                    f,
                    "「{tab}」: layout {layout} — h_tiles, v_tiles, h_accordion, v_accordion 중 하나"
                )
            }
            Self::EmptyTiles { tab } => write!(f, "「{tab}」: tiles에 children이 없음"),
            Self::BadAccordion { tab } => write!(f, "「{tab}」: accordion은 size 없는 앱 2개"),
            Self::TooDeep { tab } => write!(f, "「{tab}」: 칸 중첩은 {MAX_DEPTH}단계까지"),
            Self::BadSize { tab } => write!(f, "「{tab}」: size는 0보다 커야 함"),
            Self::BadFocus { tab } => write!(f, "「{tab}」: focus는 이 탭의 앱이어야 함"),
            Self::NoTree { tab } => write!(f, "「{tab}」: builtin이나 external이 필요함"),
            Self::BadName { tab } => write!(f, "「{tab}」: 탭 이름이 비었거나 앞 탭과 같음"),
            Self::BadHotkey { tab } => write!(f, "「{tab}」: 단축키 형식이 틀림"),
            Self::DuplicateHotkey { tab } => write!(f, "「{tab}」: 앞 탭과 단축키가 겹침"),
            Self::TooManyTabs { tab } => write!(f, "「{tab}」: 탭은 {MAX_TABS}개까지"),
        }
    }
}

/// 읽은 설정과, 그 과정에서 생긴 오류(메뉴에 표시한다).
#[derive(Clone, Debug)]
pub struct Loaded {
    pub config: Config,
    pub errors: Vec<ConfigError>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    accordion_padding: Option<f64>,
    apps: BTreeMap<String, AppIds>,
    tabs: Option<Vec<toml::Value>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTab {
    name: String,
    hotkey: String,
    focus: String,
    builtin: Option<RawNode>,
    external: Option<RawNode>,
}

/// 노드는 평평한 구조체로 읽고 규칙은 변환 뒤 검증한다(untagged enum을 쓰지 않음, 4.4).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawNode {
    app: Option<String>,
    layout: Option<String>,
    children: Option<Vec<RawNode>>,
    size: Option<f64>,
}

fn defaults() -> Config {
    let l = parse(DEFAULT_TOML, |_| true);
    debug_assert!(
        l.errors.is_empty(),
        "기본 설정은 항상 올바르다: {:?}",
        l.errors
    );
    l.config
}

fn fallback(errors: Vec<ConfigError>) -> Loaded {
    Loaded {
        config: defaults(),
        errors,
    }
}

/// 설정 문자열을 읽고 검증한다. `hotkey_ok`는 단축키 문자열이 등록 가능한 형식인지 알려 준다.
pub fn parse(text: &str, hotkey_ok: impl Fn(&str) -> bool) -> Loaded {
    let raw: RawConfig = match toml::from_str(text) {
        Ok(c) => c,
        Err(e) => return fallback(vec![ConfigError::Syntax(e.message().to_string())]),
    };
    let padding = raw.accordion_padding.unwrap_or(PADDING_DEFAULT);
    if !(0.0..=PADDING_MAX).contains(&padding) {
        return fallback(vec![ConfigError::PaddingOutOfRange]);
    }
    let Some(raw_tabs) = raw.tabs.filter(|t| !t.is_empty()) else {
        return fallback(vec![ConfigError::NoTabs]);
    };
    let mut errors = Vec::new();
    let mut tabs: Vec<Tab> = Vec::new();
    let mut hotkeys = HashSet::new();
    for (i, value) in raw_tabs.into_iter().enumerate() {
        let label = tab_label(&value, i);
        match check_tab(&raw.apps, value, &label, &hotkey_ok, &hotkeys, &tabs) {
            Ok(tab) => {
                hotkeys.insert(normalize(&tab.hotkey));
                tabs.push(tab);
            }
            Err(e) => errors.push(e),
        }
    }
    if tabs.is_empty() {
        return fallback(errors);
    }
    Loaded {
        config: Config {
            apps: raw.apps,
            tabs,
            accordion_padding: padding,
        },
        errors,
    }
}

/// 오류 문구에 쓸 탭 이름. 이름을 읽을 수 없으면 "N번째 탭".
fn tab_label(value: &toml::Value, i: usize) -> String {
    match value.get("name").and_then(|n| n.as_str()) {
        Some(n) if !n.trim().is_empty() => n.to_string(),
        _ => format!("{}번째 탭", i + 1),
    }
}

fn normalize(hotkey: &str) -> String {
    hotkey.trim().to_ascii_lowercase()
}

fn check_tab(
    apps: &BTreeMap<String, AppIds>,
    value: toml::Value,
    label: &str,
    hotkey_ok: &impl Fn(&str) -> bool,
    hotkeys: &HashSet<String>,
    earlier: &[Tab],
) -> Result<Tab, ConfigError> {
    let tab = || label.to_string();
    let raw: RawTab = value
        .try_into()
        .map_err(|e: toml::de::Error| ConfigError::BadTabFormat {
            tab: tab(),
            detail: e.message().to_string(),
        })?;
    if earlier.len() >= MAX_TABS {
        return Err(ConfigError::TooManyTabs { tab: tab() });
    }
    if raw.name.trim().is_empty() || earlier.iter().any(|t| t.name == raw.name) {
        return Err(ConfigError::BadName { tab: tab() });
    }
    if raw.builtin.is_none() && raw.external.is_none() {
        return Err(ConfigError::NoTree { tab: tab() });
    }
    let mut seen = Vec::new();
    let mut convert = |n: Option<RawNode>| -> Result<Option<Node>, ConfigError> {
        n.map(|n| {
            // 맨 위 칸의 size는 쓰이지 않지만 적었으면 다른 칸과 같이 검증한다.
            if n.size.is_some_and(|s| s <= 0.0 || !s.is_finite()) {
                return Err(ConfigError::BadSize {
                    tab: label.to_string(),
                });
            }
            node(apps, &n, label, 1, &mut seen).map(normalized)
        })
        .transpose()
    };
    let builtin = convert(raw.builtin)?;
    let external = convert(raw.external)?;
    if !seen.contains(&raw.focus) {
        return Err(ConfigError::BadFocus { tab: tab() });
    }
    if !hotkey_ok(&raw.hotkey) {
        return Err(ConfigError::BadHotkey { tab: tab() });
    }
    if hotkeys.contains(&normalize(&raw.hotkey)) {
        return Err(ConfigError::DuplicateHotkey { tab: tab() });
    }
    Ok(Tab {
        name: raw.name,
        hotkey: raw.hotkey,
        focus: raw.focus,
        builtin,
        external,
    })
}

/// 노드 하나를 검증하며 바꾼다. `depth`는 이 노드가 컨테이너일 때의 중첩 단계(루트 = 1).
fn node(
    apps: &BTreeMap<String, AppIds>,
    n: &RawNode,
    tab: &str,
    depth: usize,
    seen: &mut Vec<String>,
) -> Result<Node, ConfigError> {
    let t = || tab.to_string();
    match (&n.app, &n.layout) {
        (Some(app), None) if n.children.is_none() => {
            if !apps.contains_key(app) {
                return Err(ConfigError::UnknownApp {
                    tab: t(),
                    app: app.clone(),
                });
            }
            if seen.contains(app) {
                return Err(ConfigError::DuplicateApp {
                    tab: t(),
                    app: app.clone(),
                });
            }
            seen.push(app.clone());
            Ok(Node::App(app.clone()))
        }
        (None, Some(layout)) => {
            if depth > MAX_DEPTH {
                return Err(ConfigError::TooDeep { tab: t() });
            }
            let (kind, dir) = match layout.as_str() {
                "h_tiles" => (Kind::Tiles, Dir::H),
                "v_tiles" => (Kind::Tiles, Dir::V),
                "h_accordion" => (Kind::Accordion, Dir::H),
                "v_accordion" => (Kind::Accordion, Dir::V),
                _ => {
                    return Err(ConfigError::BadLayout {
                        tab: t(),
                        layout: layout.clone(),
                    });
                }
            };
            let raw_children = n.children.as_deref().unwrap_or_default();
            if kind == Kind::Accordion
                && (raw_children.len() != 2
                    || raw_children
                        .iter()
                        .any(|c| c.app.is_none() || c.layout.is_some() || c.size.is_some()))
            {
                return Err(ConfigError::BadAccordion { tab: t() });
            }
            if raw_children.is_empty() {
                return Err(ConfigError::EmptyTiles { tab: t() });
            }
            let mut children = Vec::with_capacity(raw_children.len());
            for c in raw_children {
                let size = c.size.unwrap_or(1.0);
                if size <= 0.0 || !size.is_finite() {
                    return Err(ConfigError::BadSize { tab: t() });
                }
                children.push((node(apps, c, tab, depth + 1, seen)?, size));
            }
            Ok(Node::Container {
                kind,
                dir,
                children,
            })
        }
        _ => Err(ConfigError::BadNode { tab: t() }),
    }
}

/// 자식이 하나뿐인 tiles를 그 자식으로 바꾼다. 컨테이너의 size를 자식이 물려받는다(4.4 정규화).
fn normalized(n: Node) -> Node {
    match n {
        Node::App(_) => n,
        Node::Container {
            kind,
            dir,
            children,
        } => {
            let mut children: Vec<(Node, f64)> = children
                .into_iter()
                .map(|(c, s)| (normalized(c), s))
                .collect();
            if kind == Kind::Tiles && children.len() == 1 {
                return children.remove(0).0;
            }
            Node::Container {
                kind,
                dir,
                children,
            }
        }
    }
}

/// 설정 파일을 읽는다. 파일이 없으면 폴더와 기본 설정 파일을 만든다. 있는 파일은 덮어쓰지 않는다.
pub fn load_or_create(path: &Path, hotkey_ok: impl Fn(&str) -> bool) -> Loaded {
    if !path.exists() {
        // 만들지 못해도(권한 등) 기본값으로 계속 동작한다.
        let _ = path.parent().map(fs::create_dir_all);
        let _ = fs::write(path, DEFAULT_TOML);
        return parse(DEFAULT_TOML, hotkey_ok);
    }
    match fs::read_to_string(path) {
        Ok(text) => parse(&text, hotkey_ok),
        Err(e) => fallback(vec![ConfigError::Io(e.kind().to_string())]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn hk(s: &str) -> bool {
        matches!(
            s,
            "Ctrl+Alt+Digit1" | "Ctrl+Alt+Digit2" | "Ctrl+Alt+Digit3" | "Ctrl+Alt+Digit4"
        ) || s.starts_with("Ctrl+Alt+Key")
    }

    fn names(l: &Loaded) -> Vec<&str> {
        l.config.tabs.iter().map(|t| t.name.as_str()).collect()
    }

    const T1: &str = "Slack – 피클";
    const T2: &str = "뮤즈 – 피클";
    const T3: &str = "뮤즈 – 크롬";
    const APPS: &str = "[apps]\nslack = { macos = \"s\" }\nchrome = { macos = \"c\" }\nmuse = { macos = \"m\" }\npickle = { macos = \"p\" }\n";

    fn app(a: &str) -> Node {
        Node::App(a.into())
    }
    fn h(children: Vec<(Node, f64)>) -> Node {
        Node::Container {
            kind: Kind::Tiles,
            dir: Dir::H,
            children,
        }
    }

    /// 올바른 탭 "ok" 뒤에 시험할 탭 "X"를 붙인 설정.
    fn with_tab(body: &str) -> String {
        format!(
            "{APPS}\n[[tabs]]\nname = \"ok\"\nhotkey = \"Ctrl+Alt+Digit1\"\nfocus = \"slack\"\nbuiltin = {{ layout = \"h_tiles\", children = [{{ app = \"slack\" }}, {{ app = \"pickle\" }}] }}\n\n[[tabs]]\nname = \"X\"\nhotkey = \"Ctrl+Alt+Digit2\"\n{body}\n"
        )
    }

    /// 시험할 탭만 빠지고, 그 탭 이름으로 시작하는 오류 하나만 났는지.
    fn rejected(body: &str) -> ConfigError {
        let l = parse(&with_tab(body), hk);
        assert_eq!(names(&l), ["ok"], "{body}");
        assert_eq!(l.errors.len(), 1, "{:?}", l.errors);
        assert!(
            l.errors[0].to_string().starts_with("「X」"),
            "{}",
            l.errors[0]
        );
        l.errors[0].clone()
    }

    /// 자식 하나인 h_tiles로 `n`겹 감싼 muse.
    fn nested(n: usize) -> String {
        format!(
            "{}{{ app = \"muse\" }}{}",
            "{ layout = \"h_tiles\", children = [".repeat(n),
            "] }".repeat(n)
        )
    }

    #[test]
    fn default_tabs_parse() {
        let l = parse(DEFAULT_TOML, hk);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(names(&l), [T1, T2, T3]);
        assert_eq!(l.config.accordion_padding, 30.);
        let t = &l.config.tabs;
        assert_eq!(
            t[0].builtin,
            Some(h(vec![(app("slack"), 0.52), (app("pickle"), 0.48)]))
        );
        assert_eq!(
            t[1].builtin,
            Some(h(vec![(app("muse"), 0.5), (app("pickle"), 0.5)]))
        );
        assert_eq!(
            t[2].builtin,
            Some(h(vec![(app("muse"), 0.4), (app("chrome"), 0.6)]))
        );
        assert!(t.iter().all(|t| t.external.is_none()));
        assert_eq!(
            t.iter().map(|t| t.focus.as_str()).collect::<Vec<_>>(),
            ["slack", "muse", "muse"]
        );
        assert_eq!(
            t.iter().map(|t| t.hotkey.as_str()).collect::<Vec<_>>(),
            ["Ctrl+Alt+Digit1", "Ctrl+Alt+Digit2", "Ctrl+Alt+Digit3"]
        );
        assert_eq!(l.config.bundle_id("pickle"), Some("com.pickle.desktop"));
        assert_eq!(
            l.config.bundle_id("slack"),
            Some("com.tinyspeck.slackmacgap")
        );
        assert_eq!(l.config.bundle_id("chrome"), Some("com.google.Chrome"));
        assert_eq!(l.config.bundle_id("muse"), Some("com.meta.endo"));
    }

    #[test]
    fn example_tab_parses_when_uncommented() {
        let (head, example) = DEFAULT_TOML.split_once("# (예시)").unwrap();
        let example: Vec<&str> = example
            .lines()
            .skip(1)
            .map(|l| l.strip_prefix("# ").unwrap_or(l))
            .collect();
        let text = format!("{head}\n{}", example.join("\n"));
        let l = parse(&text, hk);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        let t = &l.config.tabs[3];
        let acc = Node::Container {
            kind: Kind::Accordion,
            dir: Dir::H,
            children: vec![(app("muse"), 1.), (app("slack"), 1.)],
        };
        assert_eq!(t.builtin, Some(h(vec![(acc, 0.54), (app("chrome"), 0.46)])));
        assert_eq!(
            t.external,
            Some(app("pickle")),
            "자식 하나인 tiles는 정규화"
        );
    }

    #[test]
    fn unknown_app_rejected() {
        let e = rejected("focus = \"slack\"\nbuiltin = { app = \"teams\" }");
        assert_eq!(
            e,
            ConfigError::UnknownApp {
                tab: "X".into(),
                app: "teams".into()
            }
        );
        assert!(e.to_string().contains("teams"));
    }

    #[test]
    fn same_app_twice_in_tab_rejected() {
        let e = rejected(
            "focus = \"slack\"\nbuiltin = { layout = \"h_tiles\", children = [{ app = \"slack\" }, { app = \"slack\" }] }",
        );
        assert_eq!(
            e,
            ConfigError::DuplicateApp {
                tab: "X".into(),
                app: "slack".into()
            }
        );
    }

    #[test]
    fn same_app_across_screens_rejected() {
        let e = rejected(
            "focus = \"slack\"\nbuiltin = { app = \"slack\" }\nexternal = { app = \"slack\" }",
        );
        assert!(matches!(e, ConfigError::DuplicateApp { .. }));
    }

    #[test]
    fn node_with_app_and_layout_rejected() {
        assert!(matches!(
            rejected("focus = \"slack\"\nbuiltin = { app = \"slack\", layout = \"h_tiles\" }"),
            ConfigError::BadNode { .. }
        ));
    }

    #[test]
    fn node_with_neither_rejected() {
        assert!(matches!(
            rejected("focus = \"slack\"\nbuiltin = { size = 1 }"),
            ConfigError::BadNode { .. }
        ));
        assert!(matches!(
            rejected("focus = \"slack\"\nbuiltin = { app = \"slack\", children = [] }"),
            ConfigError::BadNode { .. }
        ));
    }

    #[test]
    fn bad_layout_rejected() {
        let e = rejected(
            "focus = \"slack\"\nbuiltin = { layout = \"grid\", children = [{ app = \"slack\" }] }",
        );
        assert_eq!(
            e,
            ConfigError::BadLayout {
                tab: "X".into(),
                layout: "grid".into()
            }
        );
    }

    #[test]
    fn empty_tiles_rejected() {
        assert!(matches!(
            rejected("focus = \"slack\"\nbuiltin = { layout = \"h_tiles\", children = [] }"),
            ConfigError::EmptyTiles { .. }
        ));
        assert!(matches!(
            rejected("focus = \"slack\"\nbuiltin = { layout = \"v_tiles\" }"),
            ConfigError::EmptyTiles { .. }
        ));
    }

    #[test]
    fn accordion_needs_exactly_two_apps() {
        for children in [
            "[{ app = \"slack\" }]",
            "[{ app = \"slack\" }, { app = \"muse\" }, { app = \"chrome\" }]",
            "[{ app = \"slack\" }, { layout = \"h_tiles\", children = [{ app = \"muse\" }] }]",
        ] {
            let e = rejected(&format!(
                "focus = \"slack\"\nbuiltin = {{ layout = \"h_accordion\", children = {children} }}"
            ));
            assert!(matches!(e, ConfigError::BadAccordion { .. }), "{children}");
        }
    }

    #[test]
    fn accordion_child_size_rejected() {
        let e = rejected(
            "focus = \"slack\"\nbuiltin = { layout = \"v_accordion\", children = [{ app = \"slack\", size = 1 }, { app = \"muse\" }] }",
        );
        assert!(matches!(e, ConfigError::BadAccordion { .. }));
    }

    #[test]
    fn depth_over_4_rejected() {
        let l = parse(
            &with_tab(&format!("focus = \"muse\"\nbuiltin = {}", nested(4))),
            hk,
        );
        assert!(l.errors.is_empty(), "깊이 4는 된다: {:?}", l.errors);
        assert_eq!(
            l.config.tabs[1].builtin,
            Some(app("muse")),
            "자식 하나인 tiles는 모두 정규화"
        );
        assert_eq!(
            rejected(&format!("focus = \"muse\"\nbuiltin = {}", nested(5))),
            ConfigError::TooDeep { tab: "X".into() }
        );
    }

    #[test]
    fn nonpositive_size_rejected() {
        for size in ["0", "-0.5"] {
            let e = rejected(&format!(
                "focus = \"slack\"\nbuiltin = {{ layout = \"h_tiles\", children = [{{ app = \"slack\", size = {size} }}, {{ app = \"muse\" }}] }}"
            ));
            assert!(matches!(e, ConfigError::BadSize { .. }), "{size}");
        }
    }

    #[test] // 코드 리뷰: 맨 위 칸에 적은 size도 검증
    fn root_size_rejected() {
        assert!(matches!(
            rejected("focus = \"slack\"\nbuiltin = { app = \"slack\", size = -1 }"),
            ConfigError::BadSize { .. }
        ));
    }

    #[test]
    fn focus_not_in_tab_rejected() {
        assert_eq!(
            rejected("focus = \"chrome\"\nbuiltin = { app = \"slack\" }"),
            ConfigError::BadFocus { tab: "X".into() }
        );
    }

    #[test]
    fn tab_without_trees_rejected() {
        assert_eq!(
            rejected("focus = \"slack\""),
            ConfigError::NoTree { tab: "X".into() }
        );
    }

    #[test]
    fn unknown_key_in_tab_rejected() {
        let e = rejected(
            "focus = \"slack\"\nbuiltin = { layout = \"h_tiles\", chidren = [{ app = \"slack\" }] }",
        );
        assert!(
            matches!(&e, ConfigError::BadTabFormat { detail, .. } if detail.contains("chidren")),
            "{e:?}"
        );
        assert!(matches!(
            rejected("focus = \"slack\"\nbuiltin = { app = \"slack\" }\ncolor = 1"),
            ConfigError::BadTabFormat { .. }
        ));
    }

    #[test]
    fn empty_or_duplicate_tab_name_rejected() {
        let text = with_tab("focus = \"slack\"\nbuiltin = { app = \"slack\" }")
            .replace("name = \"X\"", "name = \"ok\"");
        let l = parse(&text, hk);
        assert_eq!(
            (names(&l), l.errors.clone()),
            (vec!["ok"], vec![ConfigError::BadName { tab: "ok".into() }])
        );
        let text = with_tab("focus = \"slack\"\nbuiltin = { app = \"slack\" }")
            .replace("name = \"X\"", "name = \" \"");
        assert_eq!(
            parse(&text, hk).errors,
            [ConfigError::BadName {
                tab: "2번째 탭".into()
            }]
        );
    }

    #[test]
    fn duplicate_hotkey_drops_later_tab() {
        let text = with_tab("focus = \"slack\"\nbuiltin = { app = \"slack\" }")
            .replace("\"Ctrl+Alt+Digit2\"", "\"ctrl+alt+digit1\"");
        let l = parse(&text, |s| hk(s) || s == "ctrl+alt+digit1");
        assert_eq!(
            (names(&l), l.errors.clone()),
            (
                vec!["ok"],
                vec![ConfigError::DuplicateHotkey { tab: "X".into() }]
            )
        );
    }

    #[test]
    fn bad_hotkey_rejected() {
        let text = with_tab("focus = \"slack\"\nbuiltin = { app = \"slack\" }")
            .replace("\"Ctrl+Alt+Digit2\"", "\"Ctrl+Alt+\"");
        assert_eq!(
            parse(&text, hk).errors,
            [ConfigError::BadHotkey { tab: "X".into() }]
        );
    }

    #[test]
    fn tenth_tab_dropped() {
        let mut text = APPS.to_string();
        for i in 1..=10 {
            text.push_str(&format!("\n[[tabs]]\nname = \"t{i}\"\nhotkey = \"Ctrl+Alt+Key{i}\"\nfocus = \"slack\"\nbuiltin = {{ app = \"slack\" }}\n"));
        }
        let l = parse(&text, hk);
        assert_eq!(l.config.tabs.len(), 9);
        assert_eq!(l.errors, [ConfigError::TooManyTabs { tab: "t10".into() }]);
    }

    #[test]
    fn syntax_error_uses_defaults() {
        let l = parse("[[tabs]\nname = ", hk);
        assert_eq!(names(&l), [T1, T2, T3]);
        assert!(matches!(l.errors.as_slice(), [ConfigError::Syntax(_)]));
    }

    #[test]
    fn unknown_top_level_key_uses_defaults() {
        let l = parse(
            &DEFAULT_TOML.replace("[apps]", "theme = \"dark\"\n\n[apps]"),
            hk,
        );
        assert_eq!(names(&l), [T1, T2, T3]);
        assert!(
            matches!(l.errors.as_slice(), [ConfigError::Syntax(m)] if m.contains("theme")),
            "{:?}",
            l.errors
        );
    }

    #[test] // Review Focus 1
    fn old_presets_format_falls_back_to_defaults() {
        let old = format!(
            "{APPS}\n[[presets]]\nname = \"a\"\nhotkey = \"Ctrl+Alt+Digit1\"\nleft = \"slack\"\nright = \"pickle\"\nsplit = 0.5\nfocus = \"slack\"\n"
        );
        let l = parse(&old, hk);
        assert_eq!(names(&l), [T1, T2, T3]);
        assert!(
            matches!(l.errors.as_slice(), [ConfigError::Syntax(m)] if m.contains("presets")),
            "{:?}",
            l.errors
        );
    }

    #[test]
    fn padding_out_of_range_uses_defaults() {
        for p in ["-1", "101"] {
            let l = parse(
                &DEFAULT_TOML.replace(
                    "accordion_padding = 30",
                    &format!("accordion_padding = {p}"),
                ),
                hk,
            );
            assert_eq!(
                (names(&l), l.errors.clone()),
                (vec![T1, T2, T3], vec![ConfigError::PaddingOutOfRange]),
                "{p}"
            );
        }
        for (p, v) in [("0", 0.), ("100", 100.)] {
            let l = parse(
                &DEFAULT_TOML.replace(
                    "accordion_padding = 30",
                    &format!("accordion_padding = {p}"),
                ),
                hk,
            );
            assert_eq!((l.config.accordion_padding, l.errors.len()), (v, 0), "{p}");
        }
    }

    #[test]
    fn no_tabs_uses_defaults() {
        let l = parse(APPS, hk);
        assert_eq!(
            (names(&l), l.errors.clone()),
            (vec![T1, T2, T3], vec![ConfigError::NoTabs])
        );
    }

    #[test]
    fn all_tabs_invalid_uses_defaults() {
        let text = DEFAULT_TOML
            .replace("focus = \"slack\"", "focus = \"x\"")
            .replace("focus = \"muse\"", "focus = \"x\"");
        let l = parse(&text, hk);
        assert_eq!(names(&l), [T1, T2, T3]);
        assert_eq!(l.errors.len(), 3);
        assert!(
            l.errors
                .iter()
                .all(|e| matches!(e, ConfigError::BadFocus { .. }))
        );
    }

    #[test]
    fn single_child_tiles_is_flattened_and_inherits_size() {
        let l = parse(
            &with_tab(
                "focus = \"muse\"\nbuiltin = { layout = \"h_tiles\", children = [{ layout = \"v_tiles\", size = 0.7, children = [{ app = \"muse\", size = 5 }] }, { app = \"chrome\", size = 0.3 }] }",
            ),
            hk,
        );
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(
            l.config.tabs[1].builtin,
            Some(h(vec![(app("muse"), 0.7), (app("chrome"), 0.3)]))
        );
    }

    #[test] // 3판 L2-C1, Review Focus 3
    fn missing_dir_creates_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pairdesk").join("config.toml");
        let l = load_or_create(&path, hk);
        assert_eq!(fs::read_to_string(&path).unwrap(), DEFAULT_TOML);
        assert!(l.errors.is_empty());
        assert_eq!(names(&l), [T1, T2, T3]);
    }

    #[test] // 3판 L2-C2, L2-C11 파일은 덮어쓰지 않는다
    fn existing_bad_file_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "not = [valid").unwrap();
        let l = load_or_create(&path, hk);
        assert_eq!(fs::read_to_string(&path).unwrap(), "not = [valid");
        assert_eq!(l.config.tabs.len(), 3);
        assert_eq!(l.errors.len(), 1);
    }
}

#[cfg(test)]
mod eval_stage1 {
    use super::*;
    use crate::app::hotkeys::hotkey_ok as hk;
    const T1: &str = "Slack – 피클";
    const T2: &str = "뮤즈 – 피클";
    const T3: &str = "뮤즈 – 크롬";
    const T2_BUILTIN: &str = "builtin = { layout = \"h_tiles\", children = [\n  { app = \"muse\", size = 0.5 },\n  { app = \"pickle\", size = 0.5 },\n] }";
    fn names(l: &Loaded) -> Vec<String> {
        l.config.tabs.iter().map(|t| t.name.clone()).collect()
    }
    fn t2(builtin: &str) -> String {
        assert!(DEFAULT_TOML.contains(T2_BUILTIN));
        DEFAULT_TOML.replacen(T2_BUILTIN, builtin, 1)
    }
    /// 탭 2만 빠지고 오류 1개(탭 2 이름 포함). 파일 바이트 그대로.
    fn only_t2_dropped(text: &str) -> ConfigError {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, text).unwrap();
        let l = load_or_create(&p, hk);
        assert_eq!(fs::read_to_string(&p).unwrap(), text, "bytes");
        assert_eq!(names(&l), [T1, T3], "{:?}", l.errors);
        assert_eq!(l.errors.len(), 1, "{:?}", l.errors);
        assert!(l.errors[0].to_string().contains(T2), "{}", l.errors[0]);
        l.errors[0].clone()
    }
    fn whole_file_default(text: &str) -> Vec<ConfigError> {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        fs::write(&p, text).unwrap();
        let l = load_or_create(&p, hk);
        assert_eq!(fs::read_to_string(&p).unwrap(), text, "bytes");
        assert_eq!(names(&l), [T1, T2, T3]);
        assert_eq!(l.config, parse(DEFAULT_TOML, hk).config);
        assert!(!l.errors.is_empty());
        l.errors
    }

    #[test]
    fn s1_c1() {
        let e = only_t2_dropped(&t2(
            "builtin = { layout = \"h_tiles\", children = [\n  { app = \"muse\", layout = \"h_tiles\", children = [{ app = \"chrome\" }], size = 0.5 },\n  { app = \"pickle\", size = 0.5 },\n] }",
        ));
        println!("C1: {e}");
    }
    #[test]
    fn s1_c2() {
        only_t2_dropped(&t2(
            "builtin = { layout = \"h_tiles\", children = [\n  { size = 0.5 },\n  { app = \"pickle\", size = 0.5 },\n] }",
        ));
    }
    #[test]
    fn s1_c3() {
        let e = only_t2_dropped(&t2(&T2_BUILTIN.replace("h_tiles", "grid")));
        println!("C3: {e}");
    }
    #[test]
    fn s1_c4() {
        let e = only_t2_dropped(&t2("builtin = { layout = \"h_tiles\", children = [] }"));
        println!("C4: {e}");
    }
    #[test]
    fn s1_c5() {
        let apps = "[apps]\na = { macos = \"a\" }\nb = { macos = \"b\" }\nc = { macos = \"c\" }\nd = { macos = \"d\" }\ne = { macos = \"e\" }\nf = { macos = \"f\" }\n";
        let tab = |name: &str, key: &str, tree: &str| {
            format!(
                "\n[[tabs]]\nname = \"{name}\"\nhotkey = \"Ctrl+Alt+{key}\"\nfocus = \"a\"\nbuiltin = {tree}\n"
            )
        };
        let three = "{ layout = \"h_tiles\", children = [{ app = \"a\" }, { layout = \"v_tiles\", children = [{ app = \"b\" }, { layout = \"h_tiles\", children = [{ app = \"c\" }, { app = \"d\" }] }] }] }";
        let four = "{ layout = \"h_tiles\", children = [{ app = \"a\" }, { layout = \"v_tiles\", children = [{ app = \"b\" }, { layout = \"h_tiles\", children = [{ app = \"c\" }, { layout = \"v_tiles\", children = [{ app = \"d\" }, { app = \"e\" }] }] }] }] }";
        let five = "{ layout = \"h_tiles\", children = [{ app = \"a\" }, { layout = \"v_tiles\", children = [{ app = \"b\" }, { layout = \"h_tiles\", children = [{ app = \"c\" }, { layout = \"v_tiles\", children = [{ app = \"d\" }, { layout = \"h_tiles\", children = [{ app = \"e\" }, { app = \"f\" }] }] }] }] }] }";
        let l = parse(
            &format!(
                "{apps}{}{}",
                tab("three", "Digit1", three),
                tab("other", "Digit2", "{ app = \"a\" }")
            ),
            hk,
        );
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(names(&l), ["three", "other"]);
        let l = parse(
            &format!(
                "{apps}{}{}",
                tab("five", "Digit1", five),
                tab("other", "Digit2", "{ app = \"a\" }")
            ),
            hk,
        );
        assert_eq!(names(&l), ["other"]);
        assert_eq!(l.errors.len(), 1);
        println!("C5: {}", l.errors[0]);
        let l = parse(
            &format!(
                "{apps}{}{}",
                tab("four", "Digit1", four),
                tab("other", "Digit2", "{ app = \"a\" }")
            ),
            hk,
        );
        println!(
            "C5 info: exactly 4 containers -> tabs {:?} errors {:?}",
            names(&l),
            l.errors
        );
    }
    #[test]
    fn s1_c6() {
        let e = only_t2_dropped(&t2(
            "builtin = { layout = \"h_tiles\", chidren = [\n  { app = \"muse\", size = 0.5 },\n  { app = \"pickle\", size = 0.5 },\n] }",
        ));
        assert!(e.to_string().contains("chidren"), "{e}");
    }
    #[test]
    fn s1_c7() {
        only_t2_dropped(&DEFAULT_TOML.replacen(
            "hotkey = \"Ctrl+Alt+Digit2\"",
            "hotkey = \"Ctrl+Alt+Digit2\"\nfcous = \"muse\"",
            1,
        ));
    }
    #[test]
    fn s1_c8() {
        only_t2_dropped(&t2(
            "builtin = { layout = \"h_tiles\", children = [\n  { app = \"muse\", size = 0.5 },\n  { app = \"pickle\", size = \"big\" },\n] }",
        ));
    }
    #[test]
    fn s1_c9() {
        only_t2_dropped(&t2(""));
    }
    #[test]
    fn s1_c10() {
        only_t2_dropped_name_empty();
    }
    fn only_t2_dropped_name_empty() {
        let l = parse(
            &DEFAULT_TOML.replacen(&format!("name = \"{T2}\""), "name = \"\"", 1),
            hk,
        );
        assert_eq!(names(&l), [T1, T3]);
        assert_eq!(l.errors.len(), 1, "{:?}", l.errors);
    }
    #[test]
    fn s1_c11() {
        let l = parse(
            &DEFAULT_TOML.replacen(&format!("name = \"{T3}\""), &format!("name = \"{T1}\""), 1),
            hk,
        );
        assert_eq!(names(&l), [T1, T2]);
        assert_eq!(l.errors.len(), 1);
        assert!(matches!(l.errors[0], ConfigError::BadName { .. }));
    }
    #[test]
    fn s1_c12() {
        let mut text = "[apps]\nslack = { macos = \"s\" }\n".to_string();
        for (i, d) in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]
            .iter()
            .enumerate()
        {
            text.push_str(&format!("\n[[tabs]]\nname = \"t{}\"\nhotkey = \"Ctrl+Alt+Digit{d}\"\nfocus = \"slack\"\nbuiltin = {{ app = \"slack\" }}\n", i + 1));
        }
        let l = parse(&text, hk);
        assert_eq!(
            names(&l),
            (1..=9).map(|i| format!("t{i}")).collect::<Vec<_>>()
        );
        assert_eq!(l.errors, [ConfigError::TooManyTabs { tab: "t10".into() }]);
    }
    #[test]
    fn s1_c13() {
        whole_file_default(&DEFAULT_TOML.replacen("[apps]", "accordian_padding = 30\n\n[apps]", 1));
    }
    #[test]
    fn s1_c14() {
        for p in ["101", "-1"] {
            whole_file_default(&DEFAULT_TOML.replacen(
                "accordion_padding = 30",
                &format!("accordion_padding = {p}"),
                1,
            ));
        }
        for (p, v) in [("0", 0.), ("100", 100.)] {
            let l = parse(
                &DEFAULT_TOML.replacen(
                    "accordion_padding = 30",
                    &format!("accordion_padding = {p}"),
                    1,
                ),
                hk,
            );
            assert!(l.errors.is_empty());
            assert_eq!(l.config.accordion_padding, v);
        }
        let line = DEFAULT_TOML
            .lines()
            .find(|l| l.starts_with("accordion_padding"))
            .unwrap();
        let l = parse(&DEFAULT_TOML.replacen(&format!("{line}\n"), "", 1), hk);
        assert!(l.errors.is_empty());
        assert_eq!(l.config.accordion_padding, 30.);
    }
    #[test]
    fn s1_c15() {
        let apps_only = DEFAULT_TOML.split("[[tabs]]").next().unwrap().to_string();
        assert!(!apps_only.contains("[[tabs]]"));
        whole_file_default(&apps_only);
        let e = whole_file_default(include_str!("testdata/v3_default.toml"));
        println!("C15 v3: {:?}", e);
    }
    #[test]
    fn s1_c16() {
        let tab3 = "builtin = { layout = \"h_tiles\", children = [\n  { app = \"muse\", size = 0.4 },\n  { app = \"chrome\", size = 0.6 },\n] }";
        let text = DEFAULT_TOML.replacen(tab3, "builtin = { layout = \"h_tiles\", children = [ { layout = \"v_tiles\", size = 0.4, children = [{ app = \"muse\", size = 0.9 }] }, { app = \"chrome\", size = 0.6 } ] }", 1);
        assert_ne!(text, DEFAULT_TOML);
        let l = parse(&text, hk);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(
            l.config.tabs[2].builtin,
            Some(Node::Container {
                kind: Kind::Tiles,
                dir: Dir::H,
                children: vec![
                    (Node::App("muse".into()), 0.4),
                    (Node::App("chrome".into()), 0.6)
                ]
            })
        );
        let tab1 = "builtin = { layout = \"h_tiles\", children = [\n  { app = \"slack\", size = 0.52 },\n  { app = \"pickle\", size = 0.48 },\n] }";
        let text = DEFAULT_TOML.replacen(
            tab1,
            "builtin = { layout = \"h_tiles\", children = [ { app = \"slack\" } ] }",
            1,
        );
        assert_ne!(text, DEFAULT_TOML);
        let l = parse(&text, hk);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(l.config.tabs[0].builtin, Some(Node::App("slack".into())));
    }
    #[test]
    fn s1_c17() {
        only_t2_dropped(&t2(
            "builtin = { layout = \"h_tiles\", children = [{ app = \"muse\" }, { layout = \"v_tiles\", children = [{ app = \"pickle\" }, { app = \"muse\" }] }] }",
        ));
    }

    // ---- 01-core 설정 ----
    #[test]
    fn c01_1() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x").join("config.toml");
        let l = load_or_create(&p, hk);
        let text = fs::read_to_string(&p).unwrap();
        assert_eq!(text, DEFAULT_TOML);
        assert!(l.errors.is_empty());
        assert_eq!(l.config.accordion_padding, 30.);
        assert_eq!(l.config.apps.len(), 4);
        assert!(l.config.tabs.iter().all(|t| t.external.is_none()));
        assert!(text.contains("# external = "));
    }
    #[test]
    fn c01_2() {
        whole_file_default("[[tabs]\nname = ");
    }
    #[test]
    fn c01_4() {
        let e = only_t2_dropped(&DEFAULT_TOML.replacen(
            "{ app = \"muse\", size = 0.5 }",
            "{ app = \"teams\", size = 0.5 }",
            1,
        ));
        assert!(e.to_string().contains("teams"));
    }
    #[test]
    fn c01_5() {
        let t = DEFAULT_TOML
            .replacen(
                "{ app = \"slack\", size = 0.52 }",
                "{ app = \"slack\", size = 0.001 }",
                1,
            )
            .replacen(
                "{ app = \"pickle\", size = 0.48 }",
                "{ app = \"pickle\", size = 5.0 }",
                1,
            )
            .replacen("{ app = \"muse\", size = 0.4 }", "{ app = \"muse\" }", 1)
            .replacen(
                "{ app = \"chrome\", size = 0.6 }",
                "{ app = \"chrome\" }",
                1,
            );
        let l = parse(&t, hk);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(names(&l), [T1, T2, T3]);
    }
    #[test]
    fn c01_6() {
        let t = DEFAULT_TOML
            .replacen(
                "{ app = \"slack\", size = 0.52 }",
                "{ app = \"slack\", size = 0 }",
                1,
            )
            .replacen(
                "{ app = \"muse\", size = 0.4 }",
                "{ app = \"muse\", size = -0.5 }",
                1,
            );
        let l = parse(&t, hk);
        assert_eq!(names(&l), [T2]);
        assert_eq!(l.errors.len(), 2);
        assert!(
            l.errors
                .iter()
                .all(|e| matches!(e, ConfigError::BadSize { .. }))
        );
    }
    #[test]
    fn c01_7() {
        let t = DEFAULT_TOML.replacen("focus = \"slack\"", "focus = \"chrome\"", 1);
        let l = parse(&t, hk);
        assert_eq!(names(&l), [T2, T3]);
        assert_eq!(l.errors.len(), 1);
    }
    #[test]
    fn c01_8() {
        let t = DEFAULT_TOML
            .replacen("\"Ctrl+Alt+Digit1\"", "\"Ctrl+Alt+\"", 1)
            .replacen("\"Ctrl+Alt+Digit2\"", "\"Ctrl+Alt+Foo\"", 1);
        let l = parse(&t, hk);
        assert_eq!(names(&l), [T3]);
        assert_eq!(l.errors.len(), 2, "{:?}", l.errors);
        assert!(hk("Ctrl+Alt+Digit1"));
    }
    #[test]
    fn c01_9() {
        let t = DEFAULT_TOML.replacen("\"Ctrl+Alt+Digit3\"", "\"Ctrl+Alt+Digit1\"", 1);
        let l = parse(&t, hk);
        assert_eq!(names(&l), [T1, T2]);
        assert_eq!(l.errors, [ConfigError::DuplicateHotkey { tab: T3.into() }]);
    }
    #[test]
    fn c01_10() {
        only_t2_dropped(&DEFAULT_TOML.replacen(
            "{ app = \"pickle\", size = 0.5 }",
            "{ app = \"muse\", size = 0.5 }",
            1,
        ));
    }
    #[test]
    fn c01_11() {
        let t = DEFAULT_TOML
            .replace("focus = \"slack\"", "focus = \"chrome\"")
            .replace("focus = \"muse\"", "focus = \"slack\"");
        whole_file_default(&t);
    }
}

#[cfg(test)]
mod eval_stage2 {
    use super::*;
    const APPS: &str = "[apps]\nslack = { macos = \"s\" }\nchrome = { macos = \"c\" }\nmuse = { macos = \"m\" }\npickle = { macos = \"p\" }\n";
    fn hk(_: &str) -> bool { true }
    fn cfg(body: &str) -> String {
        format!("{APPS}\n[[tabs]]\nname = \"ok\"\nhotkey = \"Ctrl+Alt+Digit1\"\nfocus = \"slack\"\nbuiltin = {{ app = \"slack\" }}\n\n[[tabs]]\nname = \"X\"\nhotkey = \"Ctrl+Alt+Digit2\"\n{body}\n")
    }
    #[test] fn c1() {
        let l = parse(&cfg("focus = \"muse\"\nbuiltin = { layout = \"h_tiles\", children = [{ app = \"muse\" }, { app = \"chrome\" }] }\nexternal = { layout = \"h_tiles\", children = [{ app = \"chrome\" }] }"), hk);
        let names: Vec<_> = l.config.tabs.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["ok"]);
        assert_eq!(l.errors.len(), 1, "{:?}", l.errors);
        assert!(matches!(l.errors[0], ConfigError::DuplicateApp { .. }), "{:?}", l.errors);
        assert!(l.errors[0].to_string().contains("X"));
    }
    #[test] fn c2() {
        let l = parse(&cfg("focus = \"pickle\"\nexternal = { layout = \"h_tiles\", children = [{ app = \"pickle\" }] }"), hk);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(l.config.tabs.len(), 2);
        assert!(l.config.tabs[1].builtin.is_none() && l.config.tabs[1].external.is_some());
    }
}

#[cfg(test)]
mod eval_stage3 {
    use super::*;
    const APPS: &str = "[apps]\nslack = { macos = \"s\" }\nchrome = { macos = \"c\" }\nmuse = { macos = \"m\" }\npickle = { macos = \"p\" }\n";
    fn hk(_: &str) -> bool { true }
    fn cfg(body: &str) -> String {
        format!("{APPS}\n[[tabs]]\nname = \"ok\"\nhotkey = \"Ctrl+Alt+Digit1\"\nfocus = \"slack\"\nbuiltin = {{ app = \"slack\" }}\n\n[[tabs]]\nname = \"X\"\nhotkey = \"Ctrl+Alt+Digit2\"\n{body}\n")
    }
    fn only_x_dropped(body: &str) -> ConfigError {
        let l = parse(&cfg(body), hk);
        let names: Vec<_> = l.config.tabs.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["ok"], "{body}");
        assert_eq!(l.errors.len(), 1, "{body}: {:?}", l.errors);
        assert!(l.errors[0].to_string().contains("X"));
        l.errors[0].clone()
    }
    #[test] fn s3_c1() {
        only_x_dropped("focus = \"muse\"\nbuiltin = { layout = \"h_accordion\", children = [{ app = \"muse\" }] }");
        only_x_dropped("focus = \"muse\"\nbuiltin = { layout = \"h_accordion\", children = [{ app = \"muse\" }, { app = \"slack\" }, { app = \"chrome\" }] }");
        // (1) 자식 1개를 정규화하지 않음: 탭이 살아남지 않음(위에서 확인) — tiles는 정규화됨을 대조
        let l = parse(&cfg("focus = \"muse\"\nbuiltin = { layout = \"h_tiles\", children = [{ app = \"muse\" }] }"), hk);
        assert_eq!(l.config.tabs.len(), 2);
    }
    #[test] fn s3_c2() {
        only_x_dropped("focus = \"muse\"\nbuiltin = { layout = \"h_accordion\", children = [{ app = \"muse\" }, { layout = \"v_tiles\", children = [{ app = \"pickle\" }, { app = \"chrome\" }] }] }");
    }
    #[test] fn s3_c3() {
        only_x_dropped("focus = \"muse\"\nbuiltin = { layout = \"h_accordion\", children = [{ app = \"muse\", size = 0.5 }, { app = \"slack\" }] }");
        let l = parse(&cfg("focus = \"muse\"\nbuiltin = { layout = \"h_tiles\", children = [{ layout = \"h_accordion\", size = 0.54, children = [{ app = \"muse\" }, { app = \"slack\" }] }, { app = \"chrome\", size = 0.46 }] }"), hk);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(l.config.tabs.len(), 2);
    }
    #[test] fn s3_c4() {
        let (head, ex) = DEFAULT_TOML.split_once("# (예시)").unwrap();
        let ex: Vec<String> = ex.lines().skip(1).map(|l| l.strip_prefix("# ").unwrap_or(l).to_string()).collect();
        let text = format!("{head}\n{}\n", ex.join("\n"));
        let l = parse(&text, crate::app::hotkeys::hotkey_ok);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(l.config.tabs.len(), 4);
        let t = &l.config.tabs[3];
        let acc = Node::Container { kind: Kind::Accordion, dir: Dir::H, children: vec![(Node::App("muse".into()), 1.), (Node::App("slack".into()), 1.)] };
        let b = Node::Container { kind: Kind::Tiles, dir: Dir::H, children: vec![(acc, 0.54), (Node::App("chrome".into()), 0.46)] };
        assert_eq!(t.builtin, Some(b));
        let ext_unnorm = Node::Container { kind: Kind::Tiles, dir: Dir::H, children: vec![(Node::App("pickle".into()), 1.)] };
        assert!(t.external == Some(Node::App("pickle".into())) || t.external == Some(ext_unnorm), "{:?}", t.external);
        assert_eq!(t.focus, "muse");
        assert_eq!(t.hotkey, "Ctrl+Alt+Digit4");
    }
}
