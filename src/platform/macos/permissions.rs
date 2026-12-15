//! 손쉬운 사용 권한 확인·요청 (설계 7절). 메인 스레드에서 부른다.

use objc2_application_services::{AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CFType};
use std::process::Command;

/// 이 앱이 손쉬운 사용 권한을 받았는가.
pub fn is_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// 시스템의 권한 요청 창을 띄운다(이미 받았으면 아무것도 하지 않는다).
pub fn prompt() -> bool {
    let key: &CFString = unsafe { kAXTrustedCheckOptionPrompt };
    let value: &CFType = CFBoolean::new(true);
    let options = CFDictionary::<CFType, CFType>::from_slices(&[key.as_ref()], &[value]);
    unsafe { AXIsProcessTrustedWithOptions(Some(options.as_opaque())) }
}

/// 시스템 설정의 손쉬운 사용 화면을 연다.
pub fn open_settings() {
    let _ = Command::new("/usr/bin/open")
        .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
        .spawn();
}
