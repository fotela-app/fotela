---
title: Photo workers
status: current
last_reviewed: 2026-12-24
applies_to: [crates/fotela/src/workers.rs, crates/fotela/src/workers/, crates/fotela/tests/workers.rs, crates/fotela-media/src/worker.rs, crates/fotela-media/src/testkit/worker.rs, crates/fotela-core/src/photo.rs, crates/fotela-core/tests/made_elsewhere.rs]
---

# Photo workers

`serve` can have the heavy work on photos done on other computers: the thumbnails, the faces and the
search vectors. A worker is [`fotela-worker`](../../crates/fotela-worker/README.md); what the two say
to each other is in [Photo worker messages](../reference/worker-protocol.md). With no worker set up,
nothing on this page runs and `serve` does the work itself, as [faces](faces.md), [search](search.md)
and [the server](serve.md) say.

A worker sees each photo it is sent in readable form. Who runs it can look at them.

## Setting one up

Each `[[workers]]` entry of `config.toml` is one worker; whoever runs the server writes them, there is
no page for it, and `serve` reads them when it starts:

```toml
[[workers]]
address = "worker.example:8472"
fingerprint = "<the third part of the pairing code>"
token_file = "/run/secrets/fotela-worker-token"   # holds the second part
connections = 2                                    # photos at once, 1 without this line
```

An entry that cannot be read stops `serve`. A token file that cannot be read does not: that worker is
tried again, and the token is read anew for each connection. A restored backup has the entries set
aside, so that a copy sends no photos ([backup](backup.md)).

## Who writes

`serve` stays the only writer of a library. A worker answers with bytes, and
`fotela_media::worker::Worker` lets none through that is not what was asked for: a thumbnail has to be
a whole JPEG of the right edge and proportions, a face a box within the photo with a vector of its
model's length, a search vector of unit length under the identity asked for. What passes is kept
through the same functions as a result made here. A photo that was purged or turned while it was
away is looked up again before anything is kept, and then nothing is.

`originals/` and `meta/` never change through a worker.

## Which photo goes next

`workers/board.rs` knows what each photo lacks:

- one thread lists every library's photos when the index changed, and the thumbnails they lack;
- the faces thread and the search thread each say which photos lack their result, and under which
  version. A photo stays on their lists until its result is kept, so progress counts and the end of a
  model switch mean the same as without workers.

**A photo is sent once, for everything it lacks that this worker makes.** To make that true for a new
photo it waits until faces and search have both seen it, 5 seconds at most; when the server starts,
30 seconds at most, as search checks its model first. A photo that lacks its vector under two models,
during a switch, is sent twice, the model in use first.

**The photo that arrived last goes first**, by when it came into the library and not by when it was
taken, so what somebody just uploaded does not wait behind an old import. Its thumbnails are made
before anybody looks, also with faces and search off. A thumbnail somebody asks for before it is there
is made here at once, as without workers.

Nothing of this is on disk. After a restart it is found again from the index and `derived/`.

## Faces and search

With a worker set up, no face helper is started here, also not while no worker can be reached: a
server that is too small for the models must not start them because of a broken connection.

- **Faces** are looked for under the version the workers offer. Another version begins every library
  again, so the one in use (after a restart, the one most faces are kept under) stays until every
  worker named was heard from and none offers it any more. A worker that is gone for good is taken out
  of `config.toml`: until then, `serve` waits for it.
- **Search** still answers here, from the vectors here, and a worker never sees a search text. So the
  search model is needed here too, or a [shared search helper](search.md), as well as on a worker. The
  helper loads only what reads texts (`texts_only`, about 0.7 GB less memory) and runs at normal
  priority. A helper of an older version on another computer loads everything, and is still sent no
  photo. Of the speeds only `paused` matters: then no photo is sent for its vector. A switch to
  another model and an upgrade go on over the workers ([search](search.md)). So does the move from
  EmbeddingGemma 2 to its 8-bit form: a worker offers the models in its folder when it starts, and until
  one offers `eg2q8` the old photos wait for it (`waiting`), while new photos get their vector under
  `eg2` from a worker that still has it, and searches go on. What a worker made while
  search was off, or while the disk could not be written, is kept until it can be stored, so the photo
  is not sent again for it.

## When a worker cannot be used

| What happens | What `serve` does |
| --- | --- |
| It cannot be reached, its certificate or token is wrong, it speaks another version, or five photos or connections in a row went wrong | leaves it alone 10 seconds, then a minute, then 10 minutes each time, and uses the others; what several connections find at once counts once. A new start of `serve` tries it at once |
| It is busy with another household | asks again when it said to |
| It has fewer places than `connections` | goes on with the connections that have one; the others ask again when it said to |
| The connection breaks on a photo | sends the photo again, to any worker |
| Two connections in a row end on the same photo | passes it over until `serve` starts again |
| The photo cannot be decoded | passes it over at once |
| A result failed | tries once more, then passes that result over |
| A result is not what it says | leaves it to another worker, as if this one could not make it |
| The worker does not take that type or size, or says it cannot make that result | leaves it to a worker that does; once every worker was heard from and none does, it is passed over, when nothing else is left to send |
| No worker has the search or face model in use | the photos wait for it, and none is passed over |

While photos are left that no worker can be sent, the search and face states carry
`waiting: {"reason", "since"}` (no `since` when only the model is missing), and so does the `switch` of
the search state for the photos left under the model switched to; the settings show it. None names an
address. Browsing, uploads
and searches go on.

A connection is opened when a photo waits and closed after 10 seconds with nothing to do, since a
worker gives the place to somebody else.

## What is not built or tried

- A switch or an upgrade of the search model over a real worker has no test: only one model is published
  ([search](search.md)).
- A worker on Windows or macOS is built and tested, and is in no release: only on Linux does it end
  everything a photo started. [Installing](../guides/installing.md#photo-workers) says how to run one.

## Tests

`crates/fotela/tests/workers.rs` runs the real `serve` against `fotela_media::testkit::worker::StandIn`,
which can be told to be slow, busy, broken or dishonest. `a_library_indexed_by_a_worker_equals_one_indexed_here`
uses the real `fotela-worker`, and compares every thumbnail byte for byte, and with the helpers promised
([testing](../guides/testing.md)) the faces and vectors too. `FOTELA_DEBUG_TUNING` takes
`worker_again_ms` and `worker_idle_ms`.
