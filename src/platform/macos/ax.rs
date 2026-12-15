//! macOS 손쉬운 사용(AX) API 얇은 래퍼.
//! 읽는 속성은 하위 역할·위치·크기·최소화·전체 화면·주 창 여부뿐이다. 제목·값·내용을 읽는 함수는 만들지 않는다
//! (`.claude/rules/app-safety.md`).

use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType, CGPoint, CGSize};
use std::ffi::c_void;
use std::ptr::NonNull;

/// AX 호출 하나의 최대 대기 시간(초) (5.1).
pub const MESSAGING_TIMEOUT: f32 = 1.0;

/// AX 호출 실패.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxError {
    /// 시간 초과·완료 불가: 앱이 응답하지 않음.
    NotResponding,
    /// 요소가 사라짐(창 닫힘, 앱 종료).
    Gone,
    /// 속성 값이 없음.
    NoValue,
    /// 손쉬운 사용 권한 없음.
    NotTrusted,
    /// 그 밖의 오류 코드.
    Other(i32),
}

fn check(e: AXError) -> Result<(), AxError> {
    match e {
        AXError::Success => Ok(()),
        AXError::CannotComplete => Err(AxError::NotResponding),
        AXError::InvalidUIElement => Err(AxError::Gone),
        AXError::NoValue | AXError::AttributeUnsupported => Err(AxError::NoValue),
        AXError::APIDisabled => Err(AxError::NotTrusted),
        other => Err(AxError::Other(other.0)),
    }
}

/// 앱이나 창 하나를 가리키는 AX 요소.
#[derive(Clone)]
pub struct Ax(CFRetained<AXUIElement>);

// AX API는 어느 스레드에서 불러도 된다(Apple 문서). 요소 참조는 CF 참조 계수로 관리된다.
unsafe impl Send for Ax {}

impl Ax {
    /// 앱(pid)의 AX 요소. 이 요소와 그 아래 요소의 호출은 1초 안에 끝난다.
    pub fn app(pid: i32) -> Ax {
        let el = unsafe { AXUIElement::new_application(pid) };
        let _ = unsafe { el.set_messaging_timeout(MESSAGING_TIMEOUT) };
        Ax(el)
    }

    fn copy(&self, name: &'static str) -> Result<CFRetained<CFType>, AxError> {
        let mut out: *const CFType = std::ptr::null();
        check(unsafe { self.0.copy_attribute_value(&CFString::from_static_str(name), NonNull::from(&mut out)) })?;
        let ptr = NonNull::new(out as *mut CFType).ok_or(AxError::NoValue)?;
        Ok(unsafe { CFRetained::from_raw(ptr) })
    }

    fn set(&self, name: &'static str, value: &CFType) -> Result<(), AxError> {
        check(unsafe { self.0.set_attribute_value(&CFString::from_static_str(name), value) })
    }

    /// 요소 하나를 가리키는 속성(AXMainWindow, AXFocusedWindow). 값이 없으면 None.
    pub fn element(&self, name: &'static str) -> Result<Option<Ax>, AxError> {
        match self.copy(name) {
            Ok(v) => Ok(v.downcast::<AXUIElement>().ok().map(|e| {
                let _ = unsafe { e.set_messaging_timeout(MESSAGING_TIMEOUT) };
                Ax(e)
            })),
            Err(AxError::NoValue) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// 요소 목록 속성(AXWindows).
    pub fn elements(&self, name: &'static str) -> Result<Vec<Ax>, AxError> {
        let v = match self.copy(name) {
            Ok(v) => v,
            Err(AxError::NoValue) => return Ok(vec![]),
            Err(e) => return Err(e),
        };
        let Ok(array) = v.downcast::<CFArray>() else { return Ok(vec![]) };
        let array: CFRetained<CFArray<CFType>> = unsafe { CFRetained::cast_unchecked(array) };
        Ok(array
            .iter()
            .filter_map(|item| item.downcast::<AXUIElement>().ok())
            .map(|e| {
                let _ = unsafe { e.set_messaging_timeout(MESSAGING_TIMEOUT) };
                Ax(e)
            })
            .collect())
    }

    /// 목록 속성의 항목 수(실험·진단용).
    pub fn count(&self, name: &'static str) -> Result<isize, AxError> {
        let mut n: objc2_core_foundation::CFIndex = 0;
        check(unsafe { self.0.attribute_value_count(&CFString::from_static_str(name), NonNull::from(&mut n)) })?;
        Ok(n)
    }

    /// 속성 값의 CF 형식 이름(실험·진단용). 값 자체는 돌려주지 않는다.
    pub fn type_name(&self, name: &'static str) -> Result<String, AxError> {
        let v = self.copy(name)?;
        let id = objc2_core_foundation::CFGetTypeID(Some(&v));
        let desc = objc2_core_foundation::CFCopyTypeIDDescription(id).map(|d| d.to_string());
        Ok(desc.unwrap_or_default())
    }

    /// 참/거짓 속성(AXMinimized, AXFullScreen, AXMain, AXFrontmost, AXHidden). 값이 없으면 None.
    pub fn bool_attr(&self, name: &'static str) -> Result<Option<bool>, AxError> {
        match self.copy(name) {
            Ok(v) => Ok(v.downcast_ref::<CFBoolean>().map(CFBoolean::as_bool)),
            Err(AxError::NoValue) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn set_bool(&self, name: &'static str, value: bool) -> Result<(), AxError> {
        self.set(name, CFBoolean::new(value))
    }

    /// 창의 하위 역할(예: AXStandardWindow). 제목이 아니라 창 종류다.
    pub fn subrole(&self) -> Result<Option<String>, AxError> {
        match self.copy("AXSubrole") {
            Ok(v) => Ok(v.downcast_ref::<CFString>().map(|s| s.to_string())),
            Err(AxError::NoValue) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn position(&self) -> Result<CGPoint, AxError> {
        let mut p = CGPoint::new(0.0, 0.0);
        self.read_value("AXPosition", AXValueType::CGPoint, NonNull::from(&mut p).cast())?;
        Ok(p)
    }

    pub fn size(&self) -> Result<CGSize, AxError> {
        let mut s = CGSize::new(0.0, 0.0);
        self.read_value("AXSize", AXValueType::CGSize, NonNull::from(&mut s).cast())?;
        Ok(s)
    }

    fn read_value(&self, name: &'static str, ty: AXValueType, out: NonNull<c_void>) -> Result<(), AxError> {
        let v = self.copy(name)?;
        let v = v.downcast_ref::<AXValue>().ok_or(AxError::NoValue)?;
        if unsafe { v.value(ty, out) } { Ok(()) } else { Err(AxError::NoValue) }
    }

    pub fn set_position(&self, p: CGPoint) -> Result<(), AxError> {
        let mut p = p;
        let v = unsafe { AXValue::new(AXValueType::CGPoint, NonNull::from(&mut p).cast()) }.ok_or(AxError::Other(0))?;
        self.set("AXPosition", &v)
    }

    pub fn set_size(&self, s: CGSize) -> Result<(), AxError> {
        let mut s = s;
        let v = unsafe { AXValue::new(AXValueType::CGSize, NonNull::from(&mut s).cast()) }.ok_or(AxError::Other(0))?;
        self.set("AXSize", &v)
    }

    /// 창을 같은 앱 안에서 맨 앞으로(AXRaise).
    pub fn raise(&self) -> Result<(), AxError> {
        check(unsafe { self.0.perform_action(&CFString::from_static_str("AXRaise")) })
    }
}
