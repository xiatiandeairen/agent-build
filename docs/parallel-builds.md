# Do parallel AI agents make xcodebuild faster?

Short answer: not for the last agent in line. Sharing one build directory between git worktrees cuts the average wait, and it helps most when a new worktree builds on its own. When several agents build the same project at the same moment, Xcode's own compilation cache can win.

## Six git worktrees, built at once

Six worktrees, one line changed in each, all started together.

| Builds at once | Plain `xcodebuild`, all done | `agb`, last one done | `agb`, average wait |
| --- | --- | --- | --- |
| 1 | 4.9 s | 1.6 s | 1.6 s |
| 2 | 5.6 s | 3.5 s | 2.7 s |
| 3 | 6.5 s | 5.1 s | 3.3 s |
| 4 | 7.8 s | 6.6 s | 4.1 s |
| 5 | 8.7 s | 9.1 s | 5.5 s |
| 6 | 10.5 s | 10.5 s | 6.1 s |

Measured on 12 December 2026 on a 14-core Mac with the small sample app in this repository; second of two rounds. With five at once, the last `agb` build finished later than the plain ones.

Plain builds compete for the cores, each from scratch, and end at about the same time. `agb` lets the worktrees of a project share one build directory, so the next build reuses what the last one compiled. Only one build can write to that directory at a time, so they queue.

## Three agents on NetNewsWire

Three agents, each in a new worktree, building at once. Time until all three were done, median of five rounds, 29 December 2026:

| Setup | Time |
| --- | --- |
| Plain `xcodebuild` | 82 s |
| `agb` with [agent-quay](https://github.com/xiatiandeairen/agent-quay) | 77 s |
| Xcode's compilation cache only | 67 s |

In each round the changed line favored `agb`. In the first round, where it did not help, `agb` took 94 s.

## One new worktree on its own

The first build of a new worktree of the Wikipedia iOS app, one line changed, 30 December 2026: 217 s plain against 48 s with `agb`, and 161 s against 75 s in the other run. The Mac was doing other work, so read the gap as rough.

## Which one to use

- **Several agents often build the same project at the same moment.** Try Xcode's own cache first: add `COMPILATION_CACHE_ENABLE_CACHING=YES` to the `xcodebuild` command.
- **You keep opening new worktrees and mostly build one at a time.** A shared build directory saves more.

## Why not point every worktree at one directory yourself?

**Xcode:** two `xcodebuild` runs with the same `-derivedDataPath` fight over the build database. Run on two copies of the sample app at once, one of them failed:

```text
error: unable to attach DB: unable to initialize database (database is locked)
```

**Cargo:** sharing `CARGO_TARGET_DIR` or `CARGO_BUILD_BUILD_DIR` between two worktrees can run the wrong program. Cargo 1.95 decides what is fresh by file times. If the other worktree's file is older than the last build, its change is not seen:

```console
$ (cd asdf1 && cargo run -q)      # prints "Hello, world!"
Hello, world!
$ (cd asdf2 && cargo run -q)      # its source says "Hello, Paul!"
Hello, world!
$ touch asdf2/src/main.rs && (cd asdf2 && cargo run -q)
Hello, Paul!
```

`agb` takes a lock for each project, copies the worktree's exact state into the slot and rewrites only files whose content changed, so a changed file always gets a new time. The same two worktrees built with `agb cargo build`, back and forth, printed the right line each time.
