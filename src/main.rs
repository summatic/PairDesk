// 임시: Task 8에서 app이 core·platform을 모두 연결하면 지운다(진행 기록 Ruling 참고).
#![allow(dead_code)]

mod app;
mod core;
mod platform;

fn main() {
    app::run();
}
