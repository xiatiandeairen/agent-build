//! Git-ignored inputs (precondition P8): named when a failed build looks for one, mirrored when
//! the project declares it in `.agents/agent-build/config.yaml`.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use support::*;

const P8: &str = "agb: the build needs files that are in the worktree but not in the slot";

/// The paths the message lists to append under `ignored_inputs`.
fn named(stderr: &str) -> Vec<String> {
    let Some(at) = stderr.find(P8) else { return Vec::new() };
    stderr[at..].lines().skip(2).map_while(|l| l.strip_prefix("  - ")).map(str::to_string).collect()
}

fn tree(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).expect("read dir") {
        let p = entry.expect("entry").path();
        let name = p.file_name().expect("name").to_string_lossy().into_owned();
        let meta = fs::symlink_metadata(&p).expect("meta");
        if meta.is_dir() {
            out.extend(tree(&p).into_iter().map(|(n, c)| (format!("{name}/{n}"), c)));
        } else if meta.file_type().is_symlink() {
            out.push((name, fs::read_link(&p).expect("link").to_string_lossy().as_bytes().to_vec()));
        } else {
            out.push((format!("{name} mode={:o}", meta.permissions().mode() & 0o777), fs::read(&p).expect("read")));
        }
    }
    out.sort();
    out
}

// A11
#[test]
fn ignored_inputs_are_named_when_missing_and_mirrored_once_declared() -> TestResult {
    let w = World::new("ignored");
    let a = repo(&w.path("app"));
    write(&a.join("App/Gen.generated"), "enum Greeting {}\n");
    write(&a.join(".gitignore"), "*.generated\ngen/\n");
    commit_all(&a, "ignore gen");

    // Not declared: the failed build is told which ignored file it was missing; tracked files are not named.
    let fail = |file: &str| [("FAKE_ERROR", file.to_string()), ("FAKE_EXIT", "65".to_string())];
    let r = w.build(&a, &fail("App/Gen.generated"));
    assert_eq!(r.code(), 65, "{}", r.all());
    assert!(r.stderr().contains(".agents/agent-build/config.yaml and run again:\nignored_inputs:\n"), "{}", r.all());
    assert_eq!(named(&r.stderr()), ["App/Gen.generated"], "{}", r.all());
    let r = w.build(&a, &fail("App/A.swift"));
    assert!(!r.stderr().contains(P8), "{}", r.all());

    // Declared: files, directories, executables and symlinks arrive as they are.
    write(&a.join("gen/lib/core.h"), "int core(void);\n");
    write(&a.join("gen/tool"), "#!/bin/sh\n");
    fs::set_permissions(a.join("gen/tool"), fs::Permissions::from_mode(0o755))?;
    symlink("lib/core.h", a.join("gen/link.h"))?;
    write(&a.join(".agents/agent-build/config.yaml"), "ignored_inputs:\n  - App/Gen.generated\n  - gen/\n");
    let r = w.build(&a, &[]);
    assert_eq!(r.code(), 0, "{}", r.all());
    let slot = w.slot_src();
    assert_eq!(tree(&slot.join("gen")), tree(&a.join("gen")));
    assert_eq!(fs::read(slot.join("App/Gen.generated"))?, fs::read(a.join("App/Gen.generated"))?);
    assert!(!w.build(&a, &fail("App/Gen.generated")).stderr().contains(P8));

    // Changes: only the changed file is rewritten; additions and deletions follow the worktree.
    let before = mtimes(&slot, &["gen/tool", "App/Gen.generated"]);
    write(&a.join("gen/lib/core.h"), "int core(int);\n");
    write(&a.join("gen/lib/new.h"), "\n");
    fs::remove_file(a.join("gen/link.h"))?;
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert_eq!(tree(&slot.join("gen")), tree(&a.join("gen")));
    assert_eq!(mtimes(&slot, &["gen/tool", "App/Gen.generated"]), before, "unchanged ignored files were rewritten");

    // Compared by content: a change of the same size, a file the build rewrote in the slot, and a
    // new executable bit all arrive.
    let header = slot.join("gen/lib/core.h");
    write(&a.join("gen/lib/core.h"), "int core(own);\n");
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert_eq!(fs::read_to_string(&header)?, "int core(own);\n", "a same-size change was skipped");
    write(&header, "int core(bad);\n");
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert_eq!(fs::read_to_string(&header)?, "int core(own);\n", "a file rewritten in the slot was kept");
    fs::set_permissions(a.join("gen/lib/core.h"), fs::Permissions::from_mode(0o755))?;
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert_eq!(tree(&slot.join("gen")), tree(&a.join("gen")));

    // No longer declared: removed from the slot, so the build cannot use a stale copy.
    write(&a.join(".agents/agent-build/config.yaml"), "ignored_inputs:\n  - App/Gen.generated\n");
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert!(!slot.join("gen").exists());
    fs::remove_file(a.join("App/Gen.generated"))?;
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert!(!slot.join("App/Gen.generated").exists());

    // A broken project file is a usage error with its line; nothing is built.
    let count = w.path("count");
    write(&a.join(".agents/agent-build/config.yaml"), "ignored_inputs:\n  - ../outside\n");
    let r = w.build(&a, &[("FAKE_COUNT", count.to_string_lossy().into_owned())]);
    assert_eq!(r.code(), 64, "{}", r.all());
    assert!(r.stderr().contains(".agents/agent-build/config.yaml: line 2:"), "{}", r.all());
    assert!(!count.exists(), "xcodebuild ran with a bad project file");
    Ok(())
}

/// Sets `path`'s modification time to `secs` after the epoch.
fn set_mtime(path: &std::path::Path, secs: u64) {
    let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    fs::File::options().write(true).open(path).expect("open").set_modified(t).expect("set mtime");
}

// A11.4
#[test]
fn declared_inputs_follow_each_worktree_whatever_their_size_and_modification_time() -> TestResult {
    let w = World::new("ignored-worktrees");
    let a = repo(&w.path("app"));
    write(&a.join(".gitignore"), "gen/\n");
    commit_all(&a, "ignore gen");
    let b = w.path("b");
    git(&a, &["worktree", "add", "-q", "--detach", &b.to_string_lossy()]);
    let (in_a, in_b) = (a.join("gen/core.h"), b.join("gen/core.h"));
    for wt in [&a, &b] {
        write(&wt.join(".agents/agent-build/config.yaml"), "ignored_inputs:\n  - gen\n");
    }

    // Same size and modification time in both worktrees, different content: b gets its own.
    write(&in_a, "int a(void);\n");
    write(&in_b, "int b(void);\n");
    set_mtime(&in_a, 1_700_000_000);
    set_mtime(&in_b, 1_700_000_000);
    assert_eq!(w.build(&a, &[]).code(), 0);
    let in_slot = w.slot_src().join("gen/core.h");
    assert_eq!(w.build(&b, &[]).code(), 0);
    assert_eq!(fs::read_to_string(&in_slot)?, "int b(void);\n", "b built with a's input");

    // b's file is older than a's last build: the slot copy still gets a time after that build, so
    // a tool that rebuilds what is newer than its last build sees the change.
    assert_eq!(w.build(&a, &[]).code(), 0);
    write(&in_b, "int b(int, int);\n");
    set_mtime(&in_b, 1_600_000_000);
    let synced_after = std::time::SystemTime::now() - std::time::Duration::from_secs(1);
    assert_eq!(w.build(&b, &[]).code(), 0);
    assert_eq!(fs::read_to_string(&in_slot)?, "int b(int, int);\n");
    assert!(fs::metadata(&in_slot)?.modified()? >= synced_after, "the slot copy went back in time");

    // Same content, different modification times: switching does not rewrite or retime the copy.
    write(&in_a, "int same(void);\n");
    write(&in_b, "int same(void);\n");
    set_mtime(&in_a, 1_700_000_000);
    set_mtime(&in_b, 1_700_000_100);
    assert_eq!(w.build(&a, &[]).code(), 0);
    let before = mtimes(&w.slot_src(), &["gen/core.h"]);
    assert_eq!(w.build(&b, &[]).code(), 0);
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert_eq!(mtimes(&w.slot_src(), &["gen/core.h"]), before, "an unchanged input was rewritten on a switch");

    // The same worktree again, a change of the same size with its modification time put back.
    write(&in_a, "int diff(void);\n");
    set_mtime(&in_a, 1_700_000_000);
    assert_eq!(w.build(&a, &[]).code(), 0);
    assert_eq!(fs::read_to_string(&in_slot)?, "int diff(void);\n", "a change hidden by its old time was skipped");
    Ok(())
}

// A11.3
#[test]
fn missing_inputs_are_named_wherever_they_sit_and_as_they_would_be_declared() -> TestResult {
    let w = World::new("ignored-where");
    let sdk = repo(&w.path("sdk"));
    write(&sdk.join(".gitignore"), "*.xcframework/\n");
    commit_all(&sdk, "ignore binaries");
    let a = repo(&w.path("app"));
    git(&a, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", &sdk.to_string_lossy(), "External/SDK"]);
    write(&a.join(".gitignore"), "gen/\n");
    fs::create_dir_all(a.join("App"))?;
    symlink("../gen/G.swift", a.join("App/G.swift"))?;
    commit_all(&a, "submodule, ignored gen, a tracked link into it");
    write(&a.join("External/SDK/Core.xcframework/ios-arm64/Headers/Core.h"), "int core(void);\n");
    write(&a.join("gen/G.swift"), "enum G {}\n");
    write(&a.join("Nested/n.swift"), "enum N {}\n");
    git(&a.join("Nested"), &["init", "-q"]);
    let fail = |file: &str| [("FAKE_ERROR", file.to_string()), ("FAKE_EXIT", "65".to_string())];

    // In a submodule, deep inside an ignored directory: the whole directory is named, so declaring it brings every file.
    let r = w.build(&a, &fail("External/SDK/Core.xcframework/ios-arm64/Headers/Core.h"));
    assert_eq!(named(&r.stderr()), ["External/SDK/Core.xcframework"], "{}", r.all());
    // Through a tracked symbolic link: the file it points to is named, not the link sync already carries.
    let r = w.build(&a, &fail("App/G.swift"));
    assert_eq!(named(&r.stderr()), ["gen"], "{}", r.all());
    // In a nested repository sync leaves out.
    let r = w.build(&a, &fail("Nested/n.swift"));
    assert_eq!(named(&r.stderr()), ["Nested"], "{}", r.all());
    // Not in the worktree either: nothing a declaration would bring.
    assert!(!w.build(&a, &fail("gen/Absent.swift")).stderr().contains(P8));

    // Declared as named: the build finds them, and no longer names them.
    write(&a.join(".agents/agent-build/config.yaml"), "ignored_inputs:\n  - External/SDK/Core.xcframework\n  - gen\n");
    let r = w.build(&a, &fail("External/SDK/Core.xcframework/ios-arm64/Headers/Core.h"));
    assert!(!r.stderr().contains(P8), "{}", r.all());
    assert!(w.slot_src().join("External/SDK/Core.xcframework/ios-arm64/Headers/Core.h").exists());
    assert!(w.slot_src().join("App/G.swift").exists(), "the link resolves in the slot");

    // Many missing at once: every one is named in the first round, so declaring once is enough.
    let all: Vec<String> = (1..=12).map(|i| format!("External/SDK/F{i}.xcframework")).collect();
    all.iter().for_each(|f| write(&a.join(f).join("ios-arm64/Headers/F.h"), "int f(void);\n"));
    let headers: Vec<String> = all.iter().map(|f| format!("{f}/ios-arm64/Headers/F.h")).collect();
    let r = w.build(&a, &fail(&headers.join("\n")));
    assert_eq!(named(&r.stderr()), all, "{}", r.all());
    let declared: String = all.iter().map(|f| format!("  - {f}\n")).collect();
    write(&a.join(".agents/agent-build/config.yaml"), &format!("ignored_inputs:\n  - External/SDK/Core.xcframework\n  - gen\n{declared}"));
    let r = w.build(&a, &fail(&headers.join("\n")));
    assert!(!r.stderr().contains(P8), "{}", r.all());
    assert!(headers.iter().all(|h| w.slot_src().join(h).exists()));
    Ok(())
}

// A11.3
#[test]
fn missing_inputs_reached_through_ignored_links_are_named_as_sync_carries_them() -> TestResult {
    let w = World::new("ignored-links");
    let outside = w.path("outside");
    write(&outside.join("o.h"), "int o(void);\n");
    let a = repo(&w.path("app"));
    write(&a.join(".gitignore"), "Vendor/\nLinked\nOut\nTop\nMid\nReal/\n");
    commit_all(&a, "ignore vendored inputs and the links to them");
    write(&a.join("Vendor/v.h"), "int v(void);\n");
    symlink("Vendor", a.join("Linked"))?;
    symlink(&outside, a.join("Out"))?;
    write(&a.join("Real/r.h"), "int r(void);\n");
    symlink("Real", a.join("Mid"))?;
    symlink("Mid", a.join("Top"))?;
    let fail = |file: &str| [("FAKE_ERROR", file.to_string()), ("FAKE_EXIT", "65".to_string())];

    // An ignored link is named itself, as sync copies it, and so is what it points to, in one run;
    // an absolute link out of the worktree is named and nothing past it; a chain is named link by link.
    for (file, expected) in [("Linked/v.h", vec!["Linked", "Vendor"]), ("Out/o.h", vec!["Out"]), ("Top/r.h", vec!["Top", "Mid", "Real"])] {
        let _ = fs::remove_file(a.join(".agents/agent-build/config.yaml"));
        let r = w.build(&a, &fail(file));
        assert_eq!(named(&r.stderr()), expected, "{}", r.all());

        // Declared as named: the file resolves in the slot and nothing is named any more.
        let listed: String = expected.iter().map(|p| format!("  - {p}\n")).collect();
        write(&a.join(".agents/agent-build/config.yaml"), &format!("ignored_inputs:\n{listed}"));
        let r = w.build(&a, &fail(file));
        assert!(!r.stderr().contains(P8), "{}", r.all());
        assert!(w.slot_src().join(file).exists(), "{file} does not resolve in the slot");
    }
    Ok(())
}

// A11.5
#[test]
fn a_directory_only_a_warning_names_is_named() -> TestResult {
    // Recorded with the real Xcode: the library sits in the ignored Gen/lib, the errors say only
    // "Library 'foo' not found", and the path is in the warning "Search path '…/Gen/lib' not found".
    let w = World::new("ignored-warning");
    let a = repo(&w.path("app"));
    write(&a.join(".gitignore"), "Gen/\n");
    commit_all(&a, "ignore Gen");
    let fail = [("FAKE_XCRESULT", fixture("xcresult/searchpath").to_string_lossy().into_owned()), ("FAKE_EXIT", "65".to_string())];

    // The worktree has no Gen/lib either: the warning is about something the build does not get anyway.
    let r = w.build(&a, &fail);
    assert_eq!(r.code(), 65, "{}", r.all());
    assert!(!r.stderr().contains(P8), "{}", r.all());

    write(&a.join("Gen/lib/libfoo.a"), "archive\n");
    let r = w.build(&a, &fail);
    assert_eq!(named(&r.stderr()), ["Gen"], "{}", r.all());
    Ok(())
}

// A11.5
#[test]
fn a_search_path_in_a_warning_is_not_named_for_a_compilers_error() {
    // stalepath: the compiler error recorded in `error` with the warning recorded in `searchpath`.
    // An earlier build left Gen/lib in the worktree; the build failed on a line of App.swift.
    let w = World::new("ignored-stale-warning");
    let a = repo(&w.path("app"));
    write(&a.join(".gitignore"), "Gen/\n");
    commit_all(&a, "ignore Gen");
    write(&a.join("Gen/lib/libstale.a"), "archive\n");
    let fail = [("FAKE_XCRESULT", fixture("xcresult/stalepath").to_string_lossy().into_owned()), ("FAKE_EXIT", "65".to_string())];
    let r = w.build(&a, &fail);
    assert_eq!(r.code(), 65, "{}", r.all());
    assert!(r.stderr().contains("Cannot convert return expression"), "{}", r.all());
    assert!(!r.stderr().contains(P8), "{}", r.all());
}

// A11.9
#[test]
fn a_path_the_project_keeps_as_generated_is_not_offered_for_declaring() {
    let w = World::new("ignored-kept");
    let a = repo(&w.path("app"));
    write(&a.join(".gitignore"), "Gen/\n");
    write(&a.join(".agents/agent-build/config.yaml"), "keep_generated:\n  - Gen/Kept.xcframework\n");
    commit_all(&a, "ignore Gen");
    write(&a.join("Gen/Kept.xcframework/Info.plist"), "kept\n");
    write(&a.join("Gen/Other.xcframework/Info.plist"), "other\n");
    let fail = |files: &str| [("FAKE_ERROR", files.to_string()), ("FAKE_EXIT", "65".to_string())];

    let r = w.build(&a, &fail("Gen/Kept.xcframework/Info.plist\nGen/Other.xcframework/Info.plist"));
    assert_eq!(named(&r.stderr()), ["Gen/Other.xcframework"], "{}", r.all());
    assert!(!r.stderr().contains("Kept.xcframework\n") && !r.stderr().contains("- Gen/Kept"), "{}", r.all());
    // Declaring it would be refused (A30.7): naming it would send the agent into that refusal.
    let r = w.build(&a, &fail("Gen/Kept.xcframework/Info.plist"));
    assert!(!r.stderr().contains(P8), "{}", r.all());
    assert!(!r.stderr().contains("next:"), "{}", r.all());
}
