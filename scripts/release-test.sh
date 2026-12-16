#!/bin/bash
# The version rules of scripts/release.sh (RELEASING.md): build commit histories in temporary git repos, compute the
# version with --plan, and serve milestones from a fake gh. Exit 0 all as expected, 1 a case failed, 2 could not run.
# No network; this repository is not touched. tests/release.rs runs it (case A38).
set -uo pipefail
src="$(cd "$(dirname "$0")/.." && pwd)"
tmp=$(mktemp -d) || exit 2
trap 'rm -rf "${tmp}"' EXIT
fail=0

# Fake gh: `repo view` names the repo; `api .../milestones` prints FAKE_MILESTONES (title<TAB>goal per line) as --jq would
cat > "${tmp}/gh" <<'EOF'
#!/bin/bash
case "$1 $2" in
  "repo view") echo owner/repo ;;
  "api repos/owner/repo/milestones?state=open&per_page=100")
    n=0
    printf '%s\n' "${FAKE_MILESTONES:-}" | while IFS=$'\t' read -r t d; do
      [ -n "$t" ] || continue; n=$((n + 1)); printf '%s\t%s\t0\t%s\n' "$t" "$n" "$d"
    done ;;
  *) echo "fake gh: unexpected $*" >&2; exit 2 ;;
esac
EOF
chmod +x "${tmp}/gh"

# A new repo at 0.6.0, tagged v0.6.0 unless the second argument is "untagged"
repo() {
  r="${tmp}/$1"; mkdir -p "${r}/scripts"
  cp "${src}/scripts/release.sh" "${r}/scripts/"
  printf '[workspace.package]\nversion = "0.6.0"\n' > "${r}/Cargo.toml"
  git -C "${r}" init -q -b main && git -C "${r}" add -A && c "${r}" "chore: start"
  [ "${2:-}" = untagged ] || git -C "${r}" tag -a v0.6.0 -m v0.6.0
}
c() { git -C "$1" -c core.hooksPath=/dev/null -c user.name=t -c user.email=t@t commit -q --allow-empty -m "$2"; }

# plan <name> <expected exit> <expected output fragment> -- <release.sh arguments>
plan() {
  local name=$1 want_rc=$2 frag=$3; shift 4
  out=$(cd "${r}" && RELEASE_GH="${tmp}/gh" bash scripts/release.sh --plan "$@" 2>&1); rc=$?
  if [ "${rc}" = "${want_rc}" ] && printf '%s\n' "${out}" | grep -qF -- "${frag}"; then echo "ok    ${name}"
  else echo "FAIL  ${name}: want exit ${want_rc} with '${frag}', got exit ${rc}:"; printf '%s\n' "${out}" | sed 's/^/      /'; fail=1; fi
}
MS=$'0.7.0\tLedger without migrations; release rules guarded'

repo feat; c "${r}" "feat: a"; c "${r}" "fix: b"
FAKE_MILESTONES="${MS}" plan "feat and fix only -> patch" 0 "next=0.6.1" --
FAKE_MILESTONES="" plan "patch without the next milestone only warns" 0 "no open milestone 0.7.0" --

repo brk; c "${r}" "feat: a"; c "${r}" $'feat: b\n\nBREAKING CHANGE: hold needs --for'
FAKE_MILESTONES="${MS}" plan "breaking refuses a patch" 1 "breaking changes cannot ship in a patch" --
FAKE_MILESTONES="${MS}" plan "breaking closes the milestone" 0 "next=0.7.0" -- minor
FAKE_MILESTONES="${MS}" plan "minor names the goal" 0 "closes milestone 0.7.0: Ledger without migrations" -- minor
FAKE_MILESTONES="${MS}" plan "explicit version in the same line still refused" 1 "breaking changes cannot ship" -- 0.6.5
FAKE_MILESTONES="" plan "minor without its milestone refused" 1 "no open milestone 0.7.0" -- minor
FAKE_MILESTONES=$'0.7.0\t' plan "milestone without a goal refused" 1 "has no goal" -- minor
FAKE_MILESTONES=$'1.0.0\tFirst outside user' plan "1.0.0 with its milestone" 0 "next=1.0.0" -- 1.0.0
FAKE_MILESTONES=$'0.7.0\tx\n0.7.3\tx' plan "explicit version past the line must end in .0" 1 "must end in .0" -- 0.7.3
FAKE_MILESTONES="${MS}" plan "notes flag without a file refused" 1 "--notes needs a file" -- --notes

repo alt; c "${r}" $'fix: a\n\nBREAKING-CHANGE: hyphenated footer'
FAKE_MILESTONES="${MS}" plan "BREAKING-CHANGE footer is seen" 1 "breaking changes cannot ship" --
repo huge; c "${r}" "fix: huge body

$(head -c 200000 /dev/zero | tr '\0' y)"
FAKE_MILESTONES="${MS}" plan "huge commit body without a mark -> patch" 0 "next=0.6.1" --
repo bang; c "${r}" "feat(slots)!: drop remove"
FAKE_MILESTONES="${MS}" plan "type! subject is seen" 1 "breaking changes cannot ship" --

# pipefail regression: the newest commit is marked, and older commit bodies exceed a pipe buffer (64 KiB)
repo big; body=$(head -c 1200 /dev/zero | tr '\0' x)
for i in $(seq 1 80); do c "${r}" "fix: old ${i}

${body}"; done
c "${r}" $'feat: new\n\nBREAKING CHANGE: newest commit'
FAKE_MILESTONES="${MS}" plan "breaking in the newest of many commits is seen" 1 "breaking changes cannot ship in a patch" --

repo fresh untagged; c "${r}" "feat: a"
FAKE_MILESTONES=$'0.6.0\tFirst release' plan "first release keeps the Cargo.toml version" 0 "next=0.6.0" --
FAKE_MILESTONES="" plan "first release needs its milestone" 1 "no open milestone 0.6.0" --
FAKE_MILESTONES=$'0.6.0\tFirst release' plan "first release takes no version" 1 "give no version" -- minor

repo none
FAKE_MILESTONES="${MS}" plan "nothing since the tag refused" 1 "no commits since v0.6.0" --

exit "${fail}"
