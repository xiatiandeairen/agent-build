//! Where a project's build slot lives. One slot per project: every worktree of the same
//! repository maps to the same directory, and different repositories never share one.
use std::path::{Path, PathBuf};

/// `<last segment of origin>-<8 hex of a hash of origin>`; without an origin, the hash is of the
/// main repository's git directory, which every worktree of that repository shares.
pub fn slot_name(origin: Option<&str>, common_git_dir: &str) -> String {
    let identity = origin.unwrap_or(common_git_dir);
    let base = match origin {
        Some(url) => last_segment(url),
        None => last_segment(common_git_dir.trim_end_matches("/.git")),
    };
    let base: String = base.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect();
    let base = if base.is_empty() { "repo".to_string() } else { base };
    format!("{base}-{:08x}", (fnv1a(identity.as_bytes()) >> 32) as u32)
}

fn last_segment(s: &str) -> &str {
    let s = s.trim_end_matches('/');
    let s = s.strip_suffix(".git").unwrap_or(s);
    s.rsplit(['/', ':']).next().unwrap_or(s)
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// The slot: the build state every worktree of the project shares. What a run hands to its caller
/// lives in that worktree instead (`project::output`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotPaths {
    pub root: PathBuf,
    /// The slot's clone of the code.
    pub source: PathBuf,
    /// The slot's DerivedData.
    pub derived_data: PathBuf,
    /// The project's own compilation cache; cleared after a build that left it over `cache_limit`.
    pub compilation_cache: PathBuf,
    /// cargo's target directory. Like DerivedData it has no size limit: deleting it means a cold build.
    pub target: PathBuf,
    /// Held with flock for the whole run; the kernel releases it when the last process holding it exits.
    pub lock: PathBuf,
    /// Who holds the lock, for the waiting message.
    pub owner: PathBuf,
    /// The ignored inputs the last run mirrored, so paths no longer declared are removed.
    pub ignored_record: PathBuf,
    /// Who the slot was last synced for (`switch::identity`); absent while a sync is under way.
    pub synced_for: PathBuf,
    /// Whose tests are in DerivedData's products (`switch::identity`): written after a worktree's
    /// `build-for-testing` or `test` succeeds, kept through that worktree's other builds, removed
    /// before any other worktree's build. Absent: nobody's, so `test-without-building` by scheme is
    /// refused, since xcodebuild would run whatever the slot holds (D3).
    pub products_for: PathBuf,
}

pub fn slot_paths(cache_dir: &Path, name: &str) -> SlotPaths {
    let root = cache_dir.join("slots").join(name);
    SlotPaths {
        source: root.join("source"),
        derived_data: root.join("DerivedData"),
        compilation_cache: root.join("CompilationCache"),
        target: root.join("target"),
        lock: root.join("lock"),
        owner: root.join("owner"),
        ignored_record: root.join("ignored_inputs"),
        synced_for: root.join("synced_for"),
        products_for: root.join("products_for"),
        root,
    }
}

impl SlotPaths {
    /// Where the products' run paths into the slot point instead (D10): a symbolic link to
    /// `worktree`'s output products, named by a hash of the worktree's path so every run of that
    /// worktree uses the same one. `out/<8 hex>` is shorter than `DerivedData/Build/Products`, so
    /// the new path always fits in the load command the old one used.
    pub fn out_link(&self, worktree: &str) -> PathBuf {
        self.root.join("out").join(format!("{:08x}", (fnv1a(worktree.as_bytes()) >> 32) as u32))
    }
}

/// `path` as Xcode prints it. macOS links `/var`, `/tmp` and `/etc` to `/private/...`, and Xcode
/// prints such paths without `/private`; the slot is spelled that way from the start, so the
/// build runs there and its output is rewritten from there with a single spelling.
pub fn as_xcode_prints(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    match s.strip_prefix("/private").filter(|rest| ["/var/", "/tmp/", "/etc/"].iter().any(|p| rest.starts_with(p))) {
        Some(rest) => PathBuf::from(rest),
        None => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A2.1
    #[test]
    fn names_follow_the_repository_not_the_worktree() {
        let a = slot_name(Some("git@gitlab.example.com:team/my-app.git"), "/w/my-app/.git");
        assert!(a.starts_with("my-app-") && a.len() == "my-app-".len() + 8, "{a}");
        assert_eq!(a, slot_name(Some("git@gitlab.example.com:team/my-app.git"), "/elsewhere/.git"), "same origin, same slot");
        let fork = slot_name(Some("https://github.com/someone/my-app.git"), "/w/my-app/.git");
        assert!(fork.starts_with("my-app-") && fork != a, "a fork with the same name gets its own slot");
        let local = slot_name(None, "/Users/me/code/My App/.git");
        assert!(local.starts_with("My-App-"), "{local}");
        assert_eq!(local, slot_name(None, "/Users/me/code/My App/.git"));
        assert_ne!(local, slot_name(None, "/Users/me/other/My App/.git"));
        assert!(slot_name(Some("https://host/x/"), "/g").starts_with("x-"));
    }

    // A29.1
    #[test]
    fn the_out_link_is_per_worktree_stable_and_shorter_than_the_products_path() {
        let s = slot_paths(Path::new("/Users/me/.cache/agent-build"), "m-1a2b3c4d");
        let a = s.out_link("/w/app-fix");
        assert_eq!(a, s.out_link("/w/app-fix"));
        assert_ne!(a, s.out_link("/w/app-feature"));
        assert!(a.starts_with(s.root.join("out")));
        let products = s.derived_data.join("Build").join("Products");
        assert!(a.as_os_str().len() < products.as_os_str().len(), "{} vs {}", a.display(), products.display());
    }

    // A5.2
    #[test]
    fn each_project_has_its_own_lock() {
        let c = Path::new("/c");
        let a = slot_paths(c, &slot_name(Some("u:a/one.git"), "/g"));
        let b = slot_paths(c, &slot_name(Some("u:a/two.git"), "/g"));
        assert_ne!(a.lock, b.lock);
        assert_eq!(a.lock, slot_paths(c, &slot_name(Some("u:a/one.git"), "/other")).lock);
        assert!(a.source.starts_with(&a.root) && a.derived_data.starts_with(&a.root) && a.target.starts_with(&a.root));
    }

    // A7.5
    #[test]
    fn slot_paths_are_spelled_the_way_xcode_prints_them() {
        assert_eq!(as_xcode_prints(Path::new("/private/var/folders/x/T/c")), PathBuf::from("/var/folders/x/T/c"));
        assert_eq!(as_xcode_prints(Path::new("/private/tmp/c")), PathBuf::from("/tmp/c"));
        assert_eq!(as_xcode_prints(Path::new("/Users/me/.cache")), PathBuf::from("/Users/me/.cache"));
        assert_eq!(as_xcode_prints(Path::new("/private/varnish/c")), PathBuf::from("/private/varnish/c"));
        assert_eq!(as_xcode_prints(Path::new("/private/Users/c")), PathBuf::from("/private/Users/c"));
    }
}
