# Releasing agb

## Version numbers

agb uses `0.MINOR.PATCH` ([SemVer](https://semver.org/#spec-item-4)). Before 1.0, a new MINOR is what breaks callers, the same reading Cargo uses for `0.x` versions ([Cargo Book: SemVer compatibility](https://doc.rust-lang.org/cargo/reference/semver.html)).

| Part | When it goes up | What it means |
| --- | --- | --- |
| MINOR (`0.2.0`, `0.3.0`) | A goal set in advance is done and verified | A milestone: where the project stands |
| PATCH (`0.2.1`, `0.2.2`) | Main is pushed with changes users get (`feat`, `fix`, `perf`) between two milestones | Delivery on the way to the next goal |
| `1.0.0` | agb has its first outside user | From then on breaking changes raise MAJOR |

The first release is `0.1.0`, the version Cargo.toml has carried so far.

## Milestones

- Every MINOR has one GitHub milestone titled with the version (`0.2.0`) whose description is its goal in one sentence.
- When a milestone closes, set the next goal right away, so every patch release says what it is heading toward.
- `just release minor` refuses without an open milestone that has a goal, puts the goal at the top of the release notes, and closes the milestone on `--yes`. Open issues in it are listed, not moved: decide where they go.

## Breaking changes

- A breaking change is anything a caller has to change for: a command, output line an agent reads, exit code, the skill, the `.agents/agb/config.yaml` keys.
- Mark it in the commit body: `BREAKING CHANGE: <what callers change>` (`BREAKING-CHANGE:` and a `feat!:` subject count too), and update `skill/SKILL.md` in the same commit.
- Breaking changes only ship in a MINOR. When one lands between milestones, close the current milestone early: release MINOR with what is done and move the rest of the goal to the next milestone.

## Steps

1. `just release` (or `just release minor`): preview only. It shows the version, the breaking changes it found, the milestone, and the release notes; it changes nothing.
2. `just release [minor] --local`: runs `just check`, bumps the version, commits and tags, without pushing. Optional. Afterwards undo it before `--yes`: `git tag -d v<version> && git reset --hard HEAD~1`.
3. `just release [minor] --yes`: all of the above, then pushes main and the tag, creates the GitHub release and closes the milestone. Run it directly, not through `aq run`.

4. `cargo publish --workspace --locked` from the release commit puts the same version on [crates.io](https://crates.io/crates/agent-build). It is not part of `--yes`: a version there can be yanked but never removed or replaced.

Giving a version (`just release 1.0.0`) is for crossing a major; a version on a new line must end in `.0`. If `--yes` stops partway, nothing is rolled back: finish by hand from the step it names (push main and the tag, `gh release create`, close the milestone).

A release is a git tag; install it with `cargo install --git https://github.com/xiatiandeairen/agent-build --tag v<version> --locked agent-build` and link `skill/` of the same tag (the release notes carry the command). The version rules are tested by `scripts/release-test.sh` through `tests/release.rs` (case A38).
