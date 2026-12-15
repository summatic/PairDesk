//! 작업 스레드: 전환 요청을 하나씩 실제 창에 적용한다(3판 5.1, R8). 새 요청은 진행 중인 전환을 취소한다.

use crate::core::apply::{Applier, Job, Outcome, SystemClock};
use crate::core::requests::Mailbox;
use crate::platform::macos::backend::MacBackend;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Instant;

pub struct Worker {
    mailbox: Arc<Mailbox<(Job, Instant, u64)>>,
}

impl Worker {
    /// 스레드를 띄운다. 요청 `seq`가 끝날 때마다 `done(결과, 요청부터 걸린 시간, seq)`을 그 스레드에서 부른다.
    /// 전환 중 패닉하면 결과는 None이고, 다음 요청은 새 Applier로 처리한다(스레드가 죽어 앱이 먹통이 되지 않게).
    pub fn spawn(done: impl Fn(Option<Outcome>, u128, u64) + Send + 'static) -> Self {
        let mailbox = Arc::new(Mailbox::<(Job, Instant, u64)>::new());
        let mb = mailbox.clone();
        std::thread::spawn(move || {
            let mut applier = Applier::new();
            let clock = SystemClock::default();
            loop {
                let ((job, asked, seq), cancel) = mb.take();
                let o = catch_unwind(AssertUnwindSafe(|| applier.apply(&MacBackend, &clock, &cancel, &job))).ok();
                if o.is_none() {
                    applier = Applier::new();
                }
                done(o, asked.elapsed().as_millis(), seq);
            }
        });
        Worker { mailbox }
    }

    pub fn submit(&self, job: Job, seq: u64) {
        self.mailbox.submit((job, Instant::now(), seq));
    }
}
