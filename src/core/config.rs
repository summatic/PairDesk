//! 설정 파일 읽기와 검증 (설계 6.5, R5).

use serde::Deserialize;
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs;
use std::path::Path;

/// 설정 파일이 없을 때 만드는 기본 설정 (설계 6.5).
pub const DEFAULT_TOML: &str = r#"# Pairdesk 설정. 바꾼 뒤 앱을 다시 켜면 적용된다.
[apps]
slack  = { macos = "com.tinyspeck.slackmacgap" }
chrome = { macos = "com.google.Chrome" }
muse   = { macos = "com.meta.endo" }
pickle = { macos = "com.pickle.desktop" }

[[presets]]
name = "Slack – 피클"
hotkey = "Ctrl+Alt+Digit1"
left = "slack"
right = "pickle"
split = 0.52
focus = "slack"

[[presets]]
name = "뮤즈 – 피클"
hotkey = "Ctrl+Alt+Digit2"
left = "muse"
right = "pickle"
split = 0.5
focus = "muse"

[[presets]]
name = "뮤즈 – 크롬"
hotkey = "Ctrl+Alt+Digit3"
left = "muse"
right = "chrome"
split = 0.4
focus = "muse"
"#;

pub const SPLIT_MIN: f64 = 0.2;
pub const SPLIT_MAX: f64 = 0.8;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Config {
    pub apps: BTreeMap<String, AppIds>,
    #[serde(default)]
    pub presets: Vec<Preset>,
}

/// 앱 이름 하나의 운영체제별 식별자. macOS는 번들 ID.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct AppIds {
    pub macos: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Preset {
    pub name: String,
    pub hotkey: String,
    pub left: String,
    pub right: String,
    pub split: f64,
    pub focus: String,
}

impl Config {
    /// 앱 이름(`slack` 등)의 macOS 번들 ID.
    pub fn bundle_id(&self, app: &str) -> Option<&str> {
        self.apps.get(app)?.macos.as_deref()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConfigError {
    Syntax(String),
    Io(String),
    UnknownApp { preset: String, app: String },
    SplitOutOfRange { preset: String },
    SameAppBothSides { preset: String },
    BadFocus { preset: String },
    BadHotkey { preset: String },
    DuplicateHotkey { preset: String },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(e) => write!(f, "설정 파일 문법 오류 — 기본값 사용: {e}"),
            Self::Io(e) => write!(f, "설정 파일을 읽지 못함 — 기본값 사용: {e}"),
            Self::UnknownApp { preset, app } => write!(f, "「{preset}」: [apps]에 없는 앱 이름 {app}"),
            Self::SplitOutOfRange { preset } => write!(f, "「{preset}」: split은 {SPLIT_MIN}~{SPLIT_MAX}"),
            Self::SameAppBothSides { preset } => write!(f, "「{preset}」: 왼쪽과 오른쪽이 같은 앱"),
            Self::BadFocus { preset } => write!(f, "「{preset}」: focus는 left나 right 앱이어야 함"),
            Self::BadHotkey { preset } => write!(f, "「{preset}」: 단축키 형식이 틀림"),
            Self::DuplicateHotkey { preset } => write!(f, "「{preset}」: 앞 프리셋과 단축키가 겹침"),
        }
    }
}

/// 읽은 설정과, 그 과정에서 생긴 오류(메뉴에 표시한다).
#[derive(Clone, Debug)]
pub struct Loaded {
    pub config: Config,
    pub errors: Vec<ConfigError>,
}

fn defaults() -> Config {
    toml::from_str(DEFAULT_TOML).expect("기본 설정은 항상 올바르다")
}

/// 설정 문자열을 읽고 R5 규칙으로 검증한다. `hotkey_ok`는 단축키 문자열이 등록 가능한 형식인지 알려 준다.
pub fn parse(text: &str, hotkey_ok: impl Fn(&str) -> bool) -> Loaded {
    let raw: Config = match toml::from_str(text) {
        Ok(c) => c,
        Err(e) => return Loaded { config: defaults(), errors: vec![ConfigError::Syntax(e.message().to_string())] },
    };
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    let mut presets = Vec::new();
    for p in raw.presets.iter() {
        match check(&raw, p, &hotkey_ok, &seen) {
            Ok(()) => {
                seen.insert(normalize(&p.hotkey));
                presets.push(p.clone());
            }
            Err(e) => errors.push(e),
        }
    }
    if presets.is_empty() {
        return Loaded { config: defaults(), errors };
    }
    Loaded { config: Config { apps: raw.apps, presets }, errors }
}

fn normalize(hotkey: &str) -> String {
    hotkey.trim().to_ascii_lowercase()
}

fn check(cfg: &Config, p: &Preset, hotkey_ok: &impl Fn(&str) -> bool, seen: &HashSet<String>) -> Result<(), ConfigError> {
    let preset = || p.name.clone();
    for app in [&p.left, &p.right] {
        if cfg.bundle_id(app).is_none() {
            return Err(ConfigError::UnknownApp { preset: preset(), app: app.clone() });
        }
    }
    if p.left == p.right {
        return Err(ConfigError::SameAppBothSides { preset: preset() });
    }
    if !(SPLIT_MIN..=SPLIT_MAX).contains(&p.split) {
        return Err(ConfigError::SplitOutOfRange { preset: preset() });
    }
    if p.focus != p.left && p.focus != p.right {
        return Err(ConfigError::BadFocus { preset: preset() });
    }
    if !hotkey_ok(&p.hotkey) {
        return Err(ConfigError::BadHotkey { preset: preset() });
    }
    if seen.contains(&normalize(&p.hotkey)) {
        return Err(ConfigError::DuplicateHotkey { preset: preset() });
    }
    Ok(())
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
        Err(e) => Loaded { config: defaults(), errors: vec![ConfigError::Io(e.kind().to_string())] },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn hk(s: &str) -> bool {
        matches!(s, "Ctrl+Alt+Digit1" | "Ctrl+Alt+Digit2" | "Ctrl+Alt+Digit3" | "Ctrl+Alt+Digit9")
    }

    fn names(l: &Loaded) -> Vec<&str> {
        l.config.presets.iter().map(|p| p.name.as_str()).collect()
    }

    /// 기본 설정에서 `n`번째(1부터) 프리셋의 `key = ...` 줄을 바꾼다.
    fn tweak(n: usize, key: &str, value: &str) -> String {
        let mut count = 0;
        DEFAULT_TOML
            .lines()
            .map(|line| {
                if line == "[[presets]]" {
                    count += 1;
                }
                if count == n && line.starts_with(&format!("{key} =")) {
                    format!("{key} = {value}")
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    const P1: &str = "Slack – 피클";
    const P2: &str = "뮤즈 – 피클";
    const P3: &str = "뮤즈 – 크롬";

    #[test] // L2-C3
    fn default_is_valid_with_three_presets() {
        let l = parse(DEFAULT_TOML, hk);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(names(&l), [P1, P2, P3]);
        let p = &l.config.presets;
        assert_eq!((p[0].left.as_str(), p[0].right.as_str(), p[0].split, p[0].focus.as_str()), ("slack", "pickle", 0.52, "slack"));
        assert_eq!((p[1].left.as_str(), p[1].right.as_str(), p[1].split, p[1].focus.as_str()), ("muse", "pickle", 0.5, "muse"));
        assert_eq!((p[2].left.as_str(), p[2].right.as_str(), p[2].split, p[2].focus.as_str()), ("muse", "chrome", 0.4, "muse"));
        assert_eq!(p.iter().map(|p| p.hotkey.as_str()).collect::<Vec<_>>(), ["Ctrl+Alt+Digit1", "Ctrl+Alt+Digit2", "Ctrl+Alt+Digit3"]);
        assert_eq!(l.config.bundle_id("pickle"), Some("com.pickle.desktop"));
        assert_eq!(l.config.bundle_id("slack"), Some("com.tinyspeck.slackmacgap"));
        assert_eq!(l.config.bundle_id("chrome"), Some("com.google.Chrome"));
        assert_eq!(l.config.bundle_id("muse"), Some("com.meta.endo"));
    }

    #[test] // L2-C2
    fn syntax_error_uses_defaults_and_reports() {
        let l = parse("[[presets]\nname = ", hk);
        assert_eq!(names(&l), [P1, P2, P3]);
        assert!(matches!(l.errors.as_slice(), [ConfigError::Syntax(_)]));
    }

    #[test] // L2-C4
    fn unknown_app_drops_only_that_preset() {
        let l = parse(&tweak(2, "left", "\"teams\""), hk);
        assert_eq!(names(&l), [P1, P3]);
        assert_eq!(l.errors, [ConfigError::UnknownApp { preset: P2.into(), app: "teams".into() }]);
        assert!(l.errors[0].to_string().contains(P2) && l.errors[0].to_string().contains("teams"));
    }

    #[test] // L2-C5
    fn split_bounds_are_inclusive() {
        let l = parse(&tweak(3, "split", "0.8").replace("split = 0.5\n", "split = 0.2\n"), hk);
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        assert_eq!(l.config.presets.len(), 3);
    }

    #[test] // L2-C6
    fn split_out_of_range_dropped() {
        let text = tweak(1, "split", "0.19");
        let text = text.replace("split = 0.4", "split = 0.81");
        let l = parse(&text, hk);
        assert_eq!(names(&l), [P2]);
        assert_eq!(l.errors.len(), 2);
    }

    #[test] // L2-C7
    fn focus_must_be_left_or_right() {
        let l = parse(&tweak(1, "focus", "\"chrome\""), hk);
        assert_eq!(names(&l), [P2, P3]);
        assert_eq!(l.errors, [ConfigError::BadFocus { preset: P1.into() }]);
    }

    #[test] // L2-C8
    fn bad_hotkey_dropped() {
        let text = tweak(1, "hotkey", "\"Ctrl+Alt+\"");
        let text = text.replace("\"Ctrl+Alt+Digit2\"", "\"Ctrl+Alt+Foo\"");
        let l = parse(&text, hk);
        assert_eq!(names(&l), [P3]);
        assert_eq!(l.errors.len(), 2);
        assert!(l.errors.iter().all(|e| matches!(e, ConfigError::BadHotkey { .. })));
    }

    #[test] // L2-C9, R5 뒤에 나온 프리셋을 뺀다
    fn duplicate_hotkey_drops_later_preset() {
        let l = parse(&tweak(3, "hotkey", "\"Ctrl+Alt+Digit1\""), hk);
        assert_eq!(names(&l), [P1, P2]);
        assert_eq!(l.errors, [ConfigError::DuplicateHotkey { preset: P3.into() }]);
    }

    #[test] // L2-C10
    fn same_app_both_sides_dropped() {
        let l = parse(&tweak(2, "right", "\"muse\""), hk);
        assert_eq!(names(&l), [P1, P3]);
        assert_eq!(l.errors, [ConfigError::SameAppBothSides { preset: P2.into() }]);
    }

    #[test] // L2-C11
    fn all_invalid_falls_back_to_defaults() {
        let text = DEFAULT_TOML.replace("split = 0.52", "split = 0.9").replace("split = 0.5", "split = 0.9").replace("split = 0.4", "split = 0.9");
        let l = parse(&text, hk);
        assert_eq!(names(&l), [P1, P2, P3]);
        assert_eq!(l.errors.len(), 3);
    }

    #[test] // L2-C1, Review Focus 3
    fn missing_dir_creates_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pairdesk").join("config.toml");
        let l = load_or_create(&path, hk);
        assert_eq!(fs::read_to_string(&path).unwrap(), DEFAULT_TOML);
        assert!(l.errors.is_empty());
        assert_eq!(names(&l), [P1, P2, P3]);
    }

    #[test] // L2-C2, L2-C11 파일은 덮어쓰지 않는다
    fn existing_bad_file_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "not = [valid").unwrap();
        let l = load_or_create(&path, hk);
        assert_eq!(fs::read_to_string(&path).unwrap(), "not = [valid");
        assert_eq!(l.config.presets.len(), 3);
        assert_eq!(l.errors.len(), 1);
    }
}
