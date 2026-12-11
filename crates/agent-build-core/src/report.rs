//! The lines agb prints itself and the exit code.
//! Every message starts with `agb:` so agents can find them in a long build log. One runs over
//! more lines: the missing ignored inputs, given as lines to paste into the project file.
use crate::args::Action;
use crate::xcresult::{CacheStats, Severity};

pub const PREFIX: &str = "agb:";

pub struct Summary<'a> {
    pub ok: bool,
    pub slot: &'a str,
    pub sync_secs: f64,
    pub build_secs: f64,
    pub cache: &'a CacheStats,
    pub errors: usize,
    pub warnings: usize,
    pub log: &'a str,
}

pub fn summary_line(s: &Summary) -> String {
    format!(
        "{PREFIX} {} slot={} sync={:.1}s build={:.1}s cache hit={} miss={} errors={} warnings={} log={}",
        if s.ok { "ok" } else { "failed" },
        s.slot,
        s.sync_secs,
        s.build_secs,
        s.cache.hits,
        s.cache.misses,
        s.errors,
        s.warnings,
        s.log
    )
}

pub fn phases_line(phases: &[(&str, f64)]) -> Option<String> {
    if phases.is_empty() {
        return None;
    }
    let parts: Vec<String> = phases.iter().map(|(n, d)| format!("{n}={d:.1}s")).collect();
    Some(format!("{PREFIX} phases {}", parts.join(" ")))
}

/// `None`: Xcode did not warn. An empty list: it warned but no target could be named.
pub fn p4_line(targets: Option<&[String]>) -> Option<String> {
    let names = match targets? {
        [] => "some Swift targets".to_string(),
        t => t.join(", "),
    };
    Some(format!(
        "{PREFIX} uncached Swift: {names} (explicit modules off) — set SWIFT_ENABLE_EXPLICIT_MODULES=YES on these targets so their Swift compiles are cached"
    ))
}

/// An error or warning as compilers print it, so editors and agents can jump to it.
pub fn issue_line(location: Option<&str>, severity: Severity, message: &str) -> String {
    let kind = match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    match location {
        Some(at) => format!("{at}: {kind}: {message}"),
        None => format!("{kind}: {message}"),
    }
}

/// An error Xcode recorded in a build that still succeeded, typically a build script that printed
/// `error:` and exited 0. It did not fail the build, so it is not printed the way compilers print
/// errors (editors and agents treat those as something to fix) and is not counted in `errors=`.
pub fn nonfatal_error_line(location: Option<&str>, message: &str) -> String {
    match location {
        Some(at) => format!("{PREFIX} error that did not fail the build: {at}: {message}"),
        None => format!("{PREFIX} error that did not fail the build: {message}"),
    }
}

pub fn test_failure_line(failure: &str) -> String {
    format!("{PREFIX} test failed: {failure}")
}

/// Before the end of xcodebuild's output, shown when it failed before building anything (arguments,
/// project, package resolution: the result bundle then holds only a placeholder error), or when
/// nothing read from the bundle explains the failure.
pub fn tail_header(lines: usize, before_building: bool) -> String {
    if before_building {
        format!("{PREFIX} xcodebuild stopped before building; the last {lines} lines of its output:")
    } else {
        format!("{PREFIX} nothing in the result bundle explains the failure; the last {lines} lines of xcodebuild's output:")
    }
}

/// Before the output of a command whose failure no located error explains.
pub fn failed_command_header(title: &str) -> String {
    format!("{PREFIX} {title} failed; its output:")
}

/// Before xcodebuild starts: its output goes to the log, not the terminal.
pub fn started_line(slot: &str, log: &str) -> String {
    format!("{PREFIX} building in slot {slot}; xcodebuild's full output: {log}")
}

pub fn p5_line(files: &[String]) -> Option<String> {
    (!files.is_empty()).then(|| {
        format!(
            "{PREFIX} rewritten by the build: {} — the next run restores them and rebuilds what depends on them; have the generator write into the build directory, or only when the content changes",
            files.join(", ")
        )
    })
}

/// The summary line's tail when a failed build named git-ignored inputs to declare: the same
/// next step as the P8 block, on the one line agents keep (`tail -1`, `grep 'agb: (ok|failed)'`).
pub fn next_step(files: &[String]) -> String {
    if files.is_empty() {
        return String::new();
    }
    format!(
        " next: list {} git-ignored path{} under ignored_inputs in {} and run again: {}",
        files.len(),
        if files.len() == 1 { "" } else { "s" },
        crate::project::FILE,
        files.join(", ")
    )
}

/// Files a failed build looked for that the worktree has and the slot does not, given as the lines
/// to append to the project file, ready to paste.
pub fn p8_line(files: &[String]) -> Option<String> {
    (!files.is_empty()).then(|| {
        let items: String = files.iter().map(|f| format!("\n  - {f}")).collect();
        format!(
            "{PREFIX} the build needs files that are in the worktree but not in the slot; git-ignored files reach the slot only when listed. Append this to {} and run again:\nignored_inputs:{items}",
            crate::project::FILE
        )
    })
}

/// On a switch, the paths under `keep_generated` that the previous worktree's build left and this
/// build uses as they are, so a build that went wrong can be traced to them.
pub fn kept_line(kept: &[String], previous: &str) -> Option<String> {
    (!kept.is_empty()).then(|| {
        format!(
            "{PREFIX} kept {} generated path{} made by {previous}'s build (keep_generated in {}): {}",
            kept.len(),
            if kept.len() == 1 { "" } else { "s" },
            crate::project::FILE,
            kept.join(", ")
        )
    })
}

pub fn top_misses_line(cache: &CacheStats) -> Option<String> {
    if cache.misses == 0 {
        return None;
    }
    let top: Vec<String> = cache.misses_by_target.iter().take(5).map(|(t, n)| format!("{t} {n}")).collect();
    Some(format!("{PREFIX} top misses: {}", top.join(", ")))
}

/// Where the outputs of this run are: the worktree's output, replaced only by this worktree's
/// next run that makes the same kind of output. `products` is given only when this run copied them;
/// a failed build points only at its results.
pub fn output_lines(action: Action, ok: bool, products: Option<&str>, archive: &str, results: Option<&str>) -> Vec<String> {
    let mut v = Vec::new();
    if let Some(r) = results {
        v.push(format!("{PREFIX} results={r}"));
    }
    if !ok {
        return v;
    }
    if action == Action::Archive {
        v.push(format!("{PREFIX} archive={archive}"));
    }
    if let Some(p) = products {
        v.push(format!("{PREFIX} products={p} (replaced by this worktree's next agb build; copy what you keep)"));
    }
    v
}

/// Before an invocation that does not build in the slot hands over to the tool, unchanged.
pub fn as_is_line(tool: &str, args: &[String]) -> String {
    let mut command = vec![tool.to_string()];
    command.extend(args.iter().cloned());
    format!("{PREFIX} not a slot build; running as is: {}", command.join(" "))
}

pub fn dropped_line(flag_and_value: &str) -> String {
    format!("{PREFIX} ignored {flag_and_value}: output locations are managed by agb")
}

/// After a build that left the project's cache over the limit: it was cleared, or could not be.
pub fn cache_cleared_line(used_bytes: u64, limit: &str, cleared: bool) -> String {
    let used = format!("{:.1}G", used_bytes as f64 / f64::from(1u32 << 30));
    if cleared {
        format!("{PREFIX} cache {used} exceeded cache_limit {limit} and was cleared; the next build refills it")
    } else {
        format!("{PREFIX} cache {used} exceeds cache_limit {limit}, but clearing it failed; delete it by hand")
    }
}

pub fn relocated_line(flag: &str, from: &str, to: &str) -> String {
    format!("{PREFIX} {flag} {from} is in the worktree; building the slot's copy {to}")
}

/// Before refusing `test-without-building` by scheme: the slot's test products may be another
/// worktree's. Names this worktree's own `.xctestrun` files from its output, when it has any.
pub fn foreign_tests_line(xctestruns: &[String]) -> String {
    let instead = match xctestruns {
        [] => "run build-for-testing in this worktree first".to_string(),
        [one] => format!("pass -xctestrun {one} instead of -scheme, or run build-for-testing again"),
        many => format!("pass -xctestrun <one of {}> instead of -scheme, or run build-for-testing again", many.join(", ")),
    };
    format!(
        "{PREFIX} refused: the slot's test products are not this worktree's (another worktree built in the slot since this one's last build-for-testing, or it never built for testing); {instead}"
    )
}

pub fn waiting_line(owner: &str) -> String {
    format!("{PREFIX} waiting for the slot: {owner}")
}

/// The slot could not be synced; it is cloned again, which makes this build a cold one.
pub fn slot_remade_line(error: &str) -> String {
    format!("{PREFIX} the slot could not be synced ({error}); making it again, so this build starts cold")
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Usage,
    SyncFailed,
    Built(i32),
    Signaled(i32),
}

pub fn exit_code(outcome: Outcome) -> u8 {
    match outcome {
        Outcome::Usage => 64,       // EX_USAGE, what xcodebuild itself exits with for bad arguments
        Outcome::SyncFailed => 125, // the wrapper itself failed, as with env and timeout
        Outcome::Built(code) => u8::try_from(code.clamp(0, 255)).unwrap_or(1),
        Outcome::Signaled(sig) => u8::try_from((128 + sig).clamp(0, 255)).unwrap_or(1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A14.1
    #[test]
    fn a_refused_test_run_names_this_worktrees_xctestrun() {
        let none = foreign_tests_line(&[]);
        assert!(none.starts_with("agb: refused: ") && none.ends_with("run build-for-testing in this worktree first"), "{none}");
        let one = foreign_tests_line(&["/w/o/Products/A.xctestrun".to_string()]);
        assert!(one.contains("pass -xctestrun /w/o/Products/A.xctestrun instead of -scheme"), "{one}");
        let two = foreign_tests_line(&["/o/A.xctestrun".to_string(), "/o/B.xctestrun".to_string()]);
        assert!(two.contains("<one of /o/A.xctestrun, /o/B.xctestrun>") && !two.contains('\n'), "{two}");
    }

    // A7.1
    #[test]
    fn summary_carries_result_slot_timings_cache_and_log() {
        let cache = CacheStats { hits: 46, misses: 23, misses_by_target: vec![] };
        let s = Summary {
            ok: true,
            slot: "app-1a2b3c4d",
            sync_secs: 1.06,
            build_secs: 35.94,
            cache: &cache,
            errors: 0,
            warnings: 2,
            log: "/l/x.log",
        };
        assert_eq!(
            summary_line(&s),
            "agb: ok slot=app-1a2b3c4d sync=1.1s build=35.9s cache hit=46 miss=23 errors=0 warnings=2 log=/l/x.log"
        );
        assert!(summary_line(&Summary { ok: false, ..s }).starts_with("agb: failed "));
        assert_eq!(phases_line(&[("resolve", 7.7), ("execute", 18.6)]).as_deref(), Some("agb: phases resolve=7.7s execute=18.6s"));
        assert_eq!(phases_line(&[]), None);
    }

    // A7.2
    #[test]
    fn top_misses_lists_at_most_five_targets_and_nothing_without_misses() {
        let by: Vec<(String, usize)> = (0..7).map(|i| (format!("T{i}"), 10 - i)).collect();
        let c = CacheStats { hits: 0, misses: 49, misses_by_target: by };
        assert_eq!(top_misses_line(&c).as_deref(), Some("agb: top misses: T0 10, T1 9, T2 8, T3 7, T4 6"));
        assert_eq!(top_misses_line(&CacheStats::default()), None);
        let p4 = p4_line(Some(&["App".into()])).unwrap_or_default();
        assert!(p4.starts_with("agb: uncached Swift: App (") && p4.contains("SWIFT_ENABLE_EXPLICIT_MODULES=YES"), "{p4}");
        assert!(p4_line(Some(&[])).is_some_and(|l| l.contains("uncached Swift: some Swift targets")));
        assert_eq!(p4_line(None), None);
        assert!(p5_line(&["App/Gen.swift".into()]).is_some_and(|l| l.starts_with("agb: rewritten by the build: App/Gen.swift — ")));
    }

    // A11.2
    #[test]
    fn names_missing_inputs_as_lines_ready_to_append_to_the_project_file() {
        assert_eq!(p8_line(&[]), None);
        let line = p8_line(&["External/SDK/Core.xcframework".into(), "Gen Dir/a.h".into()]).unwrap_or_default();
        let (head, list) = line.split_once('\n').unwrap_or_default();
        assert!(head.starts_with("agb: the build needs files"), "{head}");
        assert!(head.ends_with(&format!("Append this to {} and run again:", crate::project::FILE)), "{head}");
        assert_eq!(list, "ignored_inputs:\n  - External/SDK/Core.xcframework\n  - Gen Dir/a.h");
        let read_back = crate::project::parse(list).unwrap_or_default().ignored_inputs;
        assert_eq!(read_back, ["External/SDK/Core.xcframework", "Gen Dir/a.h"]);
        // Appended to a file that already lists some: the second `ignored_inputs:` continues the list.
        let both = crate::project::parse(&format!("ignored_inputs:\n  - gen\n{list}\n")).unwrap_or_default().ignored_inputs;
        assert_eq!(both, ["gen", "External/SDK/Core.xcframework", "Gen Dir/a.h"]);
    }

    // A30.7
    #[test]
    fn names_the_kept_paths_and_whose_build_made_them() {
        assert_eq!(kept_line(&[], "/w/a"), None);
        let one = kept_line(&["venv".into()], "/w/a").unwrap_or_default();
        assert!(
            one.starts_with("agb: kept 1 generated path made by /w/a's build (keep_generated in .agents/agent-build/config.yaml): venv"),
            "{one}"
        );
        let two = kept_line(&["venv".into(), "Vendor/SDK.xcframework".into()], "/w/a").unwrap_or_default();
        assert!(two.contains("kept 2 generated paths") && two.ends_with(": venv, Vendor/SDK.xcframework"), "{two}");
    }

    // A7.7
    #[test]
    fn tells_where_each_action_left_its_output() {
        let (p, a, r) = (
            "/w/.agents/agent-build/output/Products",
            "/w/.agents/agent-build/output/App.xcarchive",
            "/w/.agents/agent-build/output/result.xcresult",
        );
        let build = output_lines(Action::Build, true, Some(p), a, Some(r));
        assert_eq!(build[0], format!("agb: results={r}"));
        assert!(build[1].contains(&format!("products={p}")) && build[1].contains("this worktree's next agb build"));
        assert_eq!(output_lines(Action::Test, true, Some(p), a, None).len(), 1, "no results line without a bundle");
        assert_eq!(output_lines(Action::Test, true, None, a, Some(r)), [format!("agb: results={r}")], "nothing built, no products");
        assert_eq!(output_lines(Action::Archive, true, None, a, None), [format!("agb: archive={a}")]);
        assert_eq!(
            output_lines(Action::Build, false, Some(p), a, Some(r)),
            [format!("agb: results={r}")],
            "a failed build has no products"
        );
    }

    // A7.10
    #[test]
    fn errors_that_did_not_fail_the_build_are_marked_as_such() {
        assert_eq!(
            nonfatal_error_line(None, "SwiftFormat not installed"),
            "agb: error that did not fail the build: SwiftFormat not installed"
        );
        assert_eq!(nonfatal_error_line(Some("/w/x.sh:3"), "boom"), "agb: error that did not fail the build: /w/x.sh:3: boom");
    }

    // A7
    #[test]
    fn prints_issues_as_compilers_do_and_marks_its_own_lines() {
        assert_eq!(issue_line(Some("/w/A.swift:3:7"), Severity::Error, "boom"), "/w/A.swift:3:7: error: boom");
        assert_eq!(issue_line(None, Severity::Warning, "w"), "warning: w");
        assert_eq!(test_failure_line("S/t(): no"), "agb: test failed: S/t(): no");
        assert!(
            tail_header(30, true).starts_with("agb: ")
                && tail_header(30, false).starts_with("agb: ")
                && started_line("s", "/l").contains("/l")
        );
        assert_eq!(as_is_line("cargo", &["fmt".into(), "--check".into()]), "agb: not a slot build; running as is: cargo fmt --check");
        assert_eq!(as_is_line("xcodebuild", &[]), "agb: not a slot build; running as is: xcodebuild");
    }

    // A6.1
    #[test]
    fn exit_codes_say_what_went_wrong() {
        assert_eq!(exit_code(Outcome::Usage), 64);
        assert_eq!(exit_code(Outcome::SyncFailed), 125);
        assert_eq!(exit_code(Outcome::Built(0)), 0);
        assert_eq!(exit_code(Outcome::Built(65)), 65);
        assert_eq!(exit_code(Outcome::Signaled(15)), 143);
        assert_eq!(exit_code(Outcome::Built(300)), 255);
    }
}
