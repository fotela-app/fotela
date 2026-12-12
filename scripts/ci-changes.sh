#!/bin/sh
# Say which parts of the CI a change needs, from the names of the files it
# touches: one name a line on standard input, `code=`, `backend=` and
# `licences=` lines (true or false) on standard output. `--self-test` checks
# the rules below.
#
#   code      anything that is built or run: the page is built and checked, and
#             either the backend's legs or, for the page alone, a short one run
#   backend   anything the Rust tests could notice: all three platforms
#   licences  either Cargo workspace's dependencies: the licence and advisory
#             check (`deny`), for the backend and for the Mac app (apps/mac, a
#             workspace of its own that no other leg builds)
#
# Only what is known to change nothing is left out. A file nobody thought of
# here runs everything, and so does an empty list: it more likely means that
# the comparison failed than that nothing changed.
set -eu

decide() {
  code=false backend=false licences=false seen=false
  # The last name counts also when no line end follows it.
  while IFS= read -r name || [ -n "$name" ]; do
    [ -n "$name" ] || continue
    seen=true
    case $name in
      # The page's own tree, its README and the like included. The Rust side
      # reads only paths.json and what is built; the page's leg tests both.
      web/*) code=true ;;
      # Below crates/ a text file may be test data or compiled in.
      crates/*) code=true backend=true licences=true ;;
      apps/mac/*) licences=true ;;
      docs/*|openspec/*|.claude/*|.agents/*|.impeccable/*|skills-lock.json) ;;
      # No folder: the documents at the top.
      */*) code=true backend=true licences=true ;;
      *.md) ;;
      *) code=true backend=true licences=true ;;
    esac
  done
  $seen || { code=true; backend=true; licences=true; }
  echo "code=$code"
  echo "backend=$backend"
  echo "licences=$licences"
}

if [ "${1:-}" = --self-test ]; then
  failed=0
  expect() {
    got=$(printf '%b' "$2" | decide | tr '\n' ' ')
    [ "$got" = "$1 " ] || { echo "for $2: got $got, want $1" >&2; failed=1; }
  }
  nothing='code=false backend=false licences=false' page='code=true backend=false licences=false'
  all='code=true backend=true licences=true' app='code=false backend=false licences=true'
  expect "$nothing" 'HANDOFF.md\n'
  expect "$nothing" 'docs/design.md\nopenspec/specs/a b/spec.md\nCLAUDE.md\n.claude/skills/x/SKILL.md\n'
  expect "$page" 'web/src/main.tsx\n'
  expect "$page" 'docs/design.md\nweb/README.md\n'
  expect "$all" 'web/src/main.tsx\ncrates/fotela/src/main.rs\n'
  expect "$all" 'crates/fotela/tests/fixtures/plain-v1/README.md\n'
  expect "$app" 'apps/mac/src/main.rs\n'
  expect "$app" 'apps/mac/Cargo.lock\ndocs/architecture/mac-app.md\n'
  expect 'code=true backend=false licences=true' 'apps/mac/ui/index.html\nweb/src/main.tsx\n'
  expect "$all" 'apps/mac/README.md\ncrates/fotela/src/main.rs\n'
  expect "$all" 'apps/other/x\n'
  for one in Cargo.toml Cargo.lock deny.toml rustfmt.toml .gitattributes .gitignore scripts/fetch-restic.sh \
    scripts/restic/LICENCES.txt .github/workflows/ci.yml something-new tools/notes.md 'docsx/a' '"docs/\\\\303.md"'; do
    expect "$all" "$one\n"
  done
  expect "$all" ''
  expect "$all" 'HANDOFF.md\nCargo.lock'
  [ $failed -eq 0 ] && echo "ci-changes: the rules hold"
  exit $failed
fi
decide
