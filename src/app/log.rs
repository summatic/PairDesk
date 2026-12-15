//! 적용 기록 로그 (R1). 숫자와 코드만 남기고, 창 제목·내용은 남기지 않으며, 외부로 보내지 않는다.
//! 줄 형식: `시각_ms 걸린시간_ms 탭번호 화면 앱 목표x y w h 실제x y w h 코드` (실제 영역이 없으면 `-`, 화면은 builtin|external).

use crate::core::apply::LogEntry;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

/// 로그 파일 최대 크기. 넘으면 앞쪽을 잘라 최근 절반만 남긴다.
pub const MAX_BYTES: u64 = 1024 * 1024;

pub struct FileLog {
    path: PathBuf,
}

impl FileLog {
    pub fn new(path: PathBuf) -> Self {
        FileLog { path }
    }

    /// `~/Library/Logs/pairdesk/pairdesk.log`
    pub fn default_path() -> Option<PathBuf> {
        Some(dirs::home_dir()?.join("Library/Logs/pairdesk/pairdesk.log"))
    }

    /// 전환 한 번의 기록을 덧붙인다. 쓰지 못해도 앱 동작에는 영향을 주지 않는다.
    pub fn write(&self, ts_ms: u128, elapsed_ms: u128, tab_index: usize, entries: &[LogEntry]) {
        let _ = self.try_write(ts_ms, elapsed_ms, tab_index, entries);
    }

    fn try_write(&self, ts_ms: u128, elapsed_ms: u128, tab_index: usize, entries: &[LogEntry]) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut text = String::new();
        for e in entries {
            let t = e.target;
            let actual = e.actual.map_or("- - - -".to_string(), |a| format!("{} {} {} {}", a.x, a.y, a.w, a.h));
            text.push_str(&format!(
                "{ts_ms} {elapsed_ms} {} {} {} {} {} {} {} {actual} {}\n",
                tab_index + 1,
                e.screen.code(),
                e.app,
                t.x,
                t.y,
                t.w,
                t.h,
                e.code.unwrap_or("ok")
            ));
        }
        OpenOptions::new().create(true).append(true).open(&self.path)?.write_all(text.as_bytes())?;
        if fs::metadata(&self.path)?.len() > MAX_BYTES {
            self.trim()?;
        }
        Ok(())
    }

    /// 최근 절반(줄 단위)만 남긴다.
    fn trim(&self) -> io::Result<()> {
        let bytes = fs::read(&self.path)?;
        let cut = bytes.len().saturating_sub((MAX_BYTES / 2) as usize);
        let start = bytes[cut..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| cut + i + 1);
        fs::write(&self.path, &bytes[start..])
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::apply::{LogEntry, Screen};
    use crate::core::geom::Rect;
    use std::fs;

    fn entries() -> Vec<LogEntry> {
        vec![
            LogEntry { screen: Screen::Builtin, app: "com.tinyspeck.slackmacgap".into(), target: Rect { x: 3440., y: 530., w: 676., h: 849. }, actual: Some(Rect { x: 3440., y: 530., w: 676., h: 849. }), code: None },
            LogEntry { screen: Screen::External, app: "com.pickle.desktop".into(), target: Rect { x: 4116., y: 530., w: 676., h: 849. }, actual: None, code: Some("no_window") },
        ]
    }

    #[test] // R1 줄 형식
    fn writes_one_line_per_app_with_tab_screen_and_numbers_only() {
        let dir = tempfile::tempdir().unwrap();
        let log = FileLog::new(dir.path().join("logs").join("pairdesk.log"));
        log.write(1_700_000_000_123, 42, 0, &entries());
        let text = fs::read_to_string(dir.path().join("logs/pairdesk.log")).unwrap();
        assert_eq!(
            text,
            "1700000000123 42 1 builtin com.tinyspeck.slackmacgap 3440 530 676 849 3440 530 676 849 ok\n\
             1700000000123 42 1 external com.pickle.desktop 4116 530 676 849 - - - - no_window\n"
        );
    }

    #[test] // R1 최근 1 MB만
    fn keeps_only_recent_megabyte() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pairdesk.log");
        let log = FileLog::new(path.clone());
        for i in 0..20_000 {
            log.write(i, 0, 0, &entries());
        }
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.len() as u64 <= MAX_BYTES, "{}", text.len());
        assert!(text.starts_with(|c: char| c.is_ascii_digit()), "잘린 줄로 시작하지 않는다");
        assert!(text.ends_with("no_window\n"));
        assert!(text.contains("19999 0 1 external com.pickle.desktop"));
    }

    #[test] // Review Focus 5
    fn unwritable_path_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("not-a-dir");
        fs::write(&file, "x").unwrap();
        FileLog::new(file.join("pairdesk.log")).write(1, 1, 0, &entries());
    }
}
