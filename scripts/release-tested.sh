#!/bin/sh
# Whether the commit that is checked out may be released: exit 0 when CI ran everything on exactly
# this code, on Linux, macOS and Windows, and all of it passed; 1 otherwise, and whenever that
# cannot be told. Says why on standard output. release.yml asks before it builds a tag, because
# its own builds run only the tests of the programs as shipped (scripts/test-shipped.sh).
#
# Such a run is one started by hand, or the weekly one:
#
#   gh workflow run ci.yml --ref main
#
# It counts for the commit it ran on, and for a commit right after that one which changes nothing
# but fotela's own version number, as a release candidate's tag does.
#
# A run's own "success" is not enough: one with every test skipped is a success as well. So each
# of its jobs is looked at.
#
# Needs the commit and its parent, curl, jq, GH_TOKEN (read access to actions) and
# GITHUB_REPOSITORY, as GitHub sets it.
set -u

no() {
  echo "not to be released: $1"
  echo "Run everything on this code first: gh workflow run ci.yml --ref <branch>. When it has passed, run this release again."
  exit 1
}

# The answer to a question to GitHub. The token is given on standard input: not for `ps` to show.
ask() {
  printf 'Authorization: Bearer %s\n' "$GH_TOKEN" | curl -fsS --max-time 30 --retry 2 -H @- \
    -H 'Accept: application/vnd.github+json' "${GITHUB_API_URL:-https://api.github.com}/repos/$GITHUB_REPOSITORY/$1"
}

number() { git show "$1:Cargo.toml" | sed -n 's/^version = "\(.*\)"$/\1/p' | head -n 1; }

# Whether HEAD differs from its parent in fotela's own version number and in nothing else.
only_the_version() {
  old=$(number 'HEAD^') new=$(number HEAD)
  [ -n "$old" ] && [ -n "$new" ] || return 1
  names=$(git diff --no-renames --name-only 'HEAD^' HEAD) || return 1
  printf '%s\n' "$names" | grep -Evqx 'Cargo\.(toml|lock)' && return 1
  lines=$(git diff --no-renames --no-ext-diff --no-color -U0 'HEAD^' HEAD) || return 1
  printf '%s\n' "$lines" | sed '/^diff /d; /^index /d; /^--- a\//d; /^+++ b\//d; /^@@ /d' |
    grep -Fvxq -e "-version = \"$old\"" -e "+version = \"$new\"" && return 1
  return 0
}

# Whether a run's jobs, on standard input, are all of them and all passed.
everything_passed() {
  jq -se 'length == 1 and (.[0] | (.jobs // []) as $jobs
    | (.total_count == ($jobs | length))
      and ($jobs | all(.conclusion == "success"))
      and (["test (linux", "test (macos", "test (windows", "walk (", "web", "deny"]
           | all(. as $name | $jobs | any(.name | startswith($name)))))' >/dev/null
}

if [ "${1:-}" = --self-test ]; then
  failed=0
  jobs() { # <name=conclusion>...
    printf '%s\n' "$@" | jq -Rn '[inputs | split("=") | {name: .[0], conclusion: .[1]}] | {total_count: length, jobs: .}'
  }
  taken() { "$@" | everything_passed || { echo "refused, and should not be: $*" >&2; failed=1; }; }
  refused() { if "$@" | everything_passed; then echo "taken, and should not be: $*" >&2; failed=1; fi; }
  taken jobs 'changes=success' 'web=success' 'deny=success' 'walk (the rest)=success' 'test (linux)=success' \
    'test (macos 1/2)=success' 'test (windows 1/2)=success'
  # Half of a platform failed; two platforms are not there; all was skipped; not every job is listed.
  refused jobs 'web=success' 'deny=success' 'walk (the rest)=success' 'test (linux)=success' \
    'test (macos 1/2)=success' 'test (macos 2/2)=failure' 'test (windows 1/2)=success'
  refused jobs 'web=success' 'deny=success' 'walk (the rest)=success' 'test (linux)=success' 'test (linux arm64)=success'
  refused jobs 'changes=success' 'web=skipped' 'deny=skipped' 'walk (x)=skipped' 'test (x)=skipped'
  refused echo '{"total_count": 2, "jobs": [{"name": "web", "conclusion": "success"}]}'
  refused echo '{}'
  refused echo ''
  [ $failed -eq 0 ] && echo "release-tested: the rules hold"
  exit $failed
fi

[ -n "${GH_TOKEN:-}" ] && [ -n "${GITHUB_REPOSITORY:-}" ] || no "nothing to ask GitHub with"
commits=$(git rev-parse -q --verify 'HEAD^{commit}') || no "no commit"
if git rev-parse -q --verify 'HEAD^2^{commit}' >/dev/null; then
  : # A merge is a commit of its own: only a run on it counts.
elif parent=$(git rev-parse -q --verify 'HEAD^1^{commit}') && only_the_version; then
  commits="$commits $parent"
fi

for commit in $commits; do
  runs=$(ask "actions/workflows/ci.yml/runs?head_sha=$commit&status=success&per_page=100") || no "GitHub could not be asked"
  # Not a pull request's: it tests a merge, which is other code than the commit it names.
  ids=$(printf '%s' "$runs" | jq -r '.workflow_runs[] | select(.event == "workflow_dispatch" or .event == "schedule") | .id') ||
    no "GitHub's answer was not understood"
  for id in $ids; do
    jobs=$(ask "actions/runs/$id/jobs?filter=latest&per_page=100") || no "GitHub could not be asked"
    if printf '%s' "$jobs" | everything_passed; then
      echo "tested: everything passed on $commit, https://github.com/$GITHUB_REPOSITORY/actions/runs/$id"
      exit 0
    fi
  done
done
no "no run of everything has passed on $(echo "$commits" | sed 's/ / or /')"
