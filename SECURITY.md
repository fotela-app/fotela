# Security policy

fotela is a self-hosted photo library: a Rust program and a web page that run on hardware you
control. It has never been audited, its releases are early ones (0.x), and it is one person's
project. Treat it accordingly when you decide what to put in it.

## Reporting a vulnerability

Do **not** open a public issue. Report privately, through one channel, not both:

1. **GitHub private vulnerability reporting** — the [Security
   tab](https://github.com/fotela-app/fotela/security/advisories/new) of this repository. This is the
   preferred way: the report, the fix and the advisory stay in one place, and it is private until
   the fix ships.
2. **Email** — security@fotela.app. Use it if GitHub is not
   workable for you; the Security tab above reaches the same person.

## What a report needs

- What an attacker gains, and what they need in order to gain it: an account on the instance, a
  share link, network access to the host, or nothing at all.
- Steps that reproduce it, ideally against a fresh data directory (`fotela init` and nothing else),
  and confirmation that you ran them.
- `fotela --version`, the platform, and how it was built (release archive or `cargo build`).
- Whether the data directory is local, on NFS or on another network file system, and whether
  accounts are set up. Several behaviours depend on these.

Remove private photos, real paths and account details from anything you attach. A synthetic file
that reproduces the problem is better than a real photo.

### How to write it

1. **Overview first, written for the public**: what is affected and what an attacker can do, in a
   few sentences. If the report is confirmed, this text becomes the description of the advisory,
   so write it without code names or private details.
2. **Then the details**: the reproduction steps, the code you looked at, and a fix if you have one.

Give the severity the issue really has. A high score does not make the fix arrive sooner.

## What happens next

- The report is read and answered. One maintainer, so expect days, not hours.
- A confirmed problem is fixed on `main`. The fix reaches people in the next release; older releases
  get no backports.
- An advisory is published when the fix is on `main`, or earlier if the problem is already public.
- Credit is given unless you ask otherwise. There is no bug bounty, and no payment.

## Scope

**In scope.** Anything in this repository: the CLI, `serve` and its routes, accounts and sessions,
device tokens, uploads, watched folders, the web page, and the reading of a data directory. So is a
way to reach another person's photos on a correctly deployed instance.

**Out of scope.**

- **Your deployment.** fotela does no TLS itself and leaves it to a reverse proxy
  (`docs/architecture/listening-and-devices.md`). An instance exposed to the internet without TLS,
  without a proxy, or with `--no-login` is a deployment choice, not a vulnerability. Plain HTTP to
  the reverse proxy is allowed on purpose.
- **An attacker who is already an administrator.** The administrator owns the machine and the
  files. A missing restriction on an administrator is not a vulnerability here.
- **Data at rest without encryption.** Plaintext is the default and is documented. Encryption at rest is an optional mode for an untrusted host, not a promise this policy
  makes. Whole-machine security is left to FileVault, BitLocker or LUKS.
- **A vulnerability in a dependency**, unless fotela uses it in a way that makes it exploitable
  here. Report those upstream.
- **Denial of service, spam, brute force and social engineering.** Do not run them against an
  instance you do not own. fotela throttles logins by design (`crates/fotela/src/throttle.rs`); a
  limit that can be worked around by an unauthenticated attacker is still worth reporting.
- **Automated scanner output with no demonstrated impact**, and effects that depend on a
  configuration the project documents as unsupported.

## Everything fotela already assumes

These are documented and are not secrets. A report about one of them gets a doc fix, not an
advisory.

- Passwords are hashed with Argon2id, and session tokens are stored as a BLAKE3 hash
  (`crates/fotela-core/src/accounts.rs`, `crates/fotela/src/session.rs`).
- The session cookie is `HttpOnly; SameSite=Strict`, and `Secure` when the origin is https
  (`crates/fotela/src/login.rs`).
- No telemetry, and no outbound connection by default.
- An external library's folder is never written to, and a watched folder is written to only with
  its delete switch on.
- `serve` answers only the routes in its table. A route outside it is a bug.

## Reports written by an AI agent

AI tools are fine for finding a problem. You are responsible for the report either way.

- Reproduce it yourself, and say that you did.
- Read it before you send it. A report you have not read will be closed.
- Keep it short and specific. A wall of generated text is not a report.
- Do not mass-submit generated reports. It costs the maintainer the time that goes into fixes, and
  it ends the conversation.

## Disclosure

Tell the maintainer before you publish, and before you request a CVE. Sixty days from the report is
the expectation; if a fix takes longer, the maintainer will say so and why. If a fix ships sooner
and you can update, publishing sooner is fine.
