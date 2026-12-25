# Contributing to fotela

fotela is a small project with one maintainer. Bug reports, ideas and proposed fixes are welcome
as issues. Pull requests are open to collaborators only: GitHub refuses a pull request from anyone
else. Please read this page first: it says what saves a round trip, and what gets a pull request
closed.

`CLAUDE.md` and `docs/AUTHORING.md` hold the rules this page points at. Read them when a change
touches code or docs; this page is the short version.

## Before you start

- **If you are not a collaborator, an issue is the whole contribution.** Describe the bug or the
  change, and how you would fix it. The maintainer writes the change, or asks you questions in
  the issue.
- **Collaborators open an issue first** for anything larger than a small fix: a new feature, a
  change to a command, a change to the on-disk format, a new dependency. Wait for a yes before you
  write it. A bug report is not a go-ahead.
- **Say what you want to change before you change it** when the change touches
  `docs/reference/what-must-never-change.md`. Those are the maintainer's decisions, not a
  reviewer's.
- Look at `docs/README.md` and the open issues. Large parts of the project are planned already
  (the plan is the maintainer's and is not published), so ask in an issue first: a patch that goes
  another way is work thrown away.

## Set up and check

The Rust side is a workspace; the page in `web/` is built with npm and embedded into the binary.

```sh
(cd web && npm ci --ignore-scripts && npm run build)   # the page; Node 24; build it before cargo
cargo build --release
```

Without the first line the Rust build embeds a stand-in page. The program still works; the page's
tests do not.

The checks that CI runs, and that a pull request is expected to pass:

```sh
cargo test --workspace                                             # the whole suite, a few minutes
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny check                                                   # licences and advisories
(cd web && npm run licences && npm run check && npm test)          # licences, types, lint, tests
```

The backup tests need restic; `scripts/fetch-restic.sh` puts a pinned copy in `target/backup-tool`,
and without it those tests print `NOT TESTED`. CI runs them, so a change to backup code needs them.

To run one test file, or one test:

```sh
cargo test -p fotela-core --test integration view::
cargo test -p fotela-core --test integration view::thumbnails_come_out_upright
(cd web && npx vitest run src/screens/Viewer.test.tsx)
```

One long run is not part of CI and is not expected from a contributor:

```sh
cargo test --release -p fotela-core --test equivalence -- --ignored   # about 16 minutes
```

Some tests use external programs (HEIC, video, RAW, restic). They print `NOT TESTED` when the
program is missing, so a pass that skipped them is visible in the log. That is fine.

## Adding a photo service to move in from

People can move into fotela from another photo service, with their albums and details. One more
service is one Rust module, and needs no knowledge of the rest of fotela:
[Writing an import source](docs/guides/writing-an-import-source.md). Open an issue first, as above.

## What makes a good pull request

This section and [Review](#review) are for collaborators.

- **One change per pull request.** Unrelated reformatting, a second fix or a dependency bump in the
  same branch makes the diff hard to read and it will be sent back.
- **A test with the change**, unless the change is documentation. Tests state the property in the
  name: `thumbnails_come_out_upright_and_are_cached_under_derived`, not `test_thumbnail`.
- **The doc changes in the same pull request.** If you touch a path named in a doc's `applies_to`,
  update that doc or set its `last_reviewed` date (see `docs/AUTHORING.md` §7). A reviewer checks
  this.
- **No new dependency without a word first.** `deny.toml` is an allow-list of licences, and a new
  licence is the maintainer's decision.
- **The on-disk format does not change** unless the issue says it does. `crates/fotela-protocol`
  has byte-for-byte golden tests, and `design §11` is a promise to users.
- **The pull request title is the message.** History is merge commits, so the title is what someone
  reading `git log --graph` sees. Write it as a sentence about the change.
- **Commit messages** follow the repository's habit: a short imperative line, then why. There is
  no enforced prefix style.

## AI use

AI tools are allowed as a tool. The person who signs the pull request is responsible for it.

- **Read the whole diff.** You must be able to answer questions about every line, including lines
  written by an agent. A pull request that looks like unreviewed agent output may be closed without
  review.
- **Disclose it** in the pull request template. One line is enough: what was generated, and what
  you reviewed.
- **Do not send agent-written issues, comments or review replies** on another person's behalf.
  Issues and comments on this repository come from a person, written or checked by them.
- **Do not have an agent open pull requests on its own.** Autonomous agents may be used as a tool
  by you; they may not act as a contributor.

## Review

- One maintainer reads pull requests. Expect days, not hours, and do not tag for speed.
- A review may ask for a smaller change, or say no. That is not a comment on the report.
- A pull request with no activity for about a month may be closed. Reopen it or open a new one when
  you come back; nothing is lost.
- The maintainer merges, and merges when it suits the project.

## Reporting a bug

Open an issue with:

- what you ran, and what you expected;
- what happened, including the error text and the exit code (0 fine, 1 a problem in the data,
  2 usage or environment);
- `fotela --version`, the platform, and the Rust version (`rustc --version`);
- whether the data directory is local or on a network file system.

Do not attach private photos or a personal data directory. A synthetic file that reproduces the
problem is better, and `crates/fotela/tests/` shows how the fixtures are built.

## Security

Do not open a public issue for a vulnerability. See [SECURITY.md](SECURITY.md).

## Code of conduct

[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

## Licence

The project is AGPL-3.0-only ([LICENSE](LICENSE)), with one additional permission for app stores
([APP-STORE-PERMISSION](APP-STORE-PERMISSION)). By sending a pull request you agree it may be
distributed under those terms, the additional permission included. There is no CLA and no DCO sign-off today, so the project cannot be
relicensed later without asking every contributor.
