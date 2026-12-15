//! 단축키 문자열 확인·표시와 등록 (설계 6.5, R9). 실제 등록기는 global-hotkey, 테스트는 가짜 등록기.

use global_hotkey::hotkey::HotKey;
use std::str::FromStr;

/// 단축키 등록기. 성공하면 단축키 ID, 실패하면 None.
pub trait Registrar {
    fn register(&mut self, hotkey: &str) -> Option<u32>;
}

/// 등록할 수 있는 형식의 단축키 문자열인가.
pub fn hotkey_ok(s: &str) -> bool {
    HotKey::from_str(s).is_ok()
}

/// "Ctrl+Alt+Digit1" → "⌃⌥1".
pub fn display_label(s: &str) -> String {
    s.split('+')
        .map(|part| match part.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "⌃".to_string(),
            "alt" | "option" => "⌥".to_string(),
            "shift" => "⇧".to_string(),
            "cmd" | "command" | "super" | "meta" => "⌘".to_string(),
            _ => {
                let p = part.trim();
                p.strip_prefix("Digit").or_else(|| p.strip_prefix("Key")).unwrap_or(p).to_string()
            }
        })
        .collect()
}

/// 단축키를 모두 등록하고, 각각의 ID(실패하면 None)를 같은 순서로 돌려준다.
pub fn register_all(r: &mut dyn Registrar, hotkeys: &[&str]) -> Vec<Option<u32>> {
    hotkeys.iter().map(|h| r.register(h)).collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    struct FakeRegistrar {
        fail: &'static str,
        registered: Vec<String>,
    }
    impl Registrar for FakeRegistrar {
        fn register(&mut self, hotkey: &str) -> Option<u32> {
            if hotkey == self.fail {
                return None;
            }
            self.registered.push(hotkey.into());
            Some(self.registered.len() as u32)
        }
    }

    #[test]
    fn default_hotkeys_are_valid_and_bad_ones_are_not() {
        for h in ["Ctrl+Alt+Digit1", "Ctrl+Alt+Digit2", "Ctrl+Alt+Digit3"] {
            assert!(hotkey_ok(h), "{h}");
        }
        for h in ["Ctrl+Alt+", "Ctrl+Alt+Foo", ""] {
            assert!(!hotkey_ok(h), "{h}");
        }
    }

    #[test]
    fn labels_use_mac_symbols() {
        assert_eq!(display_label("Ctrl+Alt+Digit1"), "⌃⌥1");
        assert_eq!(display_label("Shift+Cmd+KeyK"), "⇧⌘K");
    }

    #[test] // L2-1, R9
    fn register_all_reports_each_failure() {
        let mut r = FakeRegistrar { fail: "Ctrl+Alt+Digit2", registered: vec![] };
        let ids = register_all(&mut r, &["Ctrl+Alt+Digit1", "Ctrl+Alt+Digit2", "Ctrl+Alt+Digit3"]);
        assert_eq!(ids, [Some(1), None, Some(2)]);
        assert_eq!(r.registered, ["Ctrl+Alt+Digit1", "Ctrl+Alt+Digit3"]);
    }
}
