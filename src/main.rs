//! `agb xcodebuild <args...>` and `agb cargo <args...>`: run the build tool for any worktree in its
//! project's fixed build slot, so incremental builds carry over between worktrees. `agb slots`
//! lists the slots and removes those no longer wanted; `agb builds` says what is building now.
mod app;
mod build;
mod builds;
mod cargo;
mod slots;
mod stamp;

use agent_build_core::report;
use std::process::ExitCode;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if matches!(argv.first().map(String::as_str), Some("--version" | "-V")) {
        println!("{}", stamp::version());
        return ExitCode::SUCCESS;
    }
    stamp::warn_if_behind();
    if argv.first().map(String::as_str) == Some("slots") {
        return slots::run(&argv[1..]);
    }
    if argv.first().map(String::as_str) == Some("builds") {
        return builds::run(&argv[1..]);
    }
    ExitCode::from(report::exit_code(app::run(&argv)))
}
