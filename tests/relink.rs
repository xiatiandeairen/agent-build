//! Products whose run paths point into the slot (SwiftPM's `PackageFrameworks`) load the worktree's
//! own copy, not what another worktree last built into the slot (D10). Real clang, install_name_tool
//! and codesign; the fake xcodebuild builds a tiny macOS app that prints what its dynamic library says.
#![allow(clippy::expect_used)] // test helpers: a failed setup step should stop the test with its message
mod support;

use agent_build_core::slot;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use support::*;

fn products(worktree: &Path) -> PathBuf {
    worktree.join(".agents/agent-build/output/Products")
}

fn app(worktree: &Path) -> PathBuf {
    products(worktree).join("Debug/App.app/App")
}

/// The products in the slot's one container DerivedData (these repositories have one container).
fn slot_products(w: &World) -> PathBuf {
    let dds = w.slot_src().parent().expect("slot root").join("DerivedData");
    let mut dirs: Vec<PathBuf> = fs::read_dir(&dds).expect("read DerivedData").flatten().map(|e| e.path()).collect();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    dirs.remove(0).join("Build/Products")
}

fn says(binary: &Path) -> String {
    let out = Command::new(binary).output().expect("run the app");
    assert!(out.status.success(), "{} failed: {}", binary.display(), String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn rpaths(binary: &Path) -> Vec<String> {
    let out = Command::new("otool").arg("-l").arg(binary).output().expect("otool");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let lines: Vec<&str> = text.lines().collect();
    lines
        .windows(3)
        .filter(|w| w[0].trim() == "cmd LC_RPATH")
        .filter_map(|w| w[2].trim().strip_prefix("path ").map(|p| p.split(" (offset").next().unwrap_or(p).to_string()))
        .collect()
}

fn signed(path: &Path) -> bool {
    Command::new("codesign").args(["-v", "--strict"]).arg(path).status().expect("codesign").success()
}

fn two_worktrees(w: &World) -> (PathBuf, PathBuf) {
    let a = repo(&w.path("a"));
    let b = w.path("b");
    git(&a, &["worktree", "add", "-q", "-b", "other", &b.to_string_lossy()]);
    (a, b)
}

fn dylib(text: &str) -> Vec<(&'static str, String)> {
    vec![("FAKE_DYLIB", text.to_string())]
}

// A29.2
#[test]
fn the_output_loads_its_own_library_after_another_worktree_builds() -> TestResult {
    let w = World::new("relink");
    let (a, b) = two_worktrees(&w);
    let first = w.build(&a, &dylib("built in a"));
    assert_eq!(first.code(), 0, "{}", first.all());
    let other = w.build(&b, &dylib("built in b"));
    assert_eq!(other.code(), 0, "{}", other.all());

    let slot_app = slot_products(&w).join("Debug/App.app/App");
    assert_eq!(says(&slot_app), "built in b", "the slot holds b's build");
    assert_eq!(says(&app(&a)), "built in a", "a's output loaded the slot's library");
    assert_eq!(says(&app(&b)), "built in b");

    let link = rpaths(&app(&a)).into_iter().find(|p| p.contains("/out/")).expect("a run path to the link");
    let link = PathBuf::from(link.trim_end_matches("/Debug/PackageFrameworks"));
    assert_eq!(fs::read_link(&link)?, products(&a), "the link points at a's output");
    let out = w.slot_src().parent().expect("slot root").join("out");
    assert_eq!(link.parent().expect("out").canonicalize()?, out.canonicalize()?, "the link is not in the slot");
    assert!(signed(&products(&a).join("Debug/App.app")), "a's app is not validly signed");
    let slot_rpaths = rpaths(&slot_app);
    assert!(
        slot_rpaths.iter().any(|p| p.contains("/DerivedData/") && p.ends_with("/Build/Products/Debug/PackageFrameworks")),
        "the slot's own copy was changed: {slot_rpaths:?}"
    );
    assert!(!products(&a).parent().expect("output").join(".staging").exists());
    Ok(())
}

// A29.3
#[test]
fn nothing_changes_when_the_run_path_finds_nothing_in_the_slot() -> TestResult {
    let w = World::new("relink-static");
    let a = repo(&w.path("a"));
    let run = w.build(&a, &dylib("-"));
    assert_eq!(run.code(), 0, "{}", run.all());
    let slot_app = slot_products(&w).join("Debug/App.app/App");
    assert_eq!(fs::read(app(&a))?, fs::read(&slot_app)?, "the output's copy differs from the slot's");
    assert!(!w.slot_src().parent().expect("slot root").join("out").exists(), "a link was made for nothing");
    assert!(!run.stderr().contains("rpath"), "{}", run.all());

    let plain = w.build(&a, &[("FAKE_PRODUCT", "a".to_string())]); // no Mach-O at all
    assert_eq!(plain.code(), 0, "{}", plain.all());
    assert_eq!(fs::read_to_string(app(&a))?, "a\n");
    Ok(())
}

// A29.4
#[test]
fn a_failed_relink_hands_over_no_products() -> TestResult {
    let w = World::new("relink-blocked");
    let a = repo(&w.path("a"));
    let warm = w.build(&a, &dylib("-")); // makes the slot, so the link's place can be taken
    assert_eq!(warm.code(), 0, "{}", warm.all());
    let root = w.slot_src().parent().expect("slot root").to_path_buf();
    let slot = slot::slot_paths(
        root.parent().expect("slots").parent().expect("cache"),
        std::path::Path::new("/unused"),
        &root.file_name().expect("name").to_string_lossy(),
    );
    write(&slot.out_link(&a.to_string_lossy()), "in the way\n");
    let run = w.build(&a, &dylib("built in a"));
    assert!(run.stderr().contains("agb: cannot copy the products"), "{}", run.all());
    assert!(run.stderr().contains("in the way"), "{}", run.all());
    assert!(!run.stderr().contains("agb: products="), "{}", run.all());
    assert!(!products(&a).parent().expect("output").join(".staging").exists(), "a half-changed copy was left behind");
    Ok(())
}

fn slot_root(w: &World) -> PathBuf {
    w.slot_src().parent().expect("slot root").to_path_buf()
}

/// The certificate that signed `path` and its team, as `codesign -dvv` names them.
fn signer(path: &Path) -> (String, String) {
    let out = Command::new("codesign").arg("-dvv").arg(path).output().expect("codesign");
    let text = String::from_utf8_lossy(&out.stderr).into_owned();
    let field = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).unwrap_or_default().to_string();
    (field("Authority="), field("TeamIdentifier="))
}

/// A valid code signing identity in the keychains this user signs with, as its SHA-1.
fn identity() -> Option<String> {
    let out = Command::new("security").args(["find-identity", "-v", "-p", "codesigning"]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().find_map(|l| l.split_whitespace().nth(1).filter(|h| h.len() == 40).map(str::to_string))
}

/// A keychain of its own, outside the user's search list, holding a self-signed code signing
/// certificate named `name`: the build can sign with it, agb cannot find it to sign again.
fn private_keychain(dir: &Path, name: &str) -> PathBuf {
    fs::create_dir_all(dir).expect("keychain dir");
    let run = |program: &str, args: &[&str]| {
        let out = Command::new(program).args(args).current_dir(dir).output().expect(program);
        assert!(out.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    let subject = format!("/CN={name}");
    run(
        "/usr/bin/openssl",
        &[
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            "k.pem",
            "-out",
            "c.pem",
            "-days",
            "2",
            "-subj",
            &subject,
            "-addext",
            "keyUsage=critical,digitalSignature",
            "-addext",
            "extendedKeyUsage=critical,codeSigning",
        ],
    );
    run("/usr/bin/openssl", &["pkcs12", "-export", "-inkey", "k.pem", "-in", "c.pem", "-out", "i.p12", "-passout", "pass:x"]);
    let keychain = dir.join("test.keychain");
    let kc = keychain.to_string_lossy().into_owned();
    run("security", &["create-keychain", "-p", "x", &kc]);
    run("security", &["unlock-keychain", "-p", "x", &kc]);
    run("security", &["import", "i.p12", "-k", &kc, "-P", "x", "-T", "/usr/bin/codesign"]);
    run("security", &["set-key-partition-list", "-S", "apple-tool:,apple:", "-s", "-k", "x", &kc]);
    keychain
}

// A29.5
#[test]
fn an_output_signed_with_a_certificate_is_signed_again_with_it() -> TestResult {
    let Some(sha1) = identity() else {
        eprintln!("skipped: no valid code signing identity in this user's keychains");
        return Ok(());
    };
    let w = World::new("relink-identity");
    let (a, b) = two_worktrees(&w);
    // the user's own home, where the keychain search list is: the test world's has no keychains
    let home = std::env::var("HOME")?;
    let first = w.build(&a, &[("FAKE_DYLIB", "built in a".to_string()), ("FAKE_SIGN", sha1), ("HOME", home)]);
    assert_eq!(first.code(), 0, "{}", first.all());
    assert!(!first.stderr().contains("still loads libraries from the slot"), "{}", first.all());
    let other = w.build(&b, &dylib("built in b"));
    assert_eq!(other.code(), 0, "{}", other.all());

    assert_eq!(says(&app(&a)), "built in a", "a's output loaded the slot's library");
    assert!(rpaths(&app(&a)).iter().any(|p| p.contains("/out/")), "{:?}", rpaths(&app(&a)));
    let bundle = products(&a).join("Debug/App.app");
    assert!(signed(&bundle), "a's app is not validly signed");
    let (authority, team) = signer(&bundle);
    assert!(!authority.is_empty() && team != "not set", "signed ad hoc instead: {authority} {team}");
    let original = Command::new("codesign").arg("-dvv").arg(slot_products(&w).join("Debug/App.app")).output()?;
    assert!(String::from_utf8_lossy(&original.stderr).contains("Signature=adhoc"), "b's build in the slot is ad hoc");
    Ok(())
}

// A29.6
#[test]
fn a_certificate_that_cannot_sign_again_leaves_the_product_as_built() -> TestResult {
    let w = World::new("relink-no-identity");
    let a = repo(&w.path("a"));
    let keychain = private_keychain(&w.path("keychain"), "agb test signer");
    let env = [
        ("FAKE_DYLIB", "built in a".to_string()),
        ("FAKE_SIGN", "agb test signer".to_string()),
        ("FAKE_KEYCHAIN", keychain.to_string_lossy().into_owned()),
    ];
    let run = w.build(&a, &env);
    let _ = Command::new("security").arg("delete-keychain").arg(&keychain).status();
    assert_eq!(run.code(), 0, "{}", run.all());
    let note = run.stderr().lines().find(|l| l.contains("still loads libraries from the slot")).map(str::to_string);
    let note = note.unwrap_or_else(|| panic!("no line about it: {}", run.all()));
    assert!(note.starts_with("agb: ") && note.contains("App.app") && note.contains("agb test signer"), "{note}");
    assert!(run.stderr().contains("agb: products="), "{}", run.all());
    let slot_app = slot_products(&w).join("Debug/App.app");
    assert_eq!(fs::read(app(&a))?, fs::read(slot_app.join("App"))?, "the output's copy was changed");
    assert_eq!(signer(&products(&a).join("Debug/App.app")).0, "agb test signer");
    assert!(!slot_root(&w).join("out").exists(), "a link was made for nothing");
    Ok(())
}

// A29.7
#[test]
fn a_device_build_is_left_as_built() -> TestResult {
    let w = World::new("relink-device");
    let a = repo(&w.path("a"));
    // signed, as Xcode signs every device build: ld leaves one for iOS unsigned, which agb would skip anyway
    let env = [("FAKE_DYLIB", "built in a".to_string()), ("FAKE_PLATFORM", "ios".to_string()), ("FAKE_SIGN", "-".to_string())];
    let run = w.build(&a, &env);
    assert_eq!(run.code(), 0, "{}", run.all());
    let slot_app = slot_products(&w).join("Debug-iphoneos/App.app/App");
    assert!(
        rpaths(&slot_app).iter().any(|p| p.contains("/DerivedData/") && p.ends_with("/Build/Products/Debug-iphoneos/PackageFrameworks"))
    );
    assert_eq!(fs::read(products(&a).join("Debug-iphoneos/App.app/App"))?, fs::read(&slot_app)?, "the device build was changed");
    assert!(!slot_root(&w).join("out").exists(), "a link was made for a device build");
    assert!(!run.stderr().contains("still loads libraries from the slot"), "{}", run.all());
    Ok(())
}
