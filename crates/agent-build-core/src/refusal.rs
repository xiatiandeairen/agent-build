//! Why a directory gets no slot (precondition P3), and what to do instead: the refusals agb gives
//! before it syncs anything, each naming the next step for the kind of project that ends up there.
use std::path::Path;

/// Run outside any git repository: the slot is a clone, so there is nothing to build from. Says
/// what to do instead for the two kinds of project that end up there (precondition P3).
pub fn not_in_repository_line(dir: &Path, tool: &str) -> String {
    format!(
        "{} is not in a git repository, so there is no slot to build it in (agb syncs a slot from git). \
For a project made only for this task, run `{tool}` itself with the same arguments: a slot of its own would start cold and gain nothing. \
To build an older commit of a repository, check it out with `git -C <repository> worktree add --detach <dir> <commit>` and run agb in <dir>: it shares that repository's warm slot",
        dir.display()
    )
}

/// The repository has no commit for the slot to be cloned from (precondition P3).
pub fn no_commit_line(repo: &Path, tool: &str) -> String {
    format!(
        "the repository at {} has no commit yet, so there is nothing to clone into the slot. \
Commit once (`git add -A && git commit`); later edits are synced without committing. \
For a project made only for this task, run `{tool}` itself instead",
        repo.display()
    )
}
