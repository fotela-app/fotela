#!/bin/sh
# Whether the commit that is checked out was tested already: exit 0 when it is
# the merge of a branch whose pull request passed on exactly these files, 1
# otherwise, and whenever that cannot be told. Says why on standard output.
#
# A pull request is tested as merged into what main was then. When the merge
# now has the same files as the branch's last commit, main has nothing that
# the branch had not, so it had nothing then either: that run tested these
# files. A run that was cancelled, or failed, or that has not ended, is none.
#
# Needs the history (both parents), curl, GH_TOKEN (read access to actions)
# and GITHUB_REPOSITORY, as GitHub sets it.
set -u

no() { echo "to be tested: $1"; exit 1; }

[ -n "${GH_TOKEN:-}" ] && [ -n "${GITHUB_REPOSITORY:-}" ] || no "nothing to ask GitHub with"
branch=$(git rev-parse -q --verify 'HEAD^2^{commit}') || no "not a merge"
git rev-parse -q --verify 'HEAD^3^{commit}' >/dev/null && no "a merge of more than two"
here=$(git rev-parse -q --verify 'HEAD^{tree}') || no "no such tree"
there=$(git rev-parse -q --verify "$branch^{tree}") || no "no such tree"
[ "$here" = "$there" ] || no "main had changes that the branch did not"

api=${GITHUB_API_URL:-https://api.github.com}/repos/$GITHUB_REPOSITORY
# The token is given on standard input: not for `ps` to show.
answer=$(printf 'Authorization: Bearer %s\n' "$GH_TOKEN" | curl -fsS --max-time 30 -H @- \
  -H 'Accept: application/vnd.github+json' \
  "$api/actions/workflows/ci.yml/runs?event=pull_request&status=success&head_sha=$branch&per_page=1") || no "GitHub could not be asked"
printf '%s' "$answer" | tr -d ' \n' | grep -Eq '"total_count":[1-9]' || no "no pull request passed on $branch"
echo "tested already: a pull request passed on $branch, which has the same files"
