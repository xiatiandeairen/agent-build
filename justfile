# One entry point: format, lint, unit and integration tests, file size, dependencies, case table.
# Run `just check` after every change; the change is done only when it is all green.
check: fmt clippy test size deps cases

fmt:
    cargo fmt --all --check

clippy:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

# Every .rs file ≤ 400 lines (functions ≤ 60 lines are enforced by clippy)
size:
    scripts/check-size.sh

# No third-party crates; core depends on nothing
deps:
    scripts/check-deps.py

# docs/cases.md and the tagged tests agree
cases:
    scripts/check-cases.py

# The real xcodebuild on the sample projects in tests/fixtures (a few minutes; borrows an iOS
# simulator through aq). Run before every delivery, queued: `aq run -- just smoke`
smoke:
    scripts/smoke.sh

# Install the program to ~/.local/bin/agb and its skill to ~/.local/share/agent-build/skill, from
# the same commit: agents read the skill, so it must describe the agb they run. Point
# ~/.claude/skills/agent-build at the installed skill, not at the checkout.
install:
    cargo install --path . --root ~/.local --locked --force
    mkdir -p ~/.local/share/agent-build
    rm -rf ~/.local/share/agent-build/skill.new
    cp -R skill ~/.local/share/agent-build/skill.new
    rm -rf ~/.local/share/agent-build/skill
    mv ~/.local/share/agent-build/skill.new ~/.local/share/agent-build/skill

# Release (rules in RELEASING.md): just release [patch|minor]; preview only until --yes. Run it directly
release *args:
    scripts/release.sh {{args}}
