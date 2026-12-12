//! Steps 5 and 6 of a run: run xcodebuild in the slot with its output locations and the cache,
//! keep its full output in the worktree's log, then report from the result bundle: errors, failed tests,
//! preconditions, cache, where the outputs are.
use crate::app::{self, Context};
use agent_build_core::args::{self, Action, Outputs};
use agent_build_core::json::{self, Json};
use agent_build_core::report::{self, Outcome, Summary};
use agent_build_core::route::{SlotBuild, Tool};
use agent_build_core::xcresult::{self, Severity};
use agent_build_core::{config, container, output, project};
use agent_build_sys::lock::SlotLock;
use agent_build_sys::run::{self, Ended};
use agent_build_sys::{cache, deliver, git, ignored, sync, xcresult as tool};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Lines of raw output shown when xcodebuild stopped before building, and of a failed command's output.
const TAIL: usize = 30;

/// Refuses `test-without-building` by scheme unless the container's test products in the slot are
/// this worktree's (`SlotPaths::products_for`): xcodebuild would take whatever tests that DerivedData holds.
/// Runs under the slot lock, before the sync.
pub fn refuse(ctx: &Context, request: &SlotBuild) -> Option<Outcome> {
    let SlotBuild::Xcodebuild(inv) = request else { return None };
    if !inv.tests_slot_products || fs::read_to_string(&ctx.paths.products_for).ok().as_deref() == Some(ctx.me.as_str()) {
        return None;
    }
    let mut own: Vec<String> = fs::read_dir(&ctx.output.products)
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "xctestrun")).map(|p| text(&p)).collect())
        .unwrap_or_default();
    own.sort();
    eprintln!("{}", report::foreign_tests_line(&own));
    Some(Outcome::Usage)
}

/// Before a run that builds: whose test products the slot holds stops being anyone's unless it
/// is this worktree's (it is written back when this run builds tests and succeeds), and every
/// `.xctestrun` goes, so a build that makes none does not hand on another worktree's to its
/// caller's output. Under the slot lock.
fn claim_products(ctx: &Context, inv: &args::Invocation) -> std::io::Result<()> {
    if !inv.builds {
        return Ok(());
    }
    if fs::read_to_string(&ctx.paths.products_for).ok().as_deref() != Some(ctx.me.as_str()) {
        sync::remove(&ctx.paths.products_for)?;
    }
    let products = ctx.paths.derived_data.join("Build").join("Products");
    for e in fs::read_dir(&products).map(|d| d.flatten().collect::<Vec<_>>()).unwrap_or_default() {
        if e.path().extension().is_some_and(|x| x == "xctestrun") {
            fs::remove_file(e.path())?;
        }
    }
    Ok(())
}

pub fn run(ctx: &Context, inv: &args::Invocation, lock: &SlotLock, sync_secs: f64) -> Outcome {
    if let Err(e) = claim_products(ctx, inv) {
        eprintln!("agb: cannot clear the slot's test products: {e}");
        return Outcome::SyncFailed;
    }
    let out = &ctx.output;
    let archive = out.dir.join(args::archive_name(inv.scheme.as_deref()));
    if let Err(e) = deliver::prepare(out, &replaced(ctx, inv)) {
        eprintln!("agb: cannot ready the output directory {}: {e}", out.dir.display());
        return Outcome::SyncFailed;
    }
    let (dd, archive_s, bundle_s) = (text(&ctx.paths.derived_data), text(&archive), text(&out.result_bundle));
    let outputs = Outputs { derived_data: &dd, archive: &archive_s, result_bundle: &bundle_s };
    let cas = text(&ctx.paths.compilation_cache);
    let mut argv = args::injected(inv.action, &outputs, &cas, &ctx.config.cache_limit);
    argv.extend(inv.args.iter().cloned());
    let program = app::program(Tool::Xcodebuild);
    let log_shown = text(&out.log);
    eprintln!("{}", report::started_line(&ctx.slot_name, &log_shown));
    let mut log_file = File::create(&out.log).ok().map(BufWriter::new);
    if let Some(f) = log_file.as_mut() {
        let _ = writeln!(f, "$ {program} {}", argv.join(" ")); // the log is best effort
    }
    let started = Instant::now();
    let mut tail: VecDeque<String> = VecDeque::with_capacity(TAIL + 1);
    let ended = run::run(&program, &argv, &[], &ctx.paths.source.join(&ctx.prefix), lock, |_, line| {
        if let Some(f) = log_file.as_mut() {
            let _ = writeln!(f, "{line}"); // best effort
        }
        tail.push_back(line.to_string());
        if tail.len() > TAIL {
            tail.pop_front();
        }
    });
    drop(log_file);
    let build_secs = started.elapsed().as_secs_f64();
    let outcome = match ended {
        Ok(Ended::Exited(code)) => Outcome::Built(code),
        Ok(Ended::Stopped(sig)) => Outcome::Signaled(sig),
        Err(e) => {
            eprintln!("agb: cannot run {program}: {e}");
            Outcome::Built(127)
        }
    };
    let ok = outcome == Outcome::Built(0);
    if ok && inv.builds_tests {
        let record = &ctx.paths.products_for;
        if let Err(e) = record.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(record, &ctx.me)) {
            eprintln!("agb: cannot record whose test products the slot holds: {e}");
        }
    }
    finish(ctx, inv, &Run { tail: &tail, archive: &archive, ok, sync_secs, build_secs, log: &log_shown });
    outcome
}

/// What the build left for the report.
struct Run<'a> {
    tail: &'a VecDeque<String>,
    archive: &'a Path,
    ok: bool,
    sync_secs: f64,
    build_secs: f64,
    log: &'a str,
}

/// What the result bundle says about this run.
struct Results {
    issues: Vec<xcresult::Issue>,
    failures: Vec<String>,
    cache: xcresult::CacheStats,
    p4: Option<Vec<String>>,
    phases: Vec<(&'static str, f64)>,
    unexplained: Vec<xcresult::FailedCommand>,
    /// The bundle holds a build log. Without one xcodebuild stopped before building (arguments,
    /// project, package resolution, or no bundle at all) and recorded at most a placeholder error.
    built: bool,
}

fn read_results(bundle: &Path, action: Action) -> Results {
    let read = |what: &[&str]| tool::get(bundle, what).and_then(|t| json::parse(&t)).unwrap_or(Json::Null);
    let build = read(&["build-results"]);
    let log = read(&["log", "--type", "build"]);
    let tests = if action == Action::Test { read(&["test-results", "summary"]) } else { Json::Null };
    Results {
        issues: xcresult::issues(&build),
        failures: xcresult::test_failures(&tests),
        cache: xcresult::cache(&log),
        p4: xcresult::p4_targets(&build, &log),
        phases: xcresult::phases(&log),
        unexplained: xcresult::unexplained_commands(&build, &log),
        built: !matches!(log, Json::Null),
    }
}

/// Report lines, in order: errors, failed tests, what else explains a failure (`explain`), phases,
/// P4, top misses, P5, P8, output locations, summary.
fn finish(ctx: &Context, inv: &args::Invocation, run: &Run) {
    let (src, wt) = (text(&ctx.paths.source), text(&ctx.worktree));
    let show = |s: &str| output::to_caller(s, &src, &wt).into_owned();
    let bundle = &ctx.output.result_bundle;
    let r = read_results(bundle, inv.action);
    // An error in a build that succeeded did not fail it (a build script printed `error:` and
    // exited 0): shown apart and not counted, so the error count agrees with the exit code.
    let recorded = r.issues.iter().filter(|i| i.severity == Severity::Error);
    let (errors, nonfatal): (Vec<&xcresult::Issue>, Vec<&xcresult::Issue>) = recorded.partition(|_| !run.ok);
    for e in &errors {
        eprintln!("{}", report::issue_line(e.location.as_deref().map(show).as_deref(), e.severity, &show(&e.message)));
    }
    for e in &nonfatal {
        eprintln!("{}", report::nonfatal_error_line(e.location.as_deref().map(show).as_deref(), &show(&e.message)));
    }
    for f in &r.failures {
        eprintln!("{}", report::test_failure_line(&show(f)));
    }
    let explanation = if run.ok { Vec::new() } else { explain(run, &r, &errors, &show) };
    let missing = missing_ignored(ctx, inv, run, &errors, &explanation, &r.issues);
    let lines = [
        report::phases_line(&r.phases),
        report::p4_line(r.p4.as_deref()),
        report::top_misses_line(&r.cache),
        report::p5_line(&sync::rewritten_by_build(&ctx.worktree, &ctx.paths.source).unwrap_or_default()),
        report::p8_line(&missing),
    ];
    lines.into_iter().flatten().for_each(|l| eprintln!("{l}"));
    let products = if run.ok { publish_products(ctx, inv) } else { None };
    let bundle = bundle.exists().then(|| text(bundle));
    for line in report::output_lines(inv.action, run.ok, products.as_deref(), &text(run.archive), bundle.as_deref()) {
        eprintln!("{line}");
    }
    if let Some(line) = clear_cache_over_limit(ctx) {
        eprintln!("{line}");
    }
    let (n_errors, warnings) = (errors.len(), r.issues.len() - errors.len() - nonfatal.len());
    let summary = Summary {
        ok: run.ok,
        slot: &ctx.slot_name,
        sync_secs: run.sync_secs,
        build_secs: run.build_secs,
        cache: &r.cache,
        errors: n_errors,
        warnings,
        log: run.log,
    };
    eprintln!("{}{}", report::summary_line(&summary), report::next_step(&missing));
}

/// Xcode does not enforce COMPILATION_CACHE_LIMIT_SIZE, so the project's cache is cleared once a
/// build leaves it over the limit. This runs under the slot lock, and the cache is this project's
/// own, so no other build is using it.
fn clear_cache_over_limit(ctx: &Context) -> Option<String> {
    let limit = config::size_bytes(&ctx.config.cache_limit)?;
    let used = cache::disk_usage(&ctx.paths.compilation_cache);
    if used <= limit {
        return None;
    }
    let cleared = fs::remove_dir_all(&ctx.paths.compilation_cache).is_ok();
    Some(report::cache_cleared_line(used, &ctx.config.cache_limit, cleared))
}

/// What explains a failure beyond the errors already printed, printed and returned: the output of
/// each failed command no located error accounts for (a build script's plain lines), and the end of
/// xcodebuild's own output when it stopped before building or nothing else explains the failure.
/// Xcode's own wrappers ("encountered an error (74)", "Command X failed with a nonzero exit code")
/// say only that something failed. Lines already on screen are left out.
fn explain(run: &Run, r: &Results, errors: &[&xcresult::Issue], show: &dyn Fn(&str) -> String) -> Vec<String> {
    let mut seen: Vec<String> = errors.iter().map(|e| e.message.clone()).collect();
    let mut shown = Vec::new();
    let mut print = |header: String, lines: &mut dyn Iterator<Item = &String>, seen: &mut Vec<String>| {
        let new: Vec<String> = lines.filter(|l| unseen(l, seen)).cloned().collect();
        let new = &new[new.len().saturating_sub(TAIL)..];
        if !new.is_empty() {
            eprintln!("{header}");
            new.iter().for_each(|l| eprintln!("{}", show(l)));
            seen.extend(new.iter().cloned());
            shown.extend(new.iter().cloned());
        }
    };
    for c in &r.unexplained {
        print(report::failed_command_header(&c.title), &mut c.output.iter(), &mut seen);
    }
    // Before building, Xcode records at most a placeholder; after, an empty report can only mean
    // the bundle could not be read as expected (a renamed field), and the raw output stays the net.
    let located = errors.iter().any(|e| e.location.is_some());
    let unread = errors.is_empty() && r.unexplained.is_empty();
    if r.failures.is_empty() && (!r.built && !located || unread) {
        print(report::tail_header(run.tail.len(), !r.built), &mut run.tail.iter(), &mut seen);
    }
    shown
}

/// A line not yet on screen: neither inside a shown message nor repeating a message's first line.
fn unseen(line: &str, seen: &[String]) -> bool {
    let t = line.trim();
    !t.is_empty() && !seen.iter().any(|m| m.contains(t) || m.lines().next().is_some_and(|first| t.contains(first.trim())))
}

/// P8: git-ignored files a failed build looked for, in what the terminal showed of the failure
/// (errors, the explanation). A library in a missing directory fails the link with only its name
/// (`Library 'foo' not found`), the directory being in a warning (`Search path '…/Gen/lib' not
/// found`); so when that names nothing and an error is not at a line of a file, the warnings are
/// read too. Not otherwise: a compiler's error explains itself, and a search path some earlier build
/// left in the worktree would be named for it.
fn missing_ignored(
    ctx: &Context,
    inv: &args::Invocation,
    run: &Run,
    errors: &[&xcresult::Issue],
    explanation: &[String],
    issues: &[xcresult::Issue],
) -> Vec<String> {
    if run.ok {
        return Vec::new();
    }
    let said = |i: &xcresult::Issue| format!("{} {}", i.location.as_deref().unwrap_or_default(), i.message);
    let texts: Vec<String> = errors.iter().map(|e| said(e)).chain(explanation.iter().cloned()).collect();
    // Relative paths are read where they may have been written: script phases run in the project's
    // directory; SwiftPM words a target's path against its package's directory without saying which
    // package; anything else against the root.
    let container = container::key(&inv.args, &ctx.prefix, &text(&ctx.paths.source));
    let mut bases: Vec<String> = Vec::new();
    for b in [String::new()].into_iter().chain(container::dir(&container)).chain(git::manifest_dirs(&ctx.worktree).unwrap_or_default()) {
        if !bases.contains(&b) {
            bases.push(b);
        }
    }
    let missing = missing_in_slot(ctx, &texts, &bases);
    if !missing.is_empty() || errors.iter().all(|e| e.at_line) {
        return missing;
    }
    let warnings: Vec<String> = issues.iter().filter(|i| i.severity == Severity::Warning).map(said).collect();
    missing_in_slot(ctx, &warnings, &bases)
}

/// The git-ignored files these failure texts mention that the worktree has and the slot lacks, and
/// that the project may declare: a path under `keep_generated` is made in the slot, never mirrored.
/// Relative paths are read against each of `bases`, the directories the tool worked in (P8).
pub fn missing_in_slot(ctx: &Context, texts: &[String], bases: &[String]) -> Vec<String> {
    let mentioned =
        project::mentioned_paths(texts.iter().map(String::as_str), &text(&ctx.paths.source), bases, |p| ctx.worktree.join(p).exists());
    ignored::missing_in_slot(&ctx.worktree, &ctx.paths.source, &mentioned, &|p| ctx.project.declarable(p))
}

/// The outputs this run makes anew, removed before it starts so the output directory never mixes
/// two runs' outputs of one kind: always the result bundle (xcodebuild refuses an existing one) and
/// the log; the products when it builds them; every archive when it archives.
fn replaced(ctx: &Context, inv: &args::Invocation) -> Vec<PathBuf> {
    let out = &ctx.output;
    let mut v = vec![out.result_bundle.clone(), out.log.clone()];
    if inv.action == Action::Archive {
        v.extend(deliver::archives(out));
    } else if inv.builds {
        v.push(out.products.clone());
    }
    v
}

/// The worktree's copy of the slot's products, made under the slot lock so no other build changes
/// them halfway; `None` when this run built none or the copy failed (said in a line). What still
/// loads from the slot is said in a line too (D10).
fn publish_products(ctx: &Context, inv: &args::Invocation) -> Option<String> {
    if !inv.builds || inv.action == Action::Archive {
        return None;
    }
    let link = ctx.paths.out_link(&ctx.worktree.to_string_lossy());
    match deliver::publish(&ctx.paths.derived_data.join("Build").join("Products"), &link, &ctx.output) {
        Ok(Some(kept)) => {
            kept.iter().for_each(|line| eprintln!("agb: {line}"));
            Some(text(&ctx.output.products))
        }
        Ok(None) => None,
        Err(e) => {
            eprintln!("agb: cannot copy the products to {}: {e}", ctx.output.products.display());
            None
        }
    }
}

pub fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}
