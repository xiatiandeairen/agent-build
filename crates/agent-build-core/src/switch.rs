//! When the slot changes hands. Git-ignored files a build makes in the slot (generated code, a
//! virtual environment, `build/`) belong to the worktree that built: kept while the same worktree
//! builds in a row, so its builds stay incremental; cleared when another worktree syncs, except the
//! paths that worktree declares (precondition P8). So the slot is that worktree's clean checkout plus
//! its declared inputs, and an input it did not declare is missing, not silently borrowed.

/// Who the slot was last synced for: the worktree's path, and the inode of its `.git`, so a new
/// clone at the same path (a CI runner's next checkout) counts as another worktree.
pub fn identity(worktree: &str, git_inode: u64) -> String {
    format!("{worktree}\n{git_inode}\n")
}

/// Whether the slot was last synced for someone else. `last` is `None` when nothing is recorded:
/// a new slot, one from before this record existed, or a sync that was cut short (the record is
/// removed before the slot changes and written back after the sync completes).
pub fn switched(last: Option<&str>, current: &str) -> bool {
    last != Some(current)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    Keep,
    Remove,
    /// A directory git lists as one ignored entry, with a declared path inside: decide per entry.
    Descend,
}

/// What clearing does with an ignored `path` (relative, no trailing `/`), given the declared paths.
pub fn fate(path: &str, declared: &[String]) -> Fate {
    if declared.iter().any(|d| d == path || inside(path, d)) {
        Fate::Keep
    } else if declared.iter().any(|d| inside(d, path)) {
        Fate::Descend
    } else {
        Fate::Remove
    }
}

/// The declared paths inside the submodule at `dir`, relative to it.
pub fn under(declared: &[String], dir: &str) -> Vec<String> {
    declared.iter().filter_map(|d| d.strip_prefix(dir)?.strip_prefix('/')).map(String::from).collect()
}

/// The build script a package manifest (`Cargo.toml`) runs, relative to the manifest's directory:
/// `build = "<path>"`, or `build.rs`, which cargo runs when it exists. `None` for a manifest
/// without `[package]` (a virtual workspace) or with `build = false`.
///
/// Why it matters on a switch: cargo reruns a build script only when a path it lists in
/// `rerun-if-changed` is missing or newer than its last run, or when the script itself changed.
/// Files a build script wrote into the source tree are cleared with the other ignored files, while
/// the record that it ran stays in the slot's `target/`; making the script newer is cargo's own way
/// to have it run again (cargo book, build scripts: "the script will be re-run after it has been
/// recompiled").
pub fn build_script(manifest: &str) -> Option<String> {
    let mut in_package = false;
    let mut script = None;
    let mut is_package = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            in_package = line.trim_end_matches(|c: char| c != ']') == "[package]";
            is_package |= in_package;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        if !in_package || key.trim() != "build" {
            continue;
        }
        let value = value.trim();
        script = match value.strip_prefix('"').and_then(|v| v.split_once('"')) {
            Some((path, _)) => Some(Some(path.to_string())),
            None if value.starts_with("false") => Some(None),
            None => None, // `true`, or a form cargo would reject: the default
        };
    }
    if !is_package {
        return None;
    }
    script.unwrap_or_else(|| Some("build.rs".to_string()))
}

/// `path` is strictly inside the directory `dir`.
fn inside(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(paths: &[&str]) -> Vec<String> {
        paths.iter().map(|p| p.to_string()).collect()
    }

    // A30.1
    #[test]
    fn ignored_paths_are_kept_only_when_declared_or_holding_a_declared_path() {
        let declared = d(&["Vendor/Keep/Core.xcframework", "App/Shared.generated", "gen"]);
        assert_eq!(fate("App/Shared.generated", &declared), Fate::Keep);
        assert_eq!(fate("gen/lib/core.h", &declared), Fate::Keep, "inside a declared directory: mirrored, not cleared");
        assert_eq!(fate("Vendor", &declared), Fate::Descend, "git folds the ignored directory into one entry");
        assert_eq!(fate("Vendor/Keep", &declared), Fate::Descend);
        assert_eq!(fate("Vendor/Other", &declared), Fate::Remove);
        assert_eq!(fate("venv", &declared), Fate::Remove);
        assert_eq!(fate("generated", &declared), Fate::Remove, "a name that only starts like a declared one");
        assert_eq!(fate("Vendor/Keep/Core.xcframework2", &declared), Fate::Remove);
        assert_eq!(fate("anything", &[]), Fate::Remove);

        let declared = d(&["External/SDK/Keep.xcframework", "External/SDKs/x", "External/SDK"]);
        assert_eq!(under(&declared, "External/SDK"), d(&["Keep.xcframework"]));
        assert_eq!(under(&declared, "Other"), Vec::<String>::new());
    }

    // A30.4
    #[test]
    fn a_manifest_names_its_build_script_or_the_default() {
        let s = |p: &str| Some(p.to_string());
        assert_eq!(build_script("[package]\nname = \"x\"\n"), s("build.rs"));
        assert_eq!(build_script("[package]\nname = \"x\"\nbuild = \"tools/gen.rs\" # codegen\n"), s("tools/gen.rs"));
        assert_eq!(build_script("[package]\nbuild=false\n"), None);
        assert_eq!(build_script("[package]\nbuild = true\n"), s("build.rs"));
        assert_eq!(build_script("[workspace]\nmembers = [\"a\"]\n"), None, "a virtual workspace runs no build script");
        assert_eq!(build_script("[package] # p\nname = \"x\"\n[features]\nbuild = []\n"), s("build.rs"), "`build` of another table");
        assert_eq!(build_script("[package]\nbuild-dir = \"x\"\n# build = \"y.rs\"\n"), s("build.rs"));
        assert_eq!(build_script("[workspace]\n[package]\nname = \"root\"\n"), s("build.rs"));
    }

    // A30.1
    #[test]
    fn the_slot_is_cleared_unless_the_same_checkout_synced_it_last() {
        let a = identity("/w/app", 7);
        assert!(!switched(Some(&a), &a));
        assert!(switched(Some(&a), &identity("/w/app-b", 8)));
        assert!(switched(Some(&a), &identity("/w/app", 9)), "a new clone at the same path");
        assert!(switched(None, &a), "nothing recorded: a new slot or a sync cut short");
        assert!(switched(Some(""), &a));
    }
}
