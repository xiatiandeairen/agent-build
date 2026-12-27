//! Steps 5 and 6 of `agb cargo`: run cargo in the slot with the slot's target directory and no
//! rustc wrapper, keep its full output in the worktree's log, then report from cargo's JSON
//! messages: errors, failed tests, what was rebuilt, preconditions, products. `run` and `bench`
//! show their program's output as is.
use crate::app::{self, Context};
use crate::build::{missing_in_slot, text};
use agent_build_core::args::Action;
use agent_build_core::cargo::{self as args, Invocation, Kind};
use agent_build_core::cargo_out::{self as msg, Diagnostic, Message, Stats, Unit};
use agent_build_core::output;
use agent_build_core::report::{self, Outcome};
use agent_build_core::route::Tool;
use agent_build_core::xcresult::Severity;
use agent_build_sys::lock::SlotLock;
use agent_build_sys::run::{self, Ended, Stream};
use agent_build_sys::{deliver, sync};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const TAIL: usize = 30;

/// What cargo said during the run.
#[derive(Default)]
struct Heard {
    diagnostics: Vec<Diagnostic>,
    units: Vec<Unit>,
    /// Output of programs and test harnesses cargo ran (not its JSON messages).
    plain: Vec<String>,
    /// cargo's own output (stderr): its errors, and its end for a failure nothing else explains.
    stderr: Vec<String>,
}

pub fn run(mut ctx: Context, inv: &Invocation, lock: &SlotLock, sync_secs: f64) -> Outcome {
    let out = ctx.output.clone();
    let replaced = if inv.kind == Kind::Build { vec![out.log.clone(), out.target.clone()] } else { vec![out.log.clone()] };
    if let Err(e) = deliver::prepare(&out, &replaced) {
        eprintln!("agb: cannot ready the output directory {}: {e}", out.dir.display());
        return Outcome::SyncFailed;
    }
    let program = app::program(Tool::Cargo);
    let set: Vec<String> =
        args::WRAPPER_VARS.iter().filter(|k| std::env::var(k).is_ok_and(|v| !v.is_empty())).map(|k| k.to_string()).collect();
    if let Some(line) = msg::wrappers_off_line(&set) {
        eprintln!("{line}");
    }
    let cwd = ctx.paths.source.join(&ctx.prefix);
    // cargo and what it runs print the slot as the file system spells it: `/private/tmp/…` where
    // agb spells it `/tmp/…` (`slot::as_xcode_prints`), the link's target when the cache path goes
    // through a link. Each line is put in agb's spelling as it arrives, so the rewrite to the
    // worktree and P8 meet a single spelling (A21.4).
    let spelling = (ctx.paths.source.canonicalize().map(|p| text(&p)).unwrap_or_default(), text(&ctx.paths.source));
    let root = workspace_root(&program, &args::env(&text(&ctx.paths.target)), &cwd, &inv.args)
        .map_or_else(|| cwd.clone(), |r| PathBuf::from(as_agb_spells(&text(&r), &spelling)));
    ctx.paths = ctx.paths.for_workspace(&workspace_key(&root, &spelling.0));
    let env = args::env(&text(&ctx.paths.target));
    remove_old_target(&ctx.paths.old_target);
    eprintln!("{}", msg::started_line(&ctx.slot_name, &text(&out.log)));
    let argv = args::command_line(inv);
    let started = Instant::now();
    let (ended, heard) = listen(&ctx, inv, &program, &argv, &env, &cwd, &text(&root), lock, &spelling);
    let build_secs = started.elapsed().as_secs_f64();
    let outcome = match ended {
        Ok(Ended::Exited(code)) => Outcome::Built(code),
        Ok(Ended::Stopped(sig)) => Outcome::Signaled(sig),
        Err(e) => {
            eprintln!("agb: cannot run {program}: {e}");
            Outcome::Built(127)
        }
    };
    finish(&ctx, inv, &heard, &root, outcome == Outcome::Built(0), (sync_secs, build_secs));
    outcome
}

/// The workspace's root relative to the repository's, whatever links lead to it; its own path when it
/// is outside the slot.
fn workspace_key(root: &Path, slot_src: &str) -> String {
    let real = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    real.strip_prefix(slot_src).map_or_else(|_| text(&real), text)
}

/// Removes the target directory all workspaces shared before each had its own: nothing reads it any
/// more, and it can hold gigabytes. Best effort: it does not affect the build.
fn remove_old_target(dir: &Path) {
    if dir.exists() {
        match sync::remove(dir) {
            Ok(()) => eprintln!("{}", msg::old_target_line(&text(dir))),
            Err(e) => eprintln!("agb: cannot remove {}, which nothing uses any more: {e}", dir.display()),
        }
    }
}

/// Runs cargo, sorting each line into what the report needs and writing the log: cargo's own
/// output, rustc's rendered diagnostics in place of their JSON, and programs' output.
#[allow(clippy::too_many_arguments)] // one call site; a struct would only rename these
fn listen(
    ctx: &Context,
    inv: &Invocation,
    program: &str,
    argv: &[String],
    env: &[(String, String)],
    cwd: &Path,
    root: &str,
    lock: &SlotLock,
    spelling: &(String, String),
) -> (std::io::Result<Ended>, Heard) {
    let mut log = File::create(&ctx.output.log).ok().map(BufWriter::new);
    let mut write = |t: &str| {
        if let Some(f) = log.as_mut() {
            let _ = writeln!(f, "{t}"); // the log is best effort
        }
    };
    write(&format!("$ {program} {}", argv.join(" ")));
    let (src, wt) = (text(&ctx.paths.source), text(&ctx.worktree));
    let mut heard = Heard::default();
    let ended = run::run(program, argv, env, cwd, lock, |stream, line| {
        let line = &as_agb_spells(line, spelling);
        match (stream, msg::message(line, root)) {
            (Stream::Out, Some(Message::Diagnostic(d))) => {
                write(d.rendered.as_deref().unwrap_or(&d.message));
                heard.diagnostics.push(d);
            }
            (Stream::Out, Some(Message::Unit(u))) => heard.units.push(u),
            (Stream::Out, Some(Message::Other)) => {}
            (Stream::Out, None) => {
                write(line);
                if inv.kind == Kind::Run {
                    println!("{}", output::to_caller(line, &src, &wt));
                }
                heard.plain.push(line.to_string());
            }
            (Stream::Err, _) => {
                write(line);
                heard.stderr.push(line.to_string());
            }
        }
    });
    (ended, heard)
}

/// Report lines, in order: errors, failed tests, what else explains a failure (cargo's own errors,
/// or the end of its output when nothing else does), what was rebuilt, P5, P8, products, summary.
fn finish(ctx: &Context, inv: &Invocation, heard: &Heard, root: &Path, ok: bool, (sync_secs, build_secs): (f64, f64)) {
    let (src, wt) = (text(&ctx.paths.source), text(&ctx.worktree));
    let show = |s: &str| output::to_caller(s, &src, &wt).into_owned();
    let errors: Vec<&Diagnostic> = heard.diagnostics.iter().filter(|d| d.error).collect();
    for e in &errors {
        eprintln!("{}", report::issue_line(e.location.as_deref().map(show).as_deref(), Severity::Error, &show(&e.message)));
    }
    let failures = if inv.kind == Kind::Test { msg::test_failures(&heard.plain, &text(root)) } else { Vec::new() };
    failures.iter().for_each(|f| eprintln!("{}", report::test_failure_line(&show(f))));
    let tail = &heard.stderr[heard.stderr.len().saturating_sub(TAIL)..];
    // Without diagnostics or failed tests the end of cargo's output explains the failure; with them,
    // cargo's own errors still might (a build script that failed beside a compile error).
    let explanation: Vec<String> = if ok {
        Vec::new()
    } else if errors.is_empty() && failures.is_empty() {
        eprintln!("agb: the last {} lines of cargo's output:", tail.len());
        tail.to_vec()
    } else {
        msg::own_errors(&heard.stderr)
    };
    explanation.iter().for_each(|l| eprintln!("{}", show(l)));
    let mut stats = Stats::default();
    heard.units.iter().for_each(|u| stats.add(u));
    // P8 reads what was said of the failure: each error with rustc's notes (the linker's
    // `search path '…' not found` is in a note of its error), then the explanation. Not warnings:
    // a search path some earlier build left in the worktree would be named for any failure.
    let said = |d: &Diagnostic| format!("{} {}", d.location.as_deref().unwrap_or_default(), d.rendered.as_deref().unwrap_or(&d.message));
    let texts: Vec<String> = errors.iter().map(|e| said(e)).chain(explanation.iter().cloned()).collect();
    // Relative paths are read where they were written: rustc's against the workspace root (its
    // working directory), a failed build script's against its package's directory. Other packages'
    // directories are not read, so a word like `assets/data.bin` names only the package that failed.
    // Compared as the file system resolves them, so `..` and links in a path do not matter.
    let src = fs::canonicalize(&ctx.paths.source).unwrap_or_else(|_| ctx.paths.source.clone());
    let rel = |p: &Path| fs::canonicalize(p).ok()?.strip_prefix(&src).ok().map(text);
    let mut bases = vec![rel(root).unwrap_or_default()];
    for dir in msg::build_script_dirs(&explanation).iter().filter_map(|d| rel(Path::new(d))) {
        if !bases.contains(&dir) {
            bases.push(dir);
        }
    }
    let missing = if ok { Vec::new() } else { missing_in_slot(ctx, &texts, &bases) };
    let lines = [
        msg::rebuilt_line(&stats),
        report::p5_line(&sync::rewritten_by_build(&ctx.worktree, &ctx.paths.source).unwrap_or_default()),
        report::p8_line(&missing),
    ];
    lines.into_iter().flatten().for_each(|l| eprintln!("{l}"));
    let products = if ok && inv.kind == Kind::Build { publish(ctx, &heard.units) } else { None };
    report::output_lines(Action::Build, ok, products.as_deref(), "", None).iter().for_each(|l| eprintln!("{l}"));
    let log = text(&ctx.output.log);
    let warnings = heard.diagnostics.len() - errors.len();
    let s = msg::Summary { ok, slot: &ctx.slot_name, sync_secs, build_secs, stats: &stats, errors: errors.len(), warnings, log: &log };
    eprintln!("{}{}", msg::summary_line(&s), report::next_step(&missing));
}

/// The worktree's copy of this build's products, made under the slot lock.
fn publish(ctx: &Context, units: &[Unit]) -> Option<String> {
    let files = msg::products(units, &text(&ctx.paths.target));
    match deliver::publish_files(&ctx.paths.target, &files, &ctx.output) {
        Ok(true) => Some(text(&ctx.output.target)),
        Ok(false) => None,
        Err(e) => {
            eprintln!("agb: cannot copy the products to {}: {e}", ctx.output.target.display());
            None
        }
    }
}

/// The workspace root, which rustc's relative paths in messages are relative to.
fn workspace_root(program: &str, env: &[(String, String)], cwd: &Path, args: &[String]) -> Option<PathBuf> {
    let mut c = Command::new(program);
    c.args(["locate-project", "--workspace", "--message-format", "plain"]).envs(env.iter().map(|(k, v)| (k, v))).current_dir(cwd);
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    for (i, a) in args[..end].iter().enumerate() {
        if a == "--manifest-path" {
            c.arg(a).args(args.get(i + 1));
        } else if a.starts_with("--manifest-path=") {
            c.arg(a);
        }
    }
    let out = c.output().ok().filter(|o| o.status.success())?;
    let manifest = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    manifest.parent().map(Path::to_path_buf)
}

/// `line` with the slot's real path (`spelling.0`) written the way agb spells the slot (`spelling.1`).
fn as_agb_spells(line: &str, (real, agb): &(String, String)) -> String {
    if real.is_empty() || real == agb { line.to_string() } else { output::to_caller(line, real, agb).into_owned() }
}
