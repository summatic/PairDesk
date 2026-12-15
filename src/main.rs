// 임시: Task 8에서 app이 core·platform을 모두 연결하면 지운다(진행 기록 Ruling 참고).
#![allow(dead_code)]

mod app;
mod core;
mod platform;
mod spike;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(i) = args.iter().position(|a| a == "--spike") {
        spike::run(&args[i + 1..]);
        return;
    }
    app::run();
}
