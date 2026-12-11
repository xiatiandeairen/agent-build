//! What agb prints, read from result bundles recorded with the real Xcode (tests/fixtures/xcresult)
//! and served by tests/fixtures/fake-xcresulttool.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::fs;
use support::*;

fn bundle(name: &str) -> (&'static str, String) {
    ("FAKE_XCRESULT", fixture(&format!("xcresult/{name}")).to_string_lossy().into_owned())
}

/// The lines agb printed itself, by kind: the first word after `agb:` up to `=`.
fn kinds(r: &Run) -> Vec<String> {
    r.stderr()
        .lines()
        .filter_map(|l| l.strip_prefix("agb: "))
        .map(|l| l.split_whitespace().next().unwrap_or("").split('=').next().unwrap_or("").to_string())
        .collect()
}

// A7
#[test]
fn a_failed_build_shows_its_errors_from_the_result_bundle_and_not_the_raw_output() -> TestResult {
    let w = World::new("report-error");
    let a = repo(&w.path("app"));
    let raw = w.path("raw.log");
    write(&raw, "CompileSwift normal arm64\n** BUILD FAILED **\n");
    let env = [
        bundle("error"),
        ("FAKE_EXIT", "65".to_string()),
        ("FAKE_OUTPUT", raw.to_string_lossy().into_owned()),
        ("FAKE_TOUCH", "App/B.swift".to_string()),
    ];
    let r = w.build(&a, &env);
    assert_eq!(r.code(), 65, "{}", r.all());
    let err = r.stderr();
    let lines: Vec<&str> = err.lines().collect();
    assert_eq!(
        lines[1],
        format!("{}/App/App.swift:14:31: error: Cannot convert return expression of type 'String' to return type 'Int'", a.display())
    );
    assert_eq!(kinds(&r), ["building", "phases", "top", "rewritten", "results", "failed"], "{err}");
    assert!(err.contains("agb: rewritten by the build: App/B.swift — "), "{err}");
    assert!(err.contains("errors=1 warnings=1"), "{err}");
    assert!(!r.all().contains("BUILD FAILED"), "raw xcodebuild output reached the terminal: {}", r.all());
    let log = fs::read_to_string(err.lines().last().and_then(|l| l.split("log=").nth(1)).expect("log path"))?;
    assert!(log.contains("** BUILD FAILED **"), "the log keeps the raw output");

    // The next sync puts the file the build rewrote back to the worktree's content.
    let again = w.build(&a, &[]);
    assert!(!again.stderr().contains("rewritten by the build"), "{}", again.all());
    assert_eq!(
        fs::read_to_string(w.slot_src().join("App/B.swift"))?,
        fs::read_to_string(a.join("App/B.swift"))?,
        "the next run restores it"
    );
    Ok(())
}

// A7
#[test]
fn a_successful_build_reports_cache_counters_misses_and_phases() {
    let w = World::new("report-hits");
    let a = repo(&w.path("app"));
    let r = w.build(&a, &[bundle("hits"), ("FAKE_PRODUCT", "app".to_string())]);
    assert_eq!(r.code(), 0, "{}", r.all());
    assert_eq!(kinds(&r), ["building", "phases", "top", "results", "products", "ok"], "{}", r.all());
    assert!(
        r.stderr().contains("agb: top misses: App 4") && r.stderr().contains("cache hit=126 miss=4 errors=0 warnings=0"),
        "{}",
        r.all()
    );

    let p4 = w.build(&a, &[bundle("p4")]);
    assert!(
        p4.stderr().contains("agb: uncached Swift: App (explicit modules off) — set SWIFT_ENABLE_EXPLICIT_MODULES=YES"),
        "{}",
        p4.all()
    );
}

// A7.10
#[test]
fn errors_in_a_build_that_succeeded_are_shown_apart_and_not_counted() {
    let w = World::new("report-nonfatal");
    let a = repo(&w.path("app"));
    let r = w.build(&a, &[bundle("error")]); // a recorded error, but xcodebuild exits 0
    assert_eq!(r.code(), 0, "{}", r.all());
    let err = r.stderr();
    assert!(!err.lines().any(|l| l.contains(": error: ") || l.starts_with("error: ")), "printed as a compiler error: {err}");
    assert!(
        err.lines().any(|l| l.starts_with("agb: error that did not fail the build: ") && l.contains("Cannot convert return expression")),
        "{err}"
    );
    let summary = err.lines().last().unwrap_or_default();
    assert!(summary.starts_with("agb: ok ") && summary.contains(" errors=0 warnings=1 "), "{summary}");
}

// A7
#[test]
fn failed_tests_are_named_with_their_reasons() {
    let w = World::new("report-tests");
    let a = repo(&w.path("app"));
    let r = w.run(&a, &["xcodebuild", "test", "-scheme", "CoreTests"], &[bundle("testfail"), ("FAKE_EXIT", "65".to_string())]);
    assert_eq!(r.code(), 65, "{}", r.all());
    assert!(
        r.stderr()
            .contains("agb: test failed: CoreTests/testAddition(): XCTAssertEqual failed: (\"1\") is not equal to (\"2\") - deliberate"),
        "{}",
        r.all()
    );
    assert!(!r.stderr().contains("stopped before building"), "{}", r.all());
}

// A7.11
#[test]
fn a_build_that_stopped_before_building_shows_what_xcodebuild_said_and_names_the_ignored_file() -> TestResult {
    let w = World::new("report-notbuilt");
    let a = repo(&w.path("app"));
    write(&a.join(".gitignore"), "*.generated\nPkg/Libraries/\n");
    commit_all(&a, "ignore the built framework");
    write(&a.join("Pkg/Libraries/Gen.xcframework/Info.plist"), "<plist/>\n");
    let raw = w.path("raw.log");
    write(
        &raw,
        "Resolve Package Graph\nxcodebuild: error: Could not resolve package dependencies:\n  main/Package.swift:5: Fatal error: Pkg/Libraries/Gen.xcframework is missing. Run once from the repo root: bash make-gen.sh\n",
    );
    let r = w.build(&a, &[bundle("notbuilt"), ("FAKE_EXIT", "74".to_string()), ("FAKE_OUTPUT", raw.to_string_lossy().into_owned())]);
    assert_eq!(r.code(), 74, "{}", r.all());
    let err = r.stderr();
    assert!(err.contains("error: xcodebuild encountered an error (74)"), "{err}");
    assert!(err.contains("agb: xcodebuild stopped before building; the last "), "{err}");
    assert!(err.contains("Pkg/Libraries/Gen.xcframework is missing. Run once from the repo root: bash make-gen.sh"), "{err}");
    assert!(
        err.contains("and run again:\nignored_inputs:\n  - Pkg\n"),
        "named from the relative path, as the top directory the slot lacks: {err}"
    );
    Ok(())
}

// A7.11
#[test]
fn a_failed_command_with_no_located_error_shows_its_own_output_not_the_raw_tail() {
    let w = World::new("report-script");
    let a = repo(&w.path("app"));
    let raw = w.path("raw.log");
    write(&raw, "PhaseScriptExecution Check\n    export A=1\nGen/flag missing; run make-gen.sh first\n** BUILD FAILED **\n");
    let r = w.build(&a, &[bundle("script"), ("FAKE_EXIT", "65".to_string()), ("FAKE_OUTPUT", raw.to_string_lossy().into_owned())]);
    assert_eq!(r.code(), 65, "{}", r.all());
    let err = r.stderr();
    let lines: Vec<&str> = err.lines().collect();
    let at = lines.iter().position(|l| *l == "agb: Run custom shell script 'Check' failed; its output:").expect(&err);
    assert_eq!(lines[at + 1], "Gen/flag missing; run make-gen.sh first", "{err}");
    assert!(!err.contains("stopped before building") && !err.contains("BUILD FAILED") && !err.contains("export A=1"), "{err}");

    // An error pinned to a source line explains itself: no command output, no raw tail.
    let compile = w.build(&a, &[bundle("error"), ("FAKE_EXIT", "65".to_string()), ("FAKE_OUTPUT", raw.to_string_lossy().into_owned())]);
    assert!(!compile.stderr().contains("its output:") && !compile.stderr().contains("stopped before building"), "{}", compile.all());
}

// A11.2
#[test]
fn a_path_written_relative_to_a_package_is_named_from_the_root() {
    let w = World::new("report-pkg-relative");
    let a = repo(&w.path("app"));
    write(&a.join("Mod/Bridge/Package.swift"), "// swift-tools-version:5.9\n");
    write(&a.join("Mod/Bridge/Sources/Kit/K.swift"), "let k = 1\n");
    write(&a.join(".gitignore"), "*.generated\nMod/Bridge/Sources/Gen/\n");
    commit_all(&a, "a package with a generated target");
    write(&a.join("Mod/Bridge/Sources/Gen/core_ffi.swift"), "let gen = 1\n");
    let raw = w.path("raw.log");
    write(&raw, "xcodebuild: error: Could not resolve package dependencies:\n  invalid custom path 'Sources/Gen' for target 'Gen'\n");
    let r = w.build(&a, &[bundle("notbuilt"), ("FAKE_EXIT", "74".to_string()), ("FAKE_OUTPUT", raw.to_string_lossy().into_owned())]);
    assert!(r.stderr().contains("invalid custom path 'Sources/Gen'"), "{}", r.all());
    assert!(r.stderr().contains("ignored_inputs:\n  - Mod/Bridge/Sources/Gen\n"), "{}", r.all());
}

// A11.8
#[test]
fn a_run_script_path_is_read_against_its_projects_directory() {
    let w = World::new("report-project-relative");
    let a = repo(&w.path("app"));
    // The project sits in a directory with no package manifest; a package elsewhere has the same ignored path.
    write(&a.join("xc/App.xcodeproj/project.pbxproj"), "// project\n");
    write(&a.join("Pkg/Package.swift"), "// swift-tools-version:5.9\n");
    write(&a.join(".gitignore"), "*.generated\nGen/\n");
    commit_all(&a, "a project in a subdirectory and a package");
    write(&a.join("xc/Gen/flag"), "1");
    write(&a.join("Pkg/Gen/flag"), "1");
    let raw = w.path("raw.log");
    write(&raw, "error: Gen/flag missing; run make-gen.sh first\n");
    let env = [bundle("notbuilt"), ("FAKE_EXIT", "65".to_string()), ("FAKE_OUTPUT", raw.to_string_lossy().into_owned())];
    let args = ["xcodebuild", "build", "-project", "xc/App.xcodeproj", "-scheme", "App"];
    let r = w.run(&a, &args, &env);
    assert!(r.stderr().contains("ignored_inputs:\n") && r.stderr().contains("\n  - xc/Gen\n"), "{}", r.all());

    write(&a.join(".agents/agent-build/config.yaml"), "ignored_inputs:\n  - xc/Gen\n");
    let declared = w.run(&a, &args, &env);
    assert!(!declared.stderr().contains("  - xc/Gen\n"), "declared, it is in the slot: {}", declared.all());
}
