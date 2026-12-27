//! What a checkout in the slot held after a sync, for the next one to compare with: its directories
//! and its symbolic links. Neither git nor cargo can tell later. Git keeps no record of directories,
//! so one whose files are gone stays. Cargo looks at the times of files, not at links: one that leads
//! elsewhere now looks unchanged when both the old file and the new one are older than the build.
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    File,
    /// A symbolic link and what it says.
    Link(String),
    /// A submodule: a checkout with a layout of its own.
    Submodule,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Layout {
    /// Every directory holding files, relative to the checkout. True for a unit: a crate or a submodule.
    dirs: BTreeMap<String, bool>,
    links: BTreeMap<String, String>,
}

/// A path that was a link, is one, or both, and no longer leads where it did.
#[derive(Debug, PartialEq, Eq)]
pub struct Relinked {
    pub path: String,
    /// `None`: it was no link, but a directory (`was_dir`), a file or nothing.
    pub old: Option<String>,
    pub was_dir: bool,
    /// `None`: it is a file or a directory now.
    pub new: Option<String>,
}

impl Layout {
    pub fn of(files: &BTreeMap<String, Kind>) -> Layout {
        let mut layout = Layout::default();
        for (path, kind) in files {
            layout.add_dirs(path, *kind == Kind::Submodule);
            if let Kind::Link(to) = kind {
                layout.links.insert(path.clone(), to.clone());
            }
        }
        layout
    }

    /// Adds the directories `path`'s file, or submodule, is or was in.
    pub fn add_dirs(&mut self, path: &str, submodule: bool) {
        if submodule {
            self.add_dir(path, true);
        }
        let mut unit = path.ends_with("/Cargo.toml");
        let mut below = path;
        while let Some((dir, _)) = below.rsplit_once('/') {
            self.add_dir(dir, unit);
            unit = false;
            below = dir;
        }
    }

    pub fn add_dir(&mut self, dir: &str, unit: bool) {
        *self.dirs.entry(dir.to_string()).or_default() |= unit;
    }

    /// Takes over what still matters of `last`. Which directories were a crate: one that lost its
    /// `Cargo.toml` first and its other files later still goes as one. And where a link led whose path
    /// holds nothing now: what was built through it is still there when the link comes back.
    pub fn carry_over(&mut self, last: &Layout, files: &BTreeMap<String, Kind>) {
        for (path, to) in &last.links {
            if !files.contains_key(path) && !self.dirs.contains_key(path) {
                self.links.insert(path.clone(), to.clone());
            }
        }
        for (dir, unit) in &mut self.dirs {
            *unit |= last.dirs.get(dir).is_some_and(|u| *u);
        }
    }

    /// The directories of this layout that `now` does not have, inner ones first, and whether each
    /// is a unit, which goes with all a build put in it. Of any other directory only the files were
    /// the worktree's.
    pub fn gone(&self, now: &Layout) -> Vec<(String, bool)> {
        self.dirs.iter().rev().filter(|(dir, _)| !now.dirs.contains_key(*dir)).map(|(dir, unit)| (dir.clone(), *unit)).collect()
    }

    /// The links that lead elsewhere than in `last`, or gave way to a file or a directory.
    pub fn relinked(&self, last: &Layout) -> Vec<Relinked> {
        let gone = last.links.iter().filter(|(path, _)| !self.links.contains_key(*path));
        let gone = gone.map(|(path, old)| Relinked { path: path.clone(), old: Some(old.clone()), was_dir: false, new: None });
        let now = self.links.iter().filter(|(path, to)| last.links.get(*path) != Some(to));
        now.map(|(path, to)| Relinked {
            path: path.clone(),
            old: last.links.get(path).cloned(),
            was_dir: last.dirs.contains_key(path),
            new: Some(to.clone()),
        })
        .chain(gone)
        .collect()
    }

    pub fn parse(text: &str) -> Layout {
        let mut layout = Layout::default();
        let mut entries = text.split('\0');
        while let Some(entry) = entries.next() {
            match entry.split_once(' ') {
                Some(("dir", dir)) => layout.add_dir(dir, false),
                Some(("unit", dir)) => layout.add_dir(dir, true),
                Some(("link", path)) => {
                    if let Some(to) = entries.next() {
                        layout.links.insert(path.to_string(), to.to_string());
                    }
                }
                _ => {}
            }
        }
        layout
    }

    /// Entries end with NUL: a path may hold any other character.
    pub fn text(&self) -> String {
        let dirs = self.dirs.iter().map(|(dir, unit)| format!("{} {dir}\0", if *unit { "unit" } else { "dir" }));
        dirs.chain(self.links.iter().map(|(path, to)| format!("link {path}\0{to}\0"))).collect()
    }
}

/// The directory `path` makes a package when it is a `Cargo.toml` ("" for the root).
pub fn package_dir(path: &str) -> Option<&str> {
    if path == "Cargo.toml" { Some("") } else { path.strip_suffix("/Cargo.toml") }
}

/// What stands before the `*` in the members of the workspace manifest in `dir`, relative to the
/// repository: `crates/` for `members = ["crates/*"]`.
pub fn member_globs(dir: &str, manifest: &str) -> Vec<String> {
    let (mut section, mut in_members) = (String::new(), false);
    let mut out = Vec::new();
    for line in manifest.lines().map(|l| l.split('#').next().unwrap_or_default().trim()) {
        if !in_members {
            if line.starts_with('[') {
                section = format!("{}.", line.trim_matches(['[', ']', ' ']));
            }
            let Some((key, _)) = line.split_once('=') else { continue };
            in_members = format!("{section}{}", key.trim()) == "workspace.members";
        }
        if in_members {
            let globs = line.split(['"', '\'']).skip(1).step_by(2).filter_map(|glob| glob.split_once('*'));
            let globs = globs.map(|(before, _)| before.trim_start_matches("./"));
            out.extend(globs.map(|b| if dir.is_empty() { b.to_string() } else { format!("{dir}/{b}") }));
            in_members = !line.ends_with(']');
        }
    }
    out
}

/// Whether cargo takes `dir`, or a directory in it, for a crate because of this glob. Not one further in
/// than the `*`: that is a crate's own.
pub fn is_member(dir: &str, glob: &str) -> bool {
    dir.strip_prefix(glob).is_some_and(|name| !name.contains('/')) || glob.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> BTreeMap<String, Kind> {
        paths.iter().map(|p| (p.to_string(), Kind::File)).collect()
    }

    fn layout(paths: &[&str]) -> Layout {
        Layout::of(&files(paths))
    }

    // A30.10
    #[test]
    fn directories_without_files_are_gone_inner_ones_first_and_crates_as_a_whole() {
        let mut before = layout(&["crates/a/Cargo.toml", "crates/a/src/lib.rs", "crates/a-b/Cargo.toml", "docs/x/y.md"]);
        before.add_dirs("libs/sub", true);
        let gone = before.gone(&layout(&["crates/a-b/Cargo.toml"]));
        let expected =
            [("libs/sub", true), ("libs", false), ("docs/x", false), ("docs", false), ("crates/a/src", false), ("crates/a", true)];
        assert_eq!(gone, expected.map(|(d, u)| (d.to_string(), u)));
        assert_eq!(before.gone(&before), []);
        let mut readme_left = layout(&["crates/a/README.md"]);
        readme_left.carry_over(&before, &files(&["crates/a/README.md"]));
        assert_eq!(readme_left.gone(&layout(&["crates/b/Cargo.toml"])), [("crates/a".to_string(), true)], "it was a crate");
    }

    // A22.3
    #[test]
    fn a_link_counts_when_something_was_or_is_read_through_it() {
        let with = |path: &str, to: &str| {
            let mut f = files(&["Cargo.toml"]);
            f.insert(path.to_string(), Kind::Link(to.to_string()));
            f
        };
        let changed = |last: &BTreeMap<String, Kind>, now: &BTreeMap<String, Kind>| {
            let (last, mut layout) = (Layout::of(last), Layout::of(now));
            layout.carry_over(&last, now);
            let found = layout.relinked(&last);
            found.into_iter().map(|r| (r.old, r.was_dir, r.new)).collect::<Vec<_>>()
        };
        let s = |t: &str| Some(t.to_string());
        let v1 = with("src/cur", "v1");
        assert_eq!(changed(&v1, &v1), []);
        assert_eq!(changed(&v1, &with("src/cur", "v2")), [(s("v1"), false, s("v2"))]);
        assert_eq!(changed(&v1, &files(&["src/cur"])), [(s("v1"), false, None)], "a file in its place");
        assert_eq!(changed(&v1, &files(&["src/cur/x"])), [(s("v1"), false, None)], "a directory in its place");
        assert_eq!(changed(&v1, &files(&["src/other"])), [], "nothing in its place");
        let (mut without, again) = (layout(&["src/other"]), Layout::of(&with("src/cur", "v2")));
        without.carry_over(&Layout::of(&v1), &files(&["src/other"]));
        assert_eq!(again.relinked(&without).len(), 1, "back after a worktree without it, leading elsewhere");
        assert_eq!(Layout::of(&v1).relinked(&without), [], "back as it was");
        assert_eq!(changed(&files(&["src/cur/x"]), &v1), [(None, true, s("v1"))], "in a directory's place");
        assert_eq!(changed(&files(&[]), &v1), [(None, false, s("v1"))]);
    }

    // A30.12
    #[test]
    fn a_manifest_says_where_every_directory_is_a_crate() {
        let m = "[workspace]\nresolver = \"2\"\nmembers = [\"crates/*\", './plugins/x-*', \"tools/one\"]\nexclude = [\"old/*\"]\n";
        assert_eq!(member_globs("", m), ["crates/", "plugins/x-"]);
        assert_eq!(
            member_globs("rust", "[workspace]\nmembers = [\n  \"crates/*\", # all\n  \"libs/*\",\n]\nexclude = [\"x/*\"]"),
            ["rust/crates/", "rust/libs/"]
        );
        assert_eq!(member_globs("", "workspace.members = [\"crates/*\"]\n"), ["crates/"]);
        let package = "[package]\ninclude = [\"src/**/*.rs\"]\n[package.metadata.x]\nmembers = [\"gen/*\"]\n";
        assert_eq!(member_globs("", package), Vec::<String>::new(), "files to publish are no crates");
        assert!(is_member("crates/x", "crates/") && is_member("crates", "crates/") && is_member("x", ""));
        assert!(!is_member("crates/x/src/gen", "crates/") && !is_member("Scratch", "crates/") && !is_member("plugins/y", "plugins/x-"));
    }

    // A22.3, A30.10
    #[test]
    fn a_record_reads_back_whole() {
        let mut f = files(&["Cargo.toml", "a b/Cargo.toml", "dir/line\nbreak/x", "名/y"]);
        f.insert("dir/link to".into(), Kind::Link("../a b".into()));
        let mut l = Layout::of(&f);
        l.add_dirs("libs/sub", true);
        assert_eq!(Layout::parse(&l.text()), l);
        assert_eq!(Layout::parse(""), Layout::default());
        assert_eq!(Layout::parse("nonsense\0link x"), Layout::default());
    }
}
