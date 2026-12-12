//! `.agents/agent-build/` at the root of a worktree: what agb keeps for this project and this worktree.
//!
//! `config.yaml` lists the git-ignored paths the build needs (precondition P8), and the git-ignored
//! paths a build generates in the slot that may stay when another worktree takes the slot. Owned
//! and committed by the project; the global config stays project-agnostic. Same minimal YAML
//! subset as the config, plus block lists:
//!
//! ```yaml
//! ignored_inputs:        # mirrored from the worktree into the slot
//!   - rust-core/build/
//!   - App/Generated.swift
//! keep_generated:        # made in the slot by the build; kept across worktrees
//!   - Vendor/SDK.xcframework
//! ```
//!
//! `output/` holds what a run hands to its caller. The slot is shared by every worktree, so
//! anything left there changes with another worktree's build; here it changes only with this
//! worktree's next run that makes the same kind of output. It ignores itself in git, so it is
//! neither committed nor synced into the slot.
use crate::config::{ConfigError, strip_comment, unquote};
use std::path::{Path, PathBuf};

pub const FILE: &str = ".agents/agent-build/config.yaml";
const OUTPUT: &str = ".agents/agent-build/output";
/// Written as `output/.gitignore`: ignores the directory, itself included.
pub const OUTPUT_GITIGNORE: &str = "# Automatically created by agent-build.\n*\n";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    pub dir: PathBuf,
    /// A copy of the slot's products as this run left them (xcodebuild).
    pub products: PathBuf,
    /// cargo's products, at the same paths as in its target directory.
    pub target: PathBuf,
    /// Where the copy is made before it becomes `products`, so a cut-off copy is never mistaken for one.
    pub staging: PathBuf,
    pub result_bundle: PathBuf,
    /// xcodebuild's full output.
    pub log: PathBuf,
}

pub fn output(worktree: &Path) -> Output {
    let dir = worktree.join(OUTPUT);
    Output {
        products: dir.join("Products"),
        target: dir.join("target"),
        staging: dir.join(".staging"),
        result_bundle: dir.join("result.xcresult"),
        log: dir.join("build.log"),
        dir,
    }
}

/// The project file. Paths are relative to the repository root, without a trailing `/`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Project {
    /// Git-ignored paths the build needs, mirrored from the worktree (P8).
    pub ignored_inputs: Vec<String>,
    /// Git-ignored paths the build makes in the slot that are not cleared when another worktree
    /// syncs (`switch`): the project vouches that whatever makes them checks they are current for
    /// the commit being built (a download script comparing a version file, say) and redoes them if not.
    pub keep_generated: Vec<String>,
}

impl Project {
    /// The ignored paths a switch leaves in the slot: the declared inputs and the kept outputs.
    pub fn not_cleared(&self) -> Vec<String> {
        self.ignored_inputs.iter().chain(&self.keep_generated).cloned().collect()
    }

    /// Whether `path` may go under `ignored_inputs`: not a kept path, inside one or holding one,
    /// which `parse` refuses (`overlap`). P8 offers only what the project can declare.
    pub fn declarable(&self, path: &str) -> bool {
        !self.keep_generated.iter().any(|kept| same_or_nested(path.trim_end_matches('/'), kept))
    }
}

const KEYS: [&str; 2] = ["ignored_inputs", "keep_generated"];

pub fn parse(text: &str) -> Result<Project, ConfigError> {
    let mut project = Project::default();
    let mut list: Option<&str> = None;
    let mut lines = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let err = |message: &str| ConfigError { line, message: message.to_string() };
        let content = strip_comment(raw);
        if content.trim().is_empty() {
            continue;
        }
        if let Some(item) = content.trim_start().strip_prefix("- ").filter(|_| content.starts_with([' ', '\t'])) {
            let into = match list {
                Some("ignored_inputs") => &mut project.ignored_inputs,
                Some(_) => &mut project.keep_generated,
                None => return Err(err("a list item must follow `ignored_inputs:` or `keep_generated:`")),
            };
            let path = relative_path(unquote(item.trim())).map_err(|m| err(&m))?;
            lines.push((path.clone(), line));
            into.push(path);
            continue;
        }
        if content.starts_with([' ', '\t', '-']) {
            return Err(err("expected `ignored_inputs:` or `keep_generated:` followed by indented `- path` lines"));
        }
        match content.split_once(':').map(|(k, v)| (k.trim(), v.trim())) {
            Some((key, "")) if KEYS.contains(&key) => list = KEYS.into_iter().find(|k| *k == key),
            Some((key, _)) if KEYS.contains(&key) => return Err(err(&format!("write each path on its own `- path` line under `{key}:`"))),
            Some((other, _)) => return Err(err(&format!("unknown key `{other}` (known: {})", KEYS.join(", ")))),
            None => return Err(err("expected `key:`")),
        }
    }
    overlap(&project, &lines)?;
    Ok(project)
}

/// A kept path may not be a declared input, sit inside one or hold one: the mirror would overwrite
/// what the slot's build made, or clearing would decide one path two ways.
fn overlap(project: &Project, lines: &[(String, usize)]) -> Result<(), ConfigError> {
    for kept in &project.keep_generated {
        if let Some(input) = project.ignored_inputs.iter().find(|i| same_or_nested(i, kept)) {
            let line = lines.iter().rev().find(|(p, _)| p == kept).map_or(0, |(_, l)| *l);
            return Err(ConfigError {
                line,
                message: format!(
                    "`{kept}` is under keep_generated and overlaps `{input}` under ignored_inputs; a path is either mirrored from the worktree or made in the slot"
                ),
            });
        }
    }
    Ok(())
}

fn same_or_nested(a: &str, b: &str) -> bool {
    a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('/')) || b.strip_prefix(a).is_some_and(|r| r.starts_with('/'))
}

/// A path inside the repository: relative, no `..`, not the root itself.
fn relative_path(p: &str) -> Result<String, String> {
    let trimmed = p.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return Err("the path is empty or the repository root".to_string());
    }
    if trimmed.starts_with('/') || trimmed.split('/').any(|c| c == "..") {
        return Err(format!("`{p}` must be a path inside the repository, relative to its root"));
    }
    Ok(trimmed.to_string())
}

/// Paths a build's output mentions, relative to the slot's source, each once, in order: paths under
/// `slot_src`, then words that look like a relative path, as package manifests and scripts write
/// them ("Pkg/Libraries/Gen.xcframework is missing"). A relative word is read against each of `bases`
/// (directories relative to the root, "" for the root itself): tools write such paths against the
/// directory they work in, which for SwiftPM and cargo is the package's ("invalid custom path
/// 'Sources/Gen'" names `<package>/Sources/Gen`), and the message rarely says which. A slot mention
/// runs to a quote (`'`, `"` or rustc's backquote), a `:` (as in `file:line:col`), a `)` or the end of
/// the line. Text alone cannot tell where the path stops inside that run: a path may hold spaces
/// (`Gen Dir/x.h`) and free text may follow it after one (`<path> is missing: run …`). So the path is
/// the longest part ending at a space or at the run's end for which `exists` holds (the caller asks
/// the worktree); a mention where none holds names nothing, and so does a word that exists under no
/// base.
pub fn mentioned_paths<'a>(
    lines: impl Iterator<Item = &'a str>,
    slot_src: &str,
    bases: &[String],
    exists: impl Fn(&str) -> bool,
) -> Vec<String> {
    let prefix = format!("{}/", slot_src.trim_end_matches('/'));
    let mut out: Vec<String> = Vec::new();
    let mut add = |path: &str| {
        if !path.is_empty() && !out.iter().any(|p| p == path) {
            out.push(path.to_string());
        }
    };
    for line in lines {
        let mut rest = line;
        let mut words = String::new(); // the line without its slot paths
        while let Some(at) = rest.find(&prefix) {
            words.push_str(&rest[..at]);
            let tail = &rest[at + prefix.len()..];
            let end = tail.find(['\'', '"', '`', ':', ')']).unwrap_or(tail.len());
            let run = &tail[..end];
            let ends: Vec<usize> = run.char_indices().filter(|(_, c)| c.is_whitespace()).map(|(i, _)| i).chain([run.len()]).collect();
            if let Some(path) =
                ends.iter().rev().map(|&i| run[..i].trim_end_matches(['.', ',', ';', ' '])).find(|p| !p.is_empty() && exists(p))
            {
                add(path);
            }
            rest = &tail[end..];
        }
        words.push_str(rest);
        for word in words.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '`' | '(' | ')' | ',' | ';')) {
            let word = word.split(':').next().unwrap_or_default().trim_end_matches(['.', '/']);
            // `./x` and `../x` are relative too (a build script's `./assets/data.bin`); other dot words are not paths.
            let dotted = word.starts_with('.') && !word.starts_with("./") && !word.starts_with("../");
            if word.contains('/') && !dotted && !word.starts_with(['/', '-', '~', '$', '@']) {
                let under = |base: &String| if base.is_empty() { word.to_string() } else { format!("{base}/{word}") };
                bases.iter().map(under).filter(|p| exists(p)).for_each(|p| add(&p));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // A11.1
    #[test]
    fn reads_the_list_of_ignored_inputs_and_rejects_anything_else_with_a_line_number() {
        assert_eq!(parse("").unwrap(), Project::default());
        let text = "# what the build needs\nignored_inputs:\n  - rust-core/build/\n  - \"App/Gen erated.swift\"  # spaces\n";
        assert_eq!(parse(text).unwrap().ignored_inputs, ["rust-core/build", "App/Gen erated.swift"]);
        let line_of = |t: &str| parse(t).unwrap_err().line;
        assert_eq!(line_of("ignored_inputs:\n  - /abs\n"), 2);
        assert_eq!(line_of("ignored_inputs:\n  - a/../../b\n"), 2);
        assert_eq!(line_of("ignored_inputs:\n  - ./\n"), 2);
        assert_eq!(line_of("  - a\n"), 1);
        assert_eq!(line_of("ignored_inputs: a\n"), 1);
        assert_eq!(line_of("ignored_inputs:\n- a\n"), 2);
        assert_eq!(line_of("ignored_inputs:\n  - a\nslots: 3\n"), 3);
        assert!(parse("cache_limit: 1G").unwrap_err().message.contains("unknown key `cache_limit`"));
    }

    // A11.9
    #[test]
    fn a_kept_path_a_path_inside_one_or_holding_one_cannot_be_declared() {
        let p = parse("keep_generated:\n  - Vendor/SDK.xcframework\n").unwrap();
        assert!(!p.declarable("Vendor/SDK.xcframework"));
        assert!(!p.declarable("Vendor/SDK.xcframework/"));
        assert!(!p.declarable("Vendor/SDK.xcframework/ios-arm64"));
        assert!(!p.declarable("Vendor"));
        assert!(p.declarable("Vendor/SDK.xcframeworks"), "only a name prefix");
        assert!(p.declarable("Other"));
    }

    // A30.7
    #[test]
    fn reads_the_paths_kept_across_worktrees_and_refuses_ones_that_overlap_declared_inputs() {
        let text = "ignored_inputs:\n  - Libraries/\nkeep_generated:\n  - Vendor/SDK.xcframework/\n  - venv\nignored_inputs:\n  - gen\n";
        let p = parse(text).unwrap();
        assert_eq!(p.ignored_inputs, ["Libraries", "gen"]);
        assert_eq!(p.keep_generated, ["Vendor/SDK.xcframework", "venv"]);
        assert_eq!(p.not_cleared(), ["Libraries", "gen", "Vendor/SDK.xcframework", "venv"]);
        let line_of = |t: &str| parse(t).unwrap_err().line;
        assert_eq!(line_of("keep_generated:\n  - ../x\n"), 2);
        assert_eq!(line_of("keep_generated: x\n"), 1);
        for (kept, input) in [("gen", "gen"), ("gen/sub", "gen"), ("gen", "gen/sub")] {
            let e = parse(&format!("ignored_inputs:\n  - {input}\nkeep_generated:\n  - a\n  - {kept}\n")).unwrap_err();
            assert_eq!(e.line, 5, "{kept} vs {input}");
            assert!(e.message.contains("overlaps"), "{}", e.message);
        }
        assert!(parse("ignored_inputs:\n  - gen\nkeep_generated:\n  - generated\n").is_ok(), "only a name prefix");
    }

    // A19
    #[test]
    fn the_output_lives_in_the_worktree_and_ignores_itself() {
        let out = output(Path::new("/w"));
        assert_eq!(out.dir, PathBuf::from("/w/.agents/agent-build/output"));
        assert!(
            [&out.products, &out.target, &out.staging, &out.result_bundle, &out.log].iter().all(|p| p.parent() == Some(out.dir.as_path()))
        );
        assert_eq!(OUTPUT_GITIGNORE.lines().last(), Some("*"));
        assert!(Path::new(FILE).starts_with(".agents/agent-build"));
    }

    // A11.2
    #[test]
    fn finds_slot_paths_in_build_output_whatever_surrounds_them() {
        let lines = [
            "error: Build input file cannot be found: '/s/src/App/Generated.swift'. Did you forget",
            "/s/src/App/A.swift:3:7: error: cannot find 'Greeting' in scope",
            "/s/src/App/A.swift:9:1: error: again",
            "note: (in /s/src/Gen Dir/x.h)",
            "/s/srcother/App/B.swift:1:1: error: a different directory",
            "no paths here",
        ];
        // `Gen` exists too: the longest existing part wins.
        let root = [String::new()];
        let exists = |p: &str| {
            ["App/Generated.swift", "App/A.swift", "Gen Dir/x.h", "Gen", "bsabs/assets/data.bin"].contains(&p)
                || ["main/Package.swift", "Pkg/Libraries/Gen.xcframework", "Tools/make.sh", "Gen/flag", "b/build.rs"].contains(&p)
        };
        assert_eq!(mentioned_paths(lines.into_iter(), "/s/src", &root, exists), ["App/Generated.swift", "App/A.swift", "Gen Dir/x.h"]);
        // Free text right after the path, as build scripts and Run Script phases write it; rustc's backquotes.
        let free = [
            "  /s/src/bsabs/assets/data.bin is missing: run ./gen.sh first",
            "error: /s/src/Gen Dir/x.h missing; run make-gen.sh first",
            "/s/src/nowhere at all",
            "error: couldn't read `/s/src/bsabs/assets/data.bin`: No such file or directory",
        ];
        assert_eq!(mentioned_paths(free.into_iter(), "/s/src", &root, exists), ["bsabs/assets/data.bin", "Gen Dir/x.h"]);
        // Relative to the repository root, as a package manifest or a script words it.
        let words = [
            "  main/Package.swift:5: Fatal error: Pkg/Libraries/Gen.xcframework is missing. Run once: bash Tools/make.sh",
            "Gen/flag missing; run ./make-gen.sh first (see https://x.dev/a/b, ~/notes/a, $SRCROOT/c/d, Not/There)",
            "thread 'main' panicked at b/build.rs:1:12:",
        ];
        assert_eq!(
            mentioned_paths(words.into_iter(), "/s/src", &root, exists),
            ["main/Package.swift", "Pkg/Libraries/Gen.xcframework", "Tools/make.sh", "Gen/flag", "b/build.rs"],
            "absolute, home, variable, URL and absent words are left out"
        );
        // Relative to a package's directory, as SwiftPM words a target's custom path; read against
        // every base, so a word found under two is named under both.
        let bases = [String::new(), "Mod/Bridge".to_string(), "Mod/Kit".to_string()];
        let in_pkg = |p: &str| ["Mod/Bridge/Sources/Gen", "Mod/Kit/Sources/Gen", "Sources/Top"].contains(&p);
        let swiftpm = ["invalid custom path 'Sources/Gen' for target 'Gen'", "invalid custom path 'Sources/Top' for target 'Top'"];
        assert_eq!(
            mentioned_paths(swiftpm.into_iter(), "/s/src", &bases, in_pkg),
            ["Mod/Bridge/Sources/Gen", "Mod/Kit/Sources/Gen", "Sources/Top"]
        );
        assert!(
            mentioned_paths(swiftpm.into_iter(), "/s/src", &root, in_pkg).iter().all(|p| p == "Sources/Top"),
            "the root alone misses them"
        );
        // `./` and `../` words are relative too, as a build script writes them; other dot words are not.
        let pkg = ["rs/bs".to_string()];
        let dotted = |p: &str| ["rs/bs/./assets/data.bin", "rs/bs/../shared/blob.bin", "rs/bs/.build/x/y"].contains(&p);
        let script = ["./assets/data.bin missing: run ./gen.sh first", "../shared/blob.bin missing", "see .build/x/y"];
        assert_eq!(mentioned_paths(script.into_iter(), "/s/src", &pkg, dotted), ["rs/bs/./assets/data.bin", "rs/bs/../shared/blob.bin"]);
    }
}
