---
title: Search
status: current
last_reviewed: 2027-01-01
applies_to: [crates/fotela-search/, crates/fotela-media/src/search.rs, crates/fotela-media/src/remote.rs, crates/fotela-media/assets/search/, crates/fotela-core/src/search/, crates/fotela-store/src/search_folder.rs, crates/fotela-store/src/vectors.rs, crates/fotela/src/search.rs, crates/fotela/src/search_cli.rs, crates/fotela/tests/search_serve.rs, crates/fotela/tests/search_cli.rs, crates/fotela-core/tests/search.rs, scripts/build-search-pack.sh, scripts/search-pack/]
---

# Search

Finding photos by describing them, in any language the model reads (OpenSpec `semantic-search`).
Each photo gets a vector from a model; a search turns the description into a vector of the same
space and ranks the photos its filters allow by how near they are. Nothing about it is truth:
the vectors, the model and its settings are caches, made again when lost.

## The helper and its packs

A separate program, `fotela-search` (`crates/fotela-search`), runs the model, as `fotela-faces`
runs the face models: a crash or a memory spike ends that process, never `serve`. It is the only
crate besides `fotela-faces` that may depend on `tract-onnx` (`deny.toml`).

- **Packs.** The helper knows its packs (`pack.rs`): each file's name, SHA-256, size and address.
  The default is `eg2q8`, EmbeddingGemma 2 with its weights in 8 bits; `eg2` is the same model as
  published, which the default was until 2026-12-26 and which says `replaced_by`. `eg2` is Google's
  published photo encoder, a backbone and token
  table exported by `scripts/build-search-pack.sh` with pinned versions (the export is written in
  a canonical order, so the bytes and their hashes are the same on every run), the tokenizer, the
  Apache-2.0 licence and a notice naming the Gemma Prohibited Use Policy. `eg2q8` is made from those
  files by `crates/fotela-search/examples/quantise_pack.rs`, with tract's own 8-bit block weights
  (Q8_0) in tract's NNEF form, the same bytes on every run: less to download and less memory, not
  more speed. A file that ends in `.nnef.tar` is read as NNEF, any other as ONNX.
- **Identity.** A pack's identity names the pack and the preparation of photos and texts
  (`eg2q8-86e5e51a`): vectors of one identity are never compared with another's.
- **Installing.** `fotela-search install --models <dir> <file>…` (and `fotela search install`)
  copies the files into a staging folder, checking each SHA-256 as it copies, and renames it into
  `<dir>/<id>/` with `installed.json` (a hash of the files) last. The models folder is
  `<cache>/db/models/` (`fotela_store::SearchFolder`): not backed up.
- **Downloading** (design 3b, the user, 2026-12-17). The files are published as the releases
  `search-eg2q8-1` and `search-eg2-1` of `fotela-app/fotela` on GitHub; their addresses and hashes are in the helper.
  `{"download"}` (and `fotela-search download`) fetches each over HTTPS with `ureq` on the same
  rustls and ring, the certificates checked against the system's own store (`rustls-native-certs`;
  not `webpki-roots`, whose licence is not on the list), https only, redirects included, the
  proxy variables honoured, giving up after 30 s without a connection or 60 s without a byte, and
  installs them as above; the hash decides. It answers its progress about every second; ending its
  session (its own process here, its own connection there) cancels it, and an interrupted download
  starts again. The Docker image carries Debian's `ca-certificates` for this. Nothing downloads
  unless an administrator chooses a model not installed (`POST /api/admin/search/model`), or an
  upgrade's new default pack is not installed where search is already set up (a pack answers):
  then the worker downloads it in the background, again at most once an hour after a failure, and
  the switch begins once it is installed. A server that never set search up connects nowhere. A
  download is a job of the desk (`console::Kind::Download`): one at a time, beside the other jobs,
  refused (409) on a computer with less [memory](#memory-and-processor) than the pack's minimum. What a failure says to a
  person names a file and what the network did, never a path; the log has the rest.
- **The check.** Before a pack is used, fotela has the helper embed two public-domain photographs
  and two texts (`fotela_media::search::KNOWN`); each vector must be within cosine 0.999 of the one stored
  for the identity (`crates/fotela-media/assets/search/`), and each photo nearer its own text. A
  pack that fails is not used. Checked on Apple M5 and on
  x86_64 Linux (`eg2` 2026-12-17; both packs on both, and on arm64 Linux, 2026-12-26).
- **Memory and processor.** See [below](#memory-and-processor).
- **Speed.** The helper runs at the lowest CPU priority (nice 19 on Unix) unless asked otherwise,
  and uses the threads it is told.

### Memory and processor

The helper says in `hello` the `memory` of its computer (its container's limit when less) and
`slow_cpu`, each found out by itself when it starts; nobody is asked and nothing is set (OpenSpec
`quantised-search-pack`, the user, 2026-12-26).

- **A pack has a minimum of memory** (`MEMORY` in `crates/fotela/src/search.rs`, by pack), and is
  not begun with below it: `eg2q8` 2 GB (4 recommended), `eg2` 4 GB (8). `too_little_memory` is the
  one rule: seven eighths of the figure pass, as a computer sold with 4 GB may say 3.7, and so does a computer that does not say. It is asked when
  an administrator downloads or chooses a pack, by an upgrade's download, by `fotela search install`
  (before anything is copied) and `fotela search index` (before the model is loaded), and by the
  worker's check, which finds a pack put there by hand (`Off::Memory`).
- **What works is not turned off.** A pack under which any photo has a vector, of a pipeline before
  too, goes on, and choosing the pack that answers, which gives a switch up, is never refused.
- **With photo workers only the download is refused**: the helper then loads only what reads texts.
  A shared helper's memory is not this fotela's to judge.
- `fotela-search install` and `download`, run by hand, do not refuse: that program does not know
  whether it will be given photos. The check does, once a fotela uses it.
- **A slow processor is a warning, never a refusal.** `slow_cpu` is true on x86_64 without both AVX2
  and FMA, for which `tract-linalg` has its fastest kernels short of AVX-512; false on every other
  architecture. How much slower such a processor is was not measured, so no figure is given. A
  computer can have the instructions and still be slow: the time left, measured on its own photos,
  says so.

## Vectors

`fotela-store` keeps two files per library and identity under `derived/` (`vectors.rs`): the rows
(hash, live byte, orientation, pixel version) and a bare array of 512 little-endian `f32` per
photo. A photo's picture is its upright original decoded in memory at 1440 pixels
(`fotela_media::upright`), never a thumbnail; a photo turned another way since gets a new vector.
A purge kills the photo's vector. Choosing a photo (`LibraryVectors::begin`) and keeping its vector
(`store`) are two steps, so that several can be out at once; `embed` does both for the next photo, and
one turned or purged meanwhile is not kept. `serve`'s worker and its read side share one table per library
and identity.

## In `serve`

With [photo workers](workers.md) set up, the helper here is asked texts only and loads without its photo
encoder; the thread below says which photos lack a vector and keeps what comes back.

Who gives the photos their vectors is one question with one answer, `SearchDesk::describes`: the
workers when any is set up; nobody beside a helper shared by several households without them; else the
helper. What follows from it (the speed, what is removed, whether a switch can go on) asks there.

`crates/fotela/src/search.rs`. One background worker, a thread of its own as the face worker is:

- after the server answers it checks the chosen pack; until it passes, the search routes answer
  503 `search_off` with why (no helper, the model not installed, a failed check, a remote helper
  unreachable or not paired);
- it takes a few photos of one library at a time, each once no request is being answered
  (`quiet::Requests`), at the speed an administrator chose:

  | Speed | Threads | Rest |
  | --- | --- | --- |
  | `paused` | | no photo is taken |
  | `low` (default) | 2 | after each photo, as long as it took, decoding included |
  | `normal` | half the cores | none |
  | `full` | every core, the helper at the normal CPU priority | none |

- a search waits at most a second for a helper at the lowest priority (the photo in flight, then
  its own text): past it, `SearchDesk::text`'s timer has `SearchEngine::cut` end the request in
  flight (the helper here killed, or the connection to a remote one closed, whose `--listen` front
  then ends that connection's helper within 0.2 s), and the text is asked at normal priority. On
  a Linux server with every core busy a search otherwise took about 100 s, a photo at nice 19 some
  200 s; at normal priority it took about 4 s, the model loaded again (2026-12-17). A search that
  finds the helper resting starts it at normal priority at once: at the lowest the model takes 1
  to 1.5 s to load even on an idle computer. The searches after either are answered at normal
  priority too, that helper's photos waiting, until a minute passes with none
  (`SearchEngine::searches_hold`, asked only when it has a photo to take); then it goes back to the
  lowest priority. Measured with the real `serve` and pack (2026-12-17, Linux arm64 container on 10
  cores, `yes` on every core at nice 0, indexing at `low`): a search 0.04 to 0.55 s idle; under the
  load the first search after a minute with none 5.6 to 6.4 s (the second's wait, then the model
  loaded at normal priority), the ones after it 0.13 to 0.55 s. The cut photo is not passed over (`Trouble::Cut`): it is taken again. Below 8 GB
  during a switch the target's photo is cut the same way, but not the making and check of a
  switch's engine (`Worker::plan`, `check`), which a search waits for. At `full` nothing is cut:
  the helper is already at normal priority;
- a photo no picture can be made of, or one the helper fails on twice, is passed over until the
  server starts again; five failures in a row turn search off until the pack passes its check
  again, ten minutes later;
- the helper is ended after ten minutes with nothing to do, to give its memory back;
- query vectors are kept by identity and text (64 of them), so every page of one search ranks
  against the same vector. The text is never logged.

The settings are `settings.json` in the models folder (`{"speed", "model"?, "serving"?,
"helper"?, "similar"?}`, keys a later build wrote kept), read at start (a damaged file is read as the
defaults) and written whole only through the writer thread, from an administrator's
`POST /api/admin/search/indexing`, `/model` and `/helper` and `POST /api/admin/similar`, and by
the worker as a switch goes.

### The settings file is shared

The key `similar` (`{"on", "speed", "external"}`) holds what an administrator chose for
[similar photos](similar-photos.md). It is in this file and not in one of its own, and search keeps
the whole file in memory and writes it whole. So `similar` is read and changed only through search's
settings (`Settings` and `save_for` in `search.rs`), from `POST /api/admin/similar`. A write by
anything else would be lost at the next one. The key is rewritten only when it changes, keys inside
it that this build does not know are kept, and a value it cannot read counts as off.

### The helper on another computer

For a computer too small for the model, the helper runs on another one
(`fotela-search serve --listen`, [its README](../../crates/fotela-search/README.md); the Docker
image runs it too). `fotela_media::remote` is the client: TLS 1.3 with ring, the certificate
accepted only when its SHA-256 is the paired one and the handshake is signed with its key, then the
token as the first line. A `SearchHelper` is local or remote; nothing above it differs, but a
remote helper installs no pack from here (`fotela search install` says to install it there; a
download is made there, over a connection of its own, the front passing its progress lines on as
they come) and its CPU priority is asked per connection.

- `POST /api/admin/search/helper`, with the password again (or [signing in again](outside-sign-in.md)), takes `{"where": "this"}` or an
  `address` and the `code` the helper printed. The pairing is tried first (reached, certificate,
  token, its packs) and refused with why; then it is kept in `settings.json`
  (`helper: {address, token, fingerprint}`) and the worker checks search again with it. The same
  model on both gives the same vectors, so nothing is indexed again.
- The token and the code are never answered, printed or logged: the admin answer says
  `{"where": "this"}` or `{"where": "remote", "address"}`. `fotela search` uses the same helper as
  `serve`.
- Each connection there is a helper process of its own: a kept connection found closed (the helper
  started again, or an idle connection closed) is made again once, the model and threads loaded on
  it before the request is sent again (`SearchSession::ask`).
- A helper that cannot be reached turns search off (or holds a switch) with its own reason, and is
  tried again after 10 s, 1 min, then every 10 min. A photo is never passed over because of it,
  and there is no fallback to a helper here. One that is not the paired one (another certificate,
  a token refused) says to pair it again.
- The helper makes its key, certificate and token once and never replaces ones it cannot read: it
  stops with the name of the file, since with another certificate every fotela is paired again. A
  lost token alone is made again by `fotela-search pair --reset`.

### A helper shared by several households

A server that runs a fotela for each of several households can run one helper for all of them
(`fotela-search serve --listen … --shared`, [its README](../../crates/fotela-search/README.md);
OpenSpec `derived-workers`, decision 12). It turns search texts into vectors and nothing else; the
vectors of photos, the ranking and the photos stay in each household's own fotela.

- **Set in `config.toml`**, by whoever runs the server, not on the page:

  ```toml
  [search_helper]
  address = "search:8471"
  fingerprint = "<the last part of the household's pairing code>"
  token_file = "/run/secrets/fotela-search"
  ```

  The token (the code's middle part) is alone in its file, outside the data directory, because
  `config.toml` goes into the backup. The entry goes before a helper paired on the page, whose
  route then answers 409. An entry that cannot be read stops `serve` at its start, with a listening
  flag too, and so does a `config.toml` that is no TOML and names the table; a token file
  that cannot, turns search off with a reason and is tried again as an unreachable helper is. So
  does a token the helper refuses: the search refused has the file read again, so a token replaced
  in it is taken without a restart. There
  is never a fallback to a model here: each household would load one. A restore sets the entry
  aside ([backup](backup.md)), so that a copy does not search as the original's household.
- **`hello` says it is shared** (`shared`, `max_characters`), and then: the check compares the two
  known texts only; no photo, thread count or priority is sent, and the speed is as `paused`;
  photos with no vector are said to wait, none is passed over and search stays on, until a worker
  gives them theirs ([photo workers](workers.md)); its models cannot be
  downloaded or deleted from here (409); a text is never cut to be asked again, which would put it
  at the end of the line. A search over `max_characters` characters is 400.
- **Vectors are not lost to it.** Without photo workers nothing here can make a photo's vector again
  beside a shared helper, so none is removed while it is used, also under models it does not know.
  When, after an upgrade, it cannot load the model the photos have their vectors under, search is off
  with that reason and tries again (`Off::Before`), where a helper of one's own would move to the new
  model and fill it.
- **With photo workers** the vectors of a model that is gone are removed as with a helper of one's own.
  When the shared helper cannot load the model the photos have their vectors under, it depends on
  whether it still has it (the pack installed there, the identity its own or in `previous`). If it has,
  search is off with that reason and tries again. If not, it can never load it, and no worker is asked
  for a photo while search is off: so search goes on with the chosen model, and the workers give the
  photos the rest.
- **No mix-up.** Each text carries a number the answer must repeat, on both hops. An answer with
  another number, or none, fails that search and ends the connection, so nothing late is read as
  the next one's. The query cache is each fotela's own.

### Switching the model

Choosing another installed pack starts a switch; searches go on with the model before until every
photo has a vector under the new one:

- `settings.json` gets `model` (the pack chosen) and `serving` (the pack and identity searches are
  answered with), written before anything else, so a server stopped mid-switch takes it up again:
  at start both packs are loaded, and a `serving` pack that is gone or is another model now gives
  way to the chosen one;
- the worker holds two engines, each its own helper process, and gives a new photo its vector
  under the serving model first, then the chosen one (so two models are in memory meanwhile);
- below 8 GB on the helper's computer (as its `hello` says, a container's limit when less; one
  that does not say counts as below), the two are never in memory together: a desk lock (`Turn`)
  lets one engine's helper run at a time and ends the other first; a search ends the new model's
  helper and is answered by the old one; the new one is taken at the lowest speed only once the old
  one's helper rested (its idle time, ten minutes); a new photo gets its vector from the one in
  memory. Making and checking engines (a switch begun, search checked again) happens under the
  same lock, each ended once it passed. The switch is slower there, never heavier;
- the switch is done when, after a fresh look at the index, every library has every photo it can
  have under the chosen model, the photos the helper failed on having been tried once more; one
  write of `settings.json` drops `serving`, and searches move;
- a search's cursor names its identity: a cursor from before the move is 410 `start_over`;
- a chosen pack that fails its check or fails on photo after photo holds the switch (`held`, tried
  again ten minutes later) and never stops search; choosing the serving pack again gives the
  switch up;
- nothing is removed by a switch: every installed pack keeps its vectors, so going back to a pack
  whose photos all have theirs is at once. An administrator deletes a pack with
  `POST /api/admin/search/packs/remove` (refused, 409, for the pack chosen, the one serving and the
  one switched to); the helper removes its folder (`{"remove": id}`), and the worker then removes
  the vectors of identities no engine and no installed pack has.

With [photo workers](workers.md) a switch and an upgrade go the same way, with a helper of one's own
and with a shared one: the helper loads both models for texts only, and the workers make the vectors,
those of the model in use first. While photos are left that no worker can be sent, because none can be
reached or none has the new model yet, the `switch` in both answers says why
(`waiting: {"reason", "since"?}`); not while paused, which is why then. A photo no worker can read is
passed over and does not hold the switch.

### Upgrades

An upgrade of fotela never makes search answer less or differently while it settles
(decision 8a of the OpenSpec change). It is noticed from the vectors, nothing being recorded for it:
when search starts with no switch in `settings.json` and the chosen pack's identity now has no
vector in any library while another identity the helper still loads has some, an upgrade switch
begins from the one with the most (the chosen pack's first among equals): `serving` is written with
`"why": "upgrade"`, and it goes on as any switch.

- **A new pipeline** (the helper's `PIPELINE` changed): the helper keeps the one before for one
  release (`pack::PREVIOUS`), lists its identities in `hello` (`previous`) and loads one with
  `{"load": id, "identity": …}`. Search answers under the old identity, with the old pipeline's
  query vectors, while the new vectors are made; the same files, so nothing is downloaded. The
  vectors of a pipeline kept from before stay until the helper no longer lists it.
- **A new pack by default** that is not installed: the switch is held as target trouble holds one,
  and search answers with the old pack; where search is set up the worker downloads it (above).
  So `eg2q8` takes over from `eg2` where nobody chose a model; `settings.json` naming `eg2` keeps it.
  Where no photo has a vector yet, an installed pack the default says it replaces (`replaced_by`)
  answers until the default is installed. The page leaves out a replaced pack that is not installed.
- **`fotela search`** follows `settings.json` as `serve` does: `query` and `status` use the pack that
  answers. `index` gives vectors under the chosen pack when it is installed, so that somebody who
  only uses the command line can move over too.
- **A remote helper not upgraded** keeps answering under its own identity; the admin answer's
  `helper.outdated` says its version is not fotela's. **One upgraded while `serve` runs** is
  noticed when fotela connects to it again: the connection loads the identity in use (a pipeline it
  keeps) and asks `hello`; another identity for the pack makes the worker check search again,
  which begins the upgrade switch.
- **Photo workers not upgraded yet**: a server upgraded first goes on giving new photos the vector of
  the pipeline in use, and the switch says that no worker has the model. It goes on by itself once a
  worker offers the new one (an idle worker is asked again every ten minutes while photos wait). An
  upgraded worker still makes the vectors of the pipeline before (`previous`), so one upgraded first
  holds nothing up.
- A helper reloaded after its rest loads the identity it was asked for, so an engine of a pipeline
  kept from before stays one.
- `fotela-media`'s real-pack test checks every pipeline the helper keeps against its known
  vectors, so a kept one cannot break unnoticed.

| Route | Needs | Answer |
| --- | --- | --- |
| `GET /api/v1/libraries/{slug}/search?q=…` | reader | a page of photos, the nearest first ([app contract](../reference/app-contract.md)) |
| `GET /api/v1/libraries/{slug}/search/state` | reader | whether search can be used, the speed, the library's progress |
| `GET /api/admin/search/model` | administrator | the packs the helper knows (each `removable` or not), the chosen one, the one serving and its identity, a switch's progress over every library, `why` (`chosen` or `upgrade`) and `waiting` (why its photos wait for a photo worker), the speeds, `workers` (true) when photo workers look at the photos, `helper` (where it runs, its `version`, `outdated`, its computer's `memory` in bytes when it said, `slow_cpu` (true) when its processor is slow for the model and it looks at the photos itself, `shared` for one shared by several households, which leaves `memory` and `slow_cpu` out, as they are where the computer is hidden ([fixed settings](fixed-settings.md)), `operator` when `config.toml` names it), each pack's `memory` (`minimum`, `recommended`, bytes, and `short` (true) when the computer has too little) when it has figures |
| `POST /api/admin/search/indexing` `{"speed"}` | administrator | the same, after the speed is saved |
| `POST /api/admin/search/model` `{"model"}` | administrator | the same, after the choice is saved; for a pack not installed, 202 with `download` (`model`, `done`, `total`, bytes) once its download has started, the choice saved when it is installed; 409 below the pack's minimum memory, installed or not, but for the pack that answers, or while another job runs; 400 for a pack the helper does not know |
| `POST /api/admin/search/download/cancel` | administrator | the same, the download asked to end; 409 when none runs. A download that failed or was cancelled is said in `download_failed` (`model`, `reason`) until another starts |
| `POST /api/admin/search/packs/remove` `{"model"}` | administrator | the same, after the pack is deleted; 409 for a pack in use, 400 for one not installed |
| `POST /api/admin/search/helper` `{"password", "where": "this"}` or `{"password", "address", "code"}` | administrator, password again | the same, with `helper`, after the pairing was tried and kept; 400 with why when it cannot be used; 409 when `config.toml` names the helper |

A search computes its candidates again on every page (`fotela_index::search_candidates`: the
library's images not in the trash and not waiting, with the filters), ranks them by exact dot
product (the vectors are unit length), the highest first and then by asset id, and pages with a
cursor of the last score's exact bits and asset id.

Which of them are likely matches (`rank::likely`, the answer's `likely`): the ranked photos whose
score reaches the pack's own mark (`LIKELY_SCORES`: 0.66 for both packs of EmbeddingGemma 2), or is
3 deviations or more above the mean of every candidate's score; at most 60 of them; under 50
candidates, or when every score is alike, every ranked photo. A higher score passes first, so the
likely ones are the first of the list and `likely` is a count, the same on every page. The page and
the phone show the likely ones, then "Show less likely matches".

Neither half does alone. The deviations measure how rare a photo is in the library: once more than
about a tenth of it matches, the matches raise the mean and the deviation, and hide each other. The
mark alone cuts some searches in whole Chinese sentences short. A mark holds for one model only, so
a new pack needs its own measurement; until then it has the deviations alone, as before.

Measured on 2026-12-28 with the model's scores, for searches in English and Chinese, as correct
photos shown / share of those shown that are correct / photos shown (median):

| Photos searched | 3 deviations alone (before) | With the mark |
| --- | --- | --- |
| 2,600 of Crossmodal-3600 | 73 % / 37 % / 30 | 81 % / 31 % / 51 |
| made up so that 15 % match | 3 % / 58 % / 1 | 88 % / 86 % / 30 |
| made up so that 30 % match | 0 % / 0 % / 0 | 87 % / 94 % / 37 |
| a family library of 195, labelled by eye | 47 % / 92 % / 2 | 97 % / 79 % / 16 |
| the same, for 14 things not in it | 0.7 shown on average | 0.8 |

The labels of Crossmodal-3600 miss correct photos, so its shares are understated. The mark was chosen
on these photos too, and no library of tens of thousands was measured: there a search for something
absent can still show wrong photos. Also measured and not used: at least 12 photos (12 wrong ones when
nothing matches), a margin from the best score (cuts rare subjects short), the largest gap between
two scores, and the deviations against a fixed set of other photos (about as good, but a set of
vectors to ship for each model).

## Tests

- `crates/fotela/tests/search_serve.rs`: the routes against the real `fotela serve`, with a
  stand-in helper (a Perl script) that answers the known photos and texts with their stored
  vectors, so the server's check passes as it does for the real pack.
- `crates/fotela/src/search.rs` (`switching`): a switch run by the worker with a two-pack stand-in
  whose packs are taken without their check; the start-up after a stop mid-switch is tested on
  `check` itself, and by starting a server on a copy of the data of one stopped mid-switch, not by
  killing the real binary. The switch and upgrade tests run three times: with the helper describing
  the photos, with a stand-in photo worker, and with that worker beside a shared helper. The real
  `serve` takes only the published pack, so a switch or an upgrade of its own model is not tested
  with it, nor with the real pack over a real worker (NOT TESTED).
- `crates/fotela-search/tests/listen.rs`: the real `--listen` front with fotela's client: the
  packs over TLS, another token, another certificate, the certificate without its key (a bad
  handshake signature), unreachable, four connections and the 10 s deadline; with the real pack,
  the same vectors local and remote (NOT TESTED without `FOTELA_SEARCH_MODELS`).
- `crates/fotela/src/search.rs` (`switching`): pairing through the route against a TLS stand-in
  (wrong password, a malformed code never said back, unreachable, a refused token), and a helper
  that goes away: nothing passed over, search back after the retry; one started again: the next
  request reconnects with the model loaded again.
- `crates/fotela/src/search.rs` (`switching`): the second's patience, with stand-ins whose photos
  and texts never end at the lowest priority while a file is there (or a flag, remote): a search
  ends the photo in flight (its process gone), is answered at normal priority within 1 to 5 s, the
  next at once, and the photo is taken again once searches are quiet; a search whose own text
  hangs; a remote helper's photo; below 8 GB the target's photo. The `--listen` front's closed
  connection is a unit test of `listen.rs`.
- The shared helper: `crates/fotela-search/src/shared/tests.rs`, with a Perl stand-in for the model
  process (turns, a late answer, one under another number, a text that ends the process, a removed
  household, the caps); `crates/fotela-search/tests/shared.rs`, the real program with fotela's
  client, and with the real pack (NOT TESTED without it) the same vectors as without `--shared`,
  many households at once each given the vectors of their own texts, and a marked text found in no
  output and no file; `crates/fotela/src/search.rs` (`switching`), the serve side: no photo sent
  and search on, 100 characters, no cut, the token file read again.
- `crates/fotela-search/src/download.rs`: the download against an HTTPS server in the test with a
  certificate of its own: a pack whole with its progress, a file that is not the published one (what
  was installed stays), another length, a file cut short, a redirect to https and one to http, a
  server that stops sending, a cancel, an untrusted certificate. One test fetches the pinned
  Apache licence text through the system's store and the network, only with
  `FOTELA_TEST_DOWNLOAD=works` (passed on macOS, 2026-12-17). In a `debian:trixie-slim` container
  (arm64) `fotela-search download` without `ca-certificates` says so; with them it reached GitHub
  (404: the release is not published yet) and left no staging folder.
- `crates/fotela-search/src/listen.rs`: a download's progress passes through the front line by
  line, and a cancel there ends the helper's process for that connection.
- `crates/fotela/src/search.rs` (`switching`): a model not installed downloaded as a job (one at a
  time, its progress, nothing chosen before it is installed, then the switch), one that fails
  (its reason, nothing chosen, asked again), a cancel, a computer with too little memory (a pack
  downloaded, chosen, put there by hand, in use, given up, with photo workers), a slow processor, an
  upgrade's new pack downloaded in the background where search is set up and not where it is not.
- The acceptance library (2026-12-17, macOS M5, `fotela search index`, 5 threads): 905 of 905
  photos given their vector in 452 s; the helper's resident memory at most 1.78 GB (the model's
  files mapped included); fotela's own up to 2.9 GB while the 206 DNGs were developed (macOS's
  malloc cache, [DNG](dng.md)), about 100 MB otherwise.
- A real run (2026-12-17, macOS, Chrome at 1440 and 375 px): the real `serve` and helper with no
  pack installed; Download and use asked first, was answered 202, reached GitHub through the
  system's store, and the card said the 404 and offered the button again; nothing was left in the
  models folder.
- The release `search-eg2-1` was published on 2026-12-17, as a pre-release, with the pack's five
  files, its licence and notice. `fotela-search download` from it into an empty folder: 65 s for
  1.8 GB, the helper at 20 MB resident, installed as `eg2-6fdcc303`. Then the real `serve` with no
  pack, Download and use in Chrome: the progress shown, the card "In use" and "Search is ready"
  without a reload, and a search answered. That run found the page no longer reading once the
  download ended, before the check that follows: the answers now carry `checking` while the worker
  checks search or is about to (`SearchDesk::checking`, set before the request to check is taken),
  and the page reads again while it is there. Not tested: a download through `serve` to a remote
  helper (the front's relay is tested on its own), Windows, or
  the built Docker image (a bare Debian container was).
- The release `search-eg2q8-1` was published on 2026-12-26, as a pre-release. `fotela-search download`
  of `eg2q8` into an empty folder: 36 s for 0.94 GB. Then the real `serve` on `eg2`, with no model chosen:
  it downloaded `eg2q8` by itself, answered every search over all 30 photos meanwhile, and moved over.
- On an Intel i5-13600T (2026-12-26): a photo takes 0.92 s with six threads, 1.16 s with three and
  2.0 s with one, under either pack; the helper holds 0.75 GB with `eg2q8` and 1.8 GB with `eg2`.
- `crates/fotela-core/tests/search.rs` and `fotela-media`'s unit tests: the real helper and pack
  with `FOTELA_SEARCH_DIR`, `FOTELA_SEARCH_MODELS` and `FOTELA_TEST_SEARCH=works`; without them
  they print NOT TESTED.

The page: the search field and its panel, and Administration → Search ([web page](web-page.md), §32.9b).

