#!/bin/bash
# Release agb; the rules are in RELEASING.md. Without --local or --yes it only previews (version, why, notes, steps) and changes nothing.
#   scripts/release.sh [patch|minor|<version>] [--notes <file>] [--plan | --local | --yes]
# patch (default): delivery between two milestones. Refused when a commit since the last tag says "BREAKING CHANGE:"
#   ("BREAKING-CHANGE:", or a "feat!:" subject).
# minor: closes a milestone. Needs an open GitHub milestone with that title (e.g. 0.2.0) and a goal in its description.
# <version>: only to cross a major (1.0.0); a version on a new line must end in .0. Any version ending in .0 needs its milestone.
# First release (no v* tag yet): releases the version in Cargo.toml as is; it needs its milestone too.
# --plan: print the version and why, then stop; no branch checks, nothing changed (for tests). Exit 0 releasable, 1 refused.
# --local: just check, bump the version, commit, tag; no push, no GitHub release.
# --yes: all of that, then push main and the tag, create the GitHub release, close the milestone.
# RELEASE_GH replaces gh (for tests). Run it directly, not through `aq run` (`just check` runs here).
set -euo pipefail
cd "$(dirname "$0")/.."

die() { echo "release: $*" >&2; exit 1; }
gh_() { "${RELEASE_GH:-gh}" "$@"; }
want=patch notes_file="" mode=preview
while [ $# -gt 0 ]; do
  case "$1" in
    --yes) mode=publish ;;
    --local) mode=local ;;
    --plan) mode=plan ;;
    --notes) notes_file="${2:-}"; [ -n "${notes_file}" ] || die "--notes needs a file"; shift ;;
    -h|--help) sed -n '2,11p' "$0"; exit 0 ;;
    -*) die "unknown option $1" ;;
    *) want="$1" ;;
  esac
  shift
done

# ---------- where we are ----------
if [ "${mode}" != plan ]; then
  [ "$(git branch --show-current)" = main ] || die "not on main"
  git fetch -q origin
  [ -z "$(git rev-list HEAD..origin/main)" ] || die "main is behind origin/main; pull first"
fi
cur=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)
[ -n "${cur}" ] || die "no version in [workspace.package] of Cargo.toml"
last=$(git describe --tags --abbrev=0 --match 'v[0-9]*' 2>/dev/null || true)
if [ -z "${last}" ]; then
  range=HEAD first=1
  [ "${want}" = patch ] || die "first release: it is the version in Cargo.toml (${cur}); give no version"
else
  first=""
  [ "v${cur}" = "${last}" ] || die "Cargo.toml says ${cur} but the last tag is ${last}"
  range="${last}..HEAD"
  [ -n "$(git rev-list "${range}")" ] || die "no commits since ${last}"
fi
IFS=. read -r major minor patch <<EOF
${cur}
EOF

# ---------- breaking changes ----------
# One commit at a time, never `git log | grep -q`: under pipefail grep exits early, git log gets
# SIGPIPE, and the whole test reads as "none" once the log is long.
breaking=""
for c in $(git rev-list --reverse "${range}"); do
  msg=$(git log -1 --format=%B "${c}")
  lines=$(printf '%s\n' "${msg}" | sed -n 's/^BREAKING[ -]CHANGE: *//p')
  if [ -z "${lines}" ]; then lines=$(printf '%s\n' "${msg%%$'\n'*}" | sed -n 's/^[a-z]*\(([^)]*)\)\{0,1\}!: */(subject) /p'); fi
  [ -z "${lines}" ] || breaking="${breaking}$(printf '%s\n' "${lines}" | sed "s/^/$(git rev-parse --short "${c}") /")
"
done

# ---------- the version ----------
if [ -n "${first}" ]; then
  next="${cur}"
else
  case "${want}" in
    patch) next="${major}.${minor}.$((patch + 1))" ;;
    minor) next="${major}.$((minor + 1)).0" ;;
    *)
      echo "${want}" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' || die "want patch, minor or a version like 1.0.0, got ${want}"
      [ "$(printf '%s\n%s\n' "${cur}" "${want}" | sort -t. -k1,1n -k2,2n -k3,3n | tail -1)" = "${want}" ] && [ "${want}" != "${cur}" ] \
        || die "${want} is not newer than ${cur}"
      next="${want}"
      # A new line only starts at .0; otherwise it would skip both the breaking and the milestone checks
      case "${next}" in "${major}.${minor}."*) ;; *.0) ;; *) die "${next} starts a new line, so it must end in .0 (e.g. $(echo "${next}" | cut -d. -f1-2).0)" ;; esac
      ;;
  esac
fi
IFS=. read -r nmajor nminor npatch <<EOF
${next}
EOF

echo "agb ${last:-(no release yet)} -> ${next}; $(git rev-list --count "${range}") commits${last:+ since ${last}}"
[ -z "${breaking}" ] || { echo "breaking changes marked in commits:"; printf '%s' "${breaking}" | sed 's/^/  /'; }
if [ -z "${first}" ] && [ "${nmajor}.${nminor}" = "${major}.${minor}" ] && [ -n "${breaking}" ]; then
  die "breaking changes cannot ship in a patch release; close the milestone instead: just release minor"
fi

# ---------- milestone ----------
repo=$(gh_ repo view --json nameWithOwner -q .nameWithOwner)
open_ms=$(gh_ api "repos/${repo}/milestones?state=open&per_page=100" --jq '.[] | "\(.title)\t\(.number)\t\(.open_issues)\t\(.description // "")"')
ms_line() { printf '%s\n' "${open_ms}" | awk -F '\t' -v t="$1" '$1 == t' | head -1; }
ms_num="" goal=""
if [ "${npatch}" = 0 ]; then
  m=$(ms_line "${next}")
  [ -n "${m}" ] || die "no open milestone ${next}; set its goal first: gh api repos/${repo}/milestones -f title=${next} -f description='<goal>'"
  ms_num=$(printf '%s' "${m}" | cut -f2)
  goal=$(printf '%s' "${m}" | cut -f4)
  [ -n "${goal}" ] || die "milestone ${next} has no goal; write one sentence in its description"
  echo "closes milestone ${next}: ${goal}"
  open_issues=$(printf '%s' "${m}" | cut -f3)
  [ "${open_issues}" = 0 ] || echo "note: milestone ${next} still has ${open_issues} open issues; they stay open and move nowhere"
else
  upcoming="${major}.$((minor + 1)).0"
  m=$(ms_line "${upcoming}")
  if [ -n "${m}" ]; then echo "toward milestone ${upcoming}: $(printf '%s' "${m}" | cut -f4)"; else echo "note: no open milestone ${upcoming}; set the next goal"; fi
fi
echo "next=${next}"
[ "${mode}" != plan ] || exit 0

# ---------- release notes ----------
dist="target/dist"
mkdir -p "${dist}"
notes="${dist}/notes-${next}.md"
if [ -n "${notes_file}" ]; then
  cp "${notes_file}" "${notes}"
else
  {
    [ -z "${goal}" ] || printf 'Milestone %s: %s\n\n' "${next}" "${goal}"
    section() { # title commit-type
      local lines
      lines=$(git log "${range}" --reverse --format=%s | sed -n "s/^$2: /- /p")
      [ -z "${lines}" ] || printf '### %s\n%s\n\n' "$1" "${lines}"
    }
    [ -z "${breaking}" ] || printf '### Breaking\n%s\n\n' "$(printf '%s' "${breaking}" | sed 's/^[0-9a-f]* /- /')"
    section Added feat
    section Fixed fix
    section Performance perf
    printf 'Install: `cargo install --git https://github.com/%s --tag v%s --locked agent-build`\n' "${repo}" "${next}"
  } > "${notes}"
fi

echo "----- release notes (${notes}) -----"
cat "${notes}"
echo "-----"
echo "--local: just check, ${first:+keep}${first:-bump} the version, ${first:-commit, }tag v${next}"
echo "--yes:   all of the above, then push main and v${next}, create the GitHub release${ms_num:+, close milestone ${next}}"
[ "${mode}" != preview ] || { echo "preview only; nothing changed. Edit the notes with --notes <file> if needed."; exit 0; }
[ -z "$(git status --porcelain)" ] || die "working tree is not clean; commit or stash first"
[ "${mode}" != publish ] || gh_ auth status >/dev/null 2>&1 || die "gh is not logged in"

# ---------- bump, commit, tag ----------
just check
if [ -z "${first}" ]; then
  sed -i '' -e "/^\[workspace.package\]/,/^\[/s/^version = \"${cur}\"$/version = \"${next}\"/" Cargo.toml
  # The same version, where one crate of the workspace names another: crates.io needs it there
  sed -i '' -e "/path = /s/version = \"${cur}\"/version = \"${next}\"/" Cargo.toml crates/*/Cargo.toml
  cargo update --workspace --offline -q
  [ "$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml)" = "${next}" ] || die "workspace version not bumped"
  git add Cargo.toml Cargo.lock crates/*/Cargo.toml
  git commit -q -m "chore: release ${next}"
fi
git tag -a "v${next}" -m "agb ${next}"
cargo build -q --release --locked
[ "$(target/release/agb --version)" = "agb ${next} ($(git rev-parse --short=7 HEAD))" ] || die "built binary reports $(target/release/agb --version)"
[ "${mode}" = publish ] || { echo "--local done: ${first:-commit and }tag v${next} are local only."; exit 0; }

# ---------- publish ----------
git push -q origin refs/heads/main:refs/heads/main "refs/tags/v${next}:refs/tags/v${next}"
gh_ release create "v${next}" --repo "${repo}" --title "agb ${next}" --notes-file "${notes}"
[ -z "${ms_num}" ] || gh_ api -X PATCH "repos/${repo}/milestones/${ms_num}" -f state=closed >/dev/null
echo "released agb ${next}: https://github.com/${repo}/releases/tag/v${next}"
echo "crates.io is a separate step, and a version there cannot be taken back: cargo publish --workspace --locked"
[ -z "${ms_num}" ] || echo "milestone ${next} closed; set the next goal: gh api repos/${repo}/milestones -f title=${nmajor}.$((nminor + 1)).0 -f description='<goal>'"
