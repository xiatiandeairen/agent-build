//! The version rules of `scripts/release.sh` (RELEASING.md), run by `scripts/release-test.sh` in
//! temporary git repos with a fake gh: no network, this repository untouched.
use std::process::Command;

// A38
#[test]
fn release_versions_follow_the_rules() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/release-test.sh");
    let out = Command::new("bash").arg(script).output();
    let Ok(out) = out else { panic!("cannot run {script}") };
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{text}");
    for case in [
        "breaking refuses a patch",
        "minor without its milestone refused",
        "milestone without a goal refused",
        "breaking in the newest of many commits is seen",
        "first release needs its milestone",
        "explicit version past the line must end in .0",
        "type! subject is seen",
        "huge commit body without a mark -> patch",
    ] {
        assert!(text.lines().any(|l| l == format!("ok    {case}")), "case not run: {case}\n{text}");
    }
}
