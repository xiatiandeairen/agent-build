//! Which Xcode container a slot build builds, so each gets a DerivedData of its own (D11).
//! Xcode records, per output path, the command that made it; a workspace and a package built on its
//! own compile the same targets from different directories (and the package's scheme may add
//! coverage), so in one DerivedData each undoes the other's record and every switch reruns them.

/// The container as a path relative to the repository root: the `-workspace` or `-project`
/// value, or, with neither, the directory xcodebuild runs in (it takes the one container there).
/// `args` are xcodebuild's arguments after `args::relocate`, so a path into the worktree already
/// names the slot's copy under `slot_src`; `prefix` is the caller's directory relative to the
/// repository root. A path outside the repository stays absolute.
pub fn key(args: &[String], prefix: &str, slot_src: &str) -> String {
    let named = args.windows(2).find(|w| w[0] == "-workspace" || w[0] == "-project").map(|w| w[1].as_str());
    let Some(value) = named else { return normalize(prefix) };
    if !value.starts_with('/') {
        return normalize(&format!("{prefix}/{value}"));
    }
    let src = slot_src.trim_end_matches('/');
    match value.strip_prefix(src) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => normalize(rest),
        _ => value.trim_end_matches('/').to_string(),
    }
}

/// The directory a container's own build steps run in, relative to the repository root ("" for the
/// root): a project's or workspace's directory, or the container itself when it is a directory.
/// Xcode runs script phases there, so the paths they write relative are relative to it. None for
/// a container outside the repository.
pub fn dir(key: &str) -> Option<String> {
    if key.starts_with('/') {
        return None;
    }
    let file = key.rsplit('/').next().unwrap_or(key);
    if file.ends_with(".xcodeproj") || file.ends_with(".xcworkspace") {
        return Some(key.rsplit_once('/').map_or("", |(d, _)| d).to_string());
    }
    Some(key.to_string())
}

/// `a/./b/../c/` → `a/c`; no leading or trailing slash. `..` above the root is dropped.
fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    // A13.1
    #[test]
    fn the_container_is_named_from_the_repository_root_however_the_caller_spells_it() {
        let src = "/c/slots/app-1/source";
        let ws = key(&v(&["build", "-workspace", "App.xcworkspace", "-scheme", "App"]), "", src);
        assert_eq!(ws, "App.xcworkspace");
        assert_eq!(key(&v(&["-workspace", "../App.xcworkspace"]), "Modules", src), ws, "from a subdirectory");
        assert_eq!(key(&v(&["-workspace", "./App.xcworkspace/"]), "", src), ws, "dot and trailing slash");
        assert_eq!(key(&v(&["-workspace", "/c/slots/app-1/source/App.xcworkspace"]), "Modules", src), ws, "absolute, relocated");
        assert_eq!(key(&v(&["-project", "ios/App.xcodeproj"]), "", src), "ios/App.xcodeproj");
        assert_eq!(key(&v(&["-scheme", "Core", "test"]), "ios/Packages/Core", src), "ios/Packages/Core", "no container: the directory");
        assert_eq!(key(&v(&["-scheme", "App"]), "", src), "", "the repository root");
        assert_ne!(key(&v(&["-scheme", "Core"]), "Modules", src), ws, "a package and the workspace are two containers");
        assert_eq!(key(&v(&["-workspace", "/elsewhere/X.xcworkspace"]), "", src), "/elsewhere/X.xcworkspace");
        assert_eq!(key(&v(&["-workspace", "/c/slots/app-1/source-old/X.xcworkspace"]), "", src), "/c/slots/app-1/source-old/X.xcworkspace");
        assert_eq!(key(&v(&["-scheme", "-workspace"]), "", src), "", "a flag's value is not taken past the end");
    }

    // A11.8
    #[test]
    fn a_containers_build_steps_run_in_its_directory() {
        assert_eq!(dir("xc/App.xcodeproj").as_deref(), Some("xc"));
        assert_eq!(dir("App.xcworkspace").as_deref(), Some(""));
        assert_eq!(dir("ios/Packages/Core").as_deref(), Some("ios/Packages/Core"), "no container named: the directory");
        assert_eq!(dir("").as_deref(), Some(""));
        assert_eq!(dir("/elsewhere/X.xcworkspace"), None);
    }
}
