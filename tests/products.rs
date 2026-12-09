//! Whose test products a run uses: the slot's DerivedData is shared by every worktree of the
//! project, so `test-without-building` by scheme runs only what this worktree built for testing,
//! a build hands on no other worktree's `.xctestrun`, and a relative `-testProductsPath` stays in
//! the caller's worktree.
mod support;

use std::fs;
use std::path::{Path, PathBuf};
use support::*;

fn products(worktree: &Path) -> PathBuf {
    worktree.join(".agents/agent-build/output/Products")
}

fn xctestrun(worktree: &Path) -> Option<String> {
    fs::read_to_string(products(worktree).join("App_macosx.xctestrun")).ok()
}

/// Two worktrees, `a` and `b`, of one repository.
fn pair(w: &World) -> (PathBuf, PathBuf) {
    let a = repo(&w.path("a"));
    let b = w.path("b");
    git(&a, &["worktree", "add", "-q", "-b", "other", &b.to_string_lossy()]);
    (a, b)
}

/// Runs `step` ("bft", "build", "test" or "twb", the last by scheme) in `dir`; a build leaves
/// products saying `who`, and one for testing an `.xctestrun` too.
fn step(w: &World, dir: &Path, step: &str, who: &str, count: &Path) -> Run {
    let action = match step {
        "bft" => "build-for-testing",
        "twb" => "test-without-building",
        other => other,
    };
    let mut env = vec![("FAKE_COUNT", count.to_string_lossy().into_owned())];
    if step != "twb" {
        env.push(("FAKE_PRODUCT", who.to_string()));
    }
    if step == "bft" || step == "test" {
        env.push(("FAKE_XCTESTRUN", who.to_string()));
    }
    w.run(dir, &["xcodebuild", action, "-scheme", "App"], &env)
}

fn calls(count: &Path) -> usize {
    fs::read_to_string(count).map(|s| s.lines().count()).unwrap_or(0)
}

// A14.1
#[test]
fn testing_by_scheme_runs_only_tests_this_worktree_built_since_anyone_else_built() {
    // (sequence, steps as worktree:step, whether a's closing `twb -scheme` runs)
    let sequences: [(&str, &[&str], bool); 6] = [
        ("a", &["a:bft", "b:bft"], false),
        ("b", &["a:bft"], true),
        ("c", &["b:bft", "a:build"], false),
        ("d", &["a:bft", "a:build"], true),
        ("e", &["a:bft", "b:build"], false),
        ("f", &["b:test"], false),
    ];
    for (name, steps, runs) in sequences {
        let w = World::new(&format!("products-{name}"));
        let (a, b) = pair(&w);
        let count = w.path("count");
        for s in steps {
            let (who, what) = s.split_once(':').unwrap_or_default();
            let r = step(&w, if who == "a" { &a } else { &b }, what, who, &count);
            assert_eq!(r.code(), 0, "{name} {s}: {}", r.all());
        }
        let before = calls(&count);
        let twb = step(&w, &a, "twb", "a", &count);
        if runs {
            assert_eq!(twb.code(), 0, "{name}: refused this worktree's own tests: {}", twb.all());
            assert_eq!(calls(&count), before + 1, "{name}");
        } else {
            assert_eq!(twb.code(), 64, "{name}: ran tests another worktree built: {}", twb.all());
            assert_eq!(calls(&count), before, "{name}: xcodebuild ran");
            let line = twb.stderr().lines().find(|l| l.starts_with("agb: refused: ")).map(str::to_string);
            assert!(line.is_some(), "{name}: {}", twb.all());
            if xctestrun(&a).is_some() {
                let own = products(&a).join("App_macosx.xctestrun");
                assert!(line.unwrap_or_default().contains(&format!("-xctestrun {}", own.display())), "{name}: {}", twb.all());
            }
        }
    }
}

// A14.1
#[test]
fn testing_from_the_outputs_xctestrun_or_after_a_failed_build_for_testing() {
    let w = World::new("products-named");
    let (a, b) = pair(&w);
    let count = w.path("count");
    assert_eq!(step(&w, &a, "bft", "a", &count).code(), 0);
    assert_eq!(step(&w, &b, "bft", "b", &count).code(), 0);
    let own = products(&a).join("App_macosx.xctestrun");
    let named = w.run(&a, &["xcodebuild", "test-without-building", "-xctestrun", &own.to_string_lossy()], &[]);
    assert_eq!(named.code(), 0, "the output's own .xctestrun was refused: {}", named.all());
    let only = w.run(&a, &["xcodebuild", "test-without-building", "-scheme", "App", "-only-testing:T/T/t"], &[]);
    assert_eq!(only.code(), 64, "{}", only.all());

    let failed = w.run(&a, &["xcodebuild", "build-for-testing", "-scheme", "App"], &[("FAKE_EXIT", "65".to_string())]);
    assert_eq!(failed.code(), 65);
    assert_eq!(step(&w, &a, "twb", "a", &count).code(), 64, "a failed build-for-testing claimed the slot's tests");
    assert_eq!(step(&w, &b, "twb", "b", &count).code(), 64, "a's failed build left the tests b's");
}

// A14.2
#[test]
fn a_build_hands_on_no_other_worktrees_xctestrun() {
    let w = World::new("products-xctestrun");
    let (a, b) = pair(&w);
    let count = w.path("count");
    assert_eq!(step(&w, &b, "bft", "b", &count).code(), 0);
    assert_eq!(xctestrun(&b).as_deref(), Some("b\n"));
    let build = w.run(&a, &["xcodebuild", "build", "-scheme", "App"], &[("FAKE_PRODUCT", "a".to_string())]);
    assert_eq!(build.code(), 0, "{}", build.all());
    assert!(products(&a).join("Debug/App.app/App").is_file(), "{}", build.all());
    assert_eq!(xctestrun(&a), None, "a's build handed on b's .xctestrun");
    assert_eq!(xctestrun(&b).as_deref(), Some("b\n"), "a's build changed b's output");
    assert_eq!(step(&w, &a, "bft", "a", &count).code(), 0);
    assert_eq!(xctestrun(&a).as_deref(), Some("a\n"));
}

// A14.3
#[test]
fn a_relative_test_products_path_stays_in_the_callers_worktree() {
    let w = World::new("products-path");
    let (a, _) = pair(&w);
    let args = w.path("args");
    let env = [("FAKE_ARGS", args.to_string_lossy().into_owned())];
    let given = |r: &Run| {
        assert_eq!(r.code(), 0, "{}", r.all());
        let text = fs::read_to_string(&args).unwrap_or_default();
        text.lines().skip_while(|l| *l != "-testProductsPath").nth(1).unwrap_or_default().to_string()
    };
    let sub = a.join("App");
    let bft = w.run(&sub, &["xcodebuild", "build-for-testing", "-scheme", "App", "-testProductsPath", "tp/V.xctestproducts"], &env);
    assert_eq!(PathBuf::from(given(&bft)), sub.join("tp/V.xctestproducts"));
    let twb = w.run(&a, &["xcodebuild", "test-without-building", "-testProductsPath", "../U.xctestproducts"], &env);
    assert_eq!(PathBuf::from(given(&twb)), a.join("../U.xctestproducts"), "{}", twb.all());
    let inside = a.join("tp/W.xctestproducts").to_string_lossy().into_owned();
    let abs = w.run(&a, &["xcodebuild", "build-for-testing", "-scheme", "App", "-testProductsPath", &inside], &env);
    assert_eq!(given(&abs), inside, "an absolute path in the worktree was pointed at the slot");
}
