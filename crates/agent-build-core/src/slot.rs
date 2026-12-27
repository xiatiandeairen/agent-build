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
    /// The DerivedData of the container this run builds (`for_container`, D11); before that, the
    /// directory that holds one per container.
    pub derived_data: PathBuf,
    /// The project's own compilation cache; cleared after a build that left it over `cache_limit`.
    pub compilation_cache: PathBuf,
    /// The target directory of the cargo workspace this run builds (`for_workspace`); before that, the
    /// directory that holds one per workspace. Like DerivedData it has no size limit: deleting it
    /// means a cold build.
    pub target: PathBuf,
    /// The one target directory of an agb from before each workspace had its own; the next cargo
    /// build removes it.
    pub old_target: PathBuf,
    /// Held with flock for the whole run; the kernel releases it when the last process holding it
    /// exits. It lives outside `root`: deleting the slot (the cache is deletable) must not delete
    /// the lock a running build holds, or the next run would lock a new file and build beside it.
    pub lock: PathBuf,
    /// Who holds the lock, for the waiting message; rewritten on every lock, so its time is when
    /// the slot was last used (`agb slots`).
    pub owner: PathBuf,
    /// The ignored inputs the last run mirrored, so paths no longer declared are removed.
    pub ignored_record: PathBuf,
    /// Who the slot was last synced for (`switch::identity`); absent while a sync is under way.
    pub synced_for: PathBuf,
    /// Whose tests are in the container's DerivedData products (`switch::identity`): written after a worktree's
    /// `build-for-testing` or `test` succeeds, kept through that worktree's other builds, removed
    /// before any other worktree's build. Absent: nobody's, so `test-without-building` by scheme is
    /// refused, since xcodebuild would run whatever the slot holds (D3).
    pub products_for: PathBuf,
}

pub fn slot_paths(cache_dir: &Path, state_dir: &Path, name: &str) -> SlotPaths {
    let root = cache_dir.join("slots").join(name);
    let held = held_dir(state_dir, name);
    SlotPaths {
        source: root.join("source"),
        derived_data: root.join("DerivedData"),
        compilation_cache: root.join("CompilationCache"),
        target: root.join("CargoTarget"),
        old_target: root.join("target"),
        lock: held.join("lock"),
        owner: held.join("owner"),
        ignored_record: root.join("ignored_inputs"),
        synced_for: root.join("synced_for"),
        products_for: root.join("products_for"),
        root,
    }
}

/// `<name>-<8 hex of the key>` for a workspace or container; the repository's root is `root-...`.
fn named(key: &str) -> String {
    let last = key.rsplit('/').next().unwrap_or(key);
    let stem = last.strip_suffix(".xcworkspace").or_else(|| last.strip_suffix(".xcodeproj")).unwrap_or(last);
    let stem: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect();
    let stem = if stem.is_empty() { "root".to_string() } else { stem };
    format!("{stem}-{:08x}", (fnv1a(key.as_bytes()) >> 32) as u32)
}

/// Where a slot's lock and owner live, under the state directory.
pub fn held_dir(state_dir: &Path, name: &str) -> PathBuf {
    state_dir.join("slots").join(name)
}

impl SlotPaths {
    /// The paths for one container (`container::key`): its own DerivedData, and its own record of
    /// whose tests that DerivedData holds. Named `<container name>-<8 hex of the key>`, as Xcode
    /// names its default DerivedData after the workspace.
    pub fn for_container(mut self, key: &str) -> SlotPaths {
        let dir = named(key);
        self.derived_data = self.root.join("DerivedData").join(&dir);
        self.products_for = self.root.join("products_for").join(dir);
        self
    }

    /// The paths for one cargo workspace (its root relative to the repository's): a target directory of
    /// its own. Cargo names what it builds after the package's name, version and place in its
    /// workspace, so two workspaces with a package of the same name overwrite each other's and each
    /// takes the other's for its own.
    pub fn for_workspace(mut self, key: &str) -> SlotPaths {
        self.target = self.root.join("CargoTarget").join(named(key));
        self
    }

    /// Where the products' run paths into the slot point instead (D10): a symbolic link to
    /// `worktree`'s output products, named by a hash of the worktree's path so every run of that
    /// worktree uses the same one. `out/<8 hex>` is shorter than `DerivedData/<container>/Build/Products`, so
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
        // Other programs keep the name (`agb slots for`), so it must not show the token in an address.
        let secret = slot_name(Some("https://user:token-abc@host/team/my-app.git"), "/g");
        assert!(secret.starts_with("my-app-") && secret.len() == "my-app-".len() + 8, "{secret}");
    }

    // A13.1
    #[test]
    fn each_container_has_its_own_derived_data_in_the_slot() {
        let s = slot_paths(Path::new("/c/agent-build"), Path::new("/s"), "app-1a2b3c4d");
        let ws = s.clone().for_container("ios/App.xcworkspace");
        let pkg = s.clone().for_container("ios/Packages/Core");
        let root = s.clone().for_container("");
        assert_eq!(ws.derived_data.parent(), Some(s.root.join("DerivedData").as_path()));
        let name = |p: &SlotPaths| p.derived_data.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        assert!(name(&ws).starts_with("App-") && name(&ws).len() == "App-".len() + 8, "{}", name(&ws));
        assert!(name(&pkg).starts_with("Core-"), "{}", name(&pkg));
        assert!(name(&root).starts_with("root-"), "{}", name(&root));
        assert_ne!(ws.derived_data, s.clone().for_container("other/App.xcworkspace").derived_data, "same name, other place");
        assert_eq!(ws.derived_data, s.clone().for_container("ios/App.xcworkspace").derived_data, "stable");
        assert_ne!(ws.products_for, pkg.products_for, "whose tests each holds is kept apart");
        assert!(ws.products_for.starts_with(&s.root) && ws.source == s.source && ws.compilation_cache == s.compilation_cache);
    }

    // A29.1
    #[test]
    fn the_out_link_is_per_worktree_stable_and_shorter_than_the_products_path() {
        let s = slot_paths(Path::new("/Users/me/.cache/agent-build"), Path::new("/s"), "m-1a2b3c4d").for_container("");
        let a = s.out_link("/w/app-fix");
        assert_eq!(a, s.out_link("/w/app-fix"));
        assert_ne!(a, s.out_link("/w/app-feature"));
        assert!(a.starts_with(s.root.join("out")));
        let products = s.derived_data.join("Build").join("Products");
        assert!(a.as_os_str().len() < products.as_os_str().len(), "{} vs {}", a.display(), products.display());
    }

    // A5.2, A22.1
    #[test]
    fn each_project_has_its_own_lock() {
        let c = Path::new("/c");
        let a = slot_paths(c, Path::new("/s"), &slot_name(Some("u:a/one.git"), "/g"));
        let b = slot_paths(c, Path::new("/s"), &slot_name(Some("u:a/two.git"), "/g"));
        assert_ne!(a.lock, b.lock);
        assert_eq!(a.lock, slot_paths(c, Path::new("/s"), &slot_name(Some("u:a/one.git"), "/other")).lock);
        let own = |key: &str| a.clone().for_workspace(key).target;
        assert!(own("").starts_with(a.root.join("CargoTarget")) && own("tools/xtask") != own("xtask") && own("") != a.old_target);
        assert!(a.source.starts_with(&a.root) && a.derived_data.starts_with(&a.root) && a.target.starts_with(&a.root));
        assert!(!a.lock.starts_with(&a.root) && !a.owner.starts_with(&a.root), "deleting the slot leaves its lock");
        assert!(a.lock.starts_with(Path::new("/s")) && a.owner.starts_with(Path::new("/s")));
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
