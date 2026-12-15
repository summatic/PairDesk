//! 전환 요청 우편함: 가장 최근 요청 하나만 남기고, 새 요청이 오면 진행 중인 전환을 취소한다 (5.1, R8).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

/// 진행 중인 전환이 취소됐는지 알려 준다. 우편함에 새 요청이 들어오면 취소된다.
#[derive(Clone, Debug)]
pub struct CancelToken {
    generation: Arc<AtomicU64>,
    mine: u64,
}

impl CancelToken {
    /// 취소되지 않는 토큰(시험·단발 실행용).
    #[cfg(test)]
    pub fn never() -> Self {
        CancelToken { generation: Arc::new(AtomicU64::new(0)), mine: 0 }
    }

    pub fn is_cancelled(&self) -> bool {
        self.generation.load(Ordering::SeqCst) != self.mine
    }
}

/// 요청 하나만 담는 우편함. 새 요청은 기다리던 요청을 대신하고 진행 중인 전환을 취소한다.
pub struct Mailbox<T> {
    slot: Mutex<Option<T>>,
    ready: Condvar,
    generation: Arc<AtomicU64>,
}

impl<T> Default for Mailbox<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Mailbox<T> {
    pub fn new() -> Self {
        Mailbox { slot: Mutex::new(None), ready: Condvar::new(), generation: Arc::new(AtomicU64::new(0)) }
    }

    pub fn submit(&self, request: T) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        self.generation.fetch_add(1, Ordering::SeqCst);
        *slot = Some(request);
        self.ready.notify_one();
    }

    /// 요청이 올 때까지 기다렸다가 꺼낸다.
    pub fn take(&self) -> (T, CancelToken) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(request) = slot.take() {
                return (request, self.ticket());
            }
            slot = self.ready.wait(slot).unwrap_or_else(|e| e.into_inner());
        }
    }

    #[cfg(test)]
    pub fn try_take(&self) -> Option<(T, CancelToken)> {
        let request = self.slot.lock().unwrap_or_else(|e| e.into_inner()).take()?;
        Some((request, self.ticket()))
    }

    /// 기다리는 요청이 없는가.
    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).is_none()
    }

    /// 지금 세대의 취소 확인표.
    fn ticket(&self) -> CancelToken {
        CancelToken { generation: self.generation.clone(), mine: self.generation.load(Ordering::SeqCst) }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_submit_replaces_pending_and_cancels_running() {
        let m = Mailbox::new();
        m.submit(1);
        let (a, tok_a) = m.try_take().unwrap();
        assert_eq!(a, 1);
        assert!(!tok_a.is_cancelled());
        m.submit(2);
        m.submit(3);
        assert!(tok_a.is_cancelled());
        let (c, tok_c) = m.try_take().unwrap();
        assert_eq!(c, 3, "2는 3으로 바뀌어 시작되지 않는다");
        assert!(!tok_c.is_cancelled());
        assert!(m.try_take().is_none());
    }

    #[test]
    fn take_blocks_until_submit() {
        let m = std::sync::Arc::new(Mailbox::new());
        let m2 = m.clone();
        let h = std::thread::spawn(move || m2.take().0);
        std::thread::sleep(std::time::Duration::from_millis(20));
        m.submit(7);
        assert_eq!(h.join().unwrap(), 7);
    }
}
