---
title: The operator channel
status: current
last_reviewed: 2026-12-24
applies_to: [crates/fotela/src/operator.rs, crates/fotela/src/operator_cli.rs, crates/fotela-core/src/config.rs, crates/fotela/tests/operator.rs]
---

# The operator channel

Whoever runs a server for somebody else can ask it how it is, on a socket on the server's own disk,
without an account in the library (OpenSpec `operator-channel`). It is off unless `config.toml` names it:

```toml
[operator]
socket = "/run/fotela/operator.sock"
```

It is needed because `serve` holds the data directory alone, so every other command says that it is in
use, and because the page's answers name libraries, folders and people.

## Asking

One line of JSON is answered for each line that comes. `fotela operator state|first-link [--json]` asks
for you: it reads only `config.toml` and does not open the data directory.

```
{"v":1,"ask":"state"}
{"v":1,"ok":true,"state":{…}}
{"v":1,"ok":false,"error":"bad_request"}
```

| `state` has | |
| --- | --- |
| `version`, `uptime_seconds` | |
| `health` | `ok`, or `cannot_record`: the writer stopped after an error, and nothing is recorded until `serve` is started again |
| `fixed` | the names an administrator cannot change ([fixed settings](fixed-settings.md)) |
| `photo_bytes` | the originals in the data directory, those in the trash too; an external library's are not |
| `backup` | `set_up`, `running`, `bytes`? (the room all backups take), `last_good`? (when the newest complete one was begun), `last_try`? `{"time", "result"}`: `complete`, `incomplete` or `failed` |
| `last_failure`? | `{"job", "time"}`: the newest failure among how the last job of each kind ended |

A key with `?` is left out while it is not known. `bytes` and `last_good` are what `serve` last read of the
backup folder: when it started, and after each backup.

The errors are `bad_request` (no question, or one this version does not know), `in_use` and `no_account`
(below) and `failed` (the log says why). A line has at most 4 KiB, and a connection that says nothing for 10 seconds is closed. Four are
answered at once, and a fifth waits.

## The first administrator's link

Whoever runs the server makes the administrator's account without choosing its password, and the
administrator sets it themselves:

```sh
fotela account create anna --admin --no-password   # before the first start: serve needs an account to be reached
fotela operator first-link                         # while it runs
```

`first_link` answers `{"path": "/reset#fr1_…", "ends"}`. The path goes after the server's address, and the
link is sent to the administrator with their login name, which the page asks for afterwards. It is a reset
link like any other ([accounts](accounts.md) §27.9): it works once, for 24 hours, and the document keeps
only its hash.

- **It is made only while nobody can ever have logged in**, and `accounts.json` says so: there is one
  account, and its password is still the word `unset`. Any password replaces that word for good, however it
  is set and by whatever version, so neither a restart nor losing the cache or the sessions opens the way
  again. The one way back is to restore a backup from before the first password, which has the account as
  it was then. Otherwise the answer is `in_use`; without an administrator it is `no_account`.
- **Only the newest one works.** Making one drops the one before, so that a link that was sent twice cannot
  set the password again later. Links an administrator makes on the page are not dropped this way.
- The log says that a link was made, never its token.

## Who may ask

**The system decides, by the socket's mode, 0600**: the user `serve` runs as, and root. This is the one
way in beside the route table, and `auth::decide` has no part in it. The socket is made under another
name, given its mode and only then listened on and renamed, so it can never be reached with a wider one.

With containers on Linux (2026-12-24), root outside the container and the same user got in and another
user got "Permission denied". `serve` does not also ask the system who connected: where Docker remaps
users, root outside is reported as nobody and would be refused.

## What it never tells

**No answer holds a word from a library**: no name, login, path, tag or search text, and not why a job
failed, since that sentence names folders and libraries. The types keep it so. `State` and `Refused` hold
numbers, times, switches and words of the program, and no `String` but the first link's path, which is made
from a token. A new field keeps to that, and
`no_answer_of_the_channel_holds_a_word_from_a_library` asks every question of a server full of a marked
word. What is sent to the channel is not written to the log.

## Starting

- **A socket nobody answers on is replaced**, as a killed server leaves one. A file, or a socket another
  program answers on, is left alone and `serve` does not start (`operator::open`).
- **The socket's folder has to be there**, outside the data directory, the cache, the backup folder,
  watched folders and external libraries (`FolderRules::check_socket`).
- **A key `[operator]` does not know stops `serve` from starting.** Each key there will close something, so
  one that is misspelt, or that a newer version understands, must not be passed over.
- **`[operator]` fixes `listen`.** Where `serve` listens is all it ever saves in `config.toml`, so with an
  operator nothing but the operator writes the file.
- **A restored copy has no `[operator]`**: it is set aside in `config.toml.restored`
  (`operator_set_aside`), so a library taken home does not answer where the original did.
- Unix only: on Windows `[operator]` stops `serve` from starting.

## Not done, not verified

- Making a library look only is the next part of the same change.
- Reading the size of a backup in a remote folder may be slow. It was tried with a folder on the same disk.
