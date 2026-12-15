//! 작업 스레드: 전환 요청을 하나씩 실제 창에 적용한다(3판 5.1, R8). 새 요청은 진행 중인 전환을 취소한다.

use crate::core::apply::{Applier, Job, Outcome, SystemClock};
use crate::core::requests::Mailbox;
use crate::platform::macos::backend::MacBackend;
use std::sync::Arc;
use std::time::Instant;

pub struct Worker {
    mailbox: Arc<Mailbox<(Job, Instant)>>,
}

impl Worker {
    /// 스레드를 띄운다. 전환이 끝날 때마다 `done(결과, 요청부터 걸린 시간)`을 그 스레드에서 부른다.
    pub fn spawn(done: impl Fn(Outcome, u128) + Send + 'static) -> Self {
        let mailbox = Arc::new(Mailbox::<(Job, Instant)>::new());
        let mb = mailbox.clone();
        std::thread::spawn(move || {
            let mut applier = Applier::new();
            let clock = SystemClock::default();
            loop {
                let ((job, asked), cancel) = mb.take();
                let o = applier.apply(&MacBackend, &clock, &cancel, &job);
                done(o, asked.elapsed().as_millis());
            }
        });
        Worker { mailbox }
    }

    pub fn submit(&self, job: Job) {
        self.mailbox.submit((job, Instant::now()));
    }
}
