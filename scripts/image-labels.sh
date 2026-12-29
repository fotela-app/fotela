#!/bin/sh
# The labels of the Docker image that move to <version>, one per line; none when it gets none.
#
#   latest   the newest finished release
#   rc       the newest release candidate, or the finished release after it: whoever follows it
#            comes to that one as well
#
# Standard input: every version's tag, one per line (v0.2.0, v0.2.0-rc.3); other tags are passed over.
# A label never goes back: 0.2.1 made while 0.3.0 has a candidate moves `latest` and not `rc`, and a
# beta moves neither. .github/workflows/image-labels.yml asks.
#
#   git ls-remote --refs --tags origin 'v*' | sed 's,.*refs/tags/,,' | scripts/image-labels.sh 0.2.0
set -eu

finished='[0-9]+\.[0-9]+\.[0-9]+'

# The newest of the versions on standard input. A finished release comes after its candidates,
# so it is sorted as if it were called -z.
newest() { sed -E "s/^($finished)\$/\1-z/" | sort -V | tail -n 1 | sed 's/-z$//'; }

labels() { # <version>, the tags on standard input
  versions=$(grep -Ex "v$finished(-rc\.[0-9]+)?" | sed 's/^v//') || true
  if [ "$(printf '%s\n' "$versions" | grep -Ex "$finished" | newest)" = "$1" ]; then echo latest; fi
  if [ "$(printf '%s\n' "$versions" | newest)" = "$1" ]; then echo rc; fi
}

if [ "${1:-}" = --self-test ]; then
  failed=0
  expect() { # <labels> <version> <tag>...
    want=$1 version=$2
    shift 2
    got=$(printf '%s\n' "$@" | labels "$version" | tr '\n' ' ')
    [ "$got" = "$want" ] || { echo "$version among $*: '$got', and should be '$want'" >&2; failed=1; }
  }
  expect 'rc ' 0.2.0-rc.3 v0.1.0 v0.2.0-rc.1 v0.2.0-rc.2 v0.2.0-rc.3
  expect 'rc ' 0.2.0-rc.10 v0.1.0 v0.2.0-rc.9 v0.2.0-rc.10
  expect 'latest rc ' 0.2.0 v0.1.0 v0.2.0-rc.3 v0.2.0
  expect 'latest rc ' 0.10.0 v0.9.0 v0.10.0-rc.1 v0.10.0
  # Not back: an old version again, a patch beside a newer candidate, a patch of an older release.
  expect '' 0.2.0-rc.2 v0.1.0 v0.2.0-rc.2 v0.2.0-rc.3
  expect '' 0.2.0-rc.3 v0.2.0-rc.3 v0.2.0
  expect 'latest ' 0.1.0 v0.1.0 v0.2.0-rc.3
  expect 'latest ' 0.2.1 v0.2.0 v0.3.0-rc.1 v0.2.1
  expect '' 0.1.1 v0.1.0 v0.2.0 v0.1.1
  # A beta is asked for by its number only; no tag, no label; other tags are none of ours.
  expect '' 0.3.0-beta.1 v0.2.0 v0.3.0-beta.1
  expect 'latest rc ' 0.2.0 v0.2.0 v0.3.0-beta.1
  expect '' 0.4.0 v0.2.0
  expect '' 0.4.0 search-eg2-1
  expect 'latest rc ' 0.2.0 v0.2.0 search-eg2-1 vacation v9
  [ $failed -eq 0 ] && echo "image-labels: the rules hold"
  exit $failed
fi

[ $# -eq 1 ] || { echo "usage: image-labels.sh <version>, the tags on standard input" >&2; exit 2; }
labels "$1"
