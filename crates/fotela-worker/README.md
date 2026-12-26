# fotela-worker

Makes the thumbnails, faces and search vectors of photos for fotela on another computer. One worker
can serve several households; a household is one fotela. How fotela is told of a worker and what it
sends is in [Photo workers](../../docs/architecture/workers.md).

fotela connects to the worker and sends each photo; the worker connects to nothing. What they say is
in [Photo worker messages](../../docs/reference/worker-protocol.md).

## Running it

```sh
fotela-worker household add <name> --data <folder>     # prints that household's pairing code, once
fotela-worker serve --listen <address> --data <folder> [--models <folder>] [--places <n>] [--each <n>]
fotela-worker household list --data <folder>
fotela-worker household remove <name> --data <folder>  # ends its connections at once, a photo's too
```

- `--data` holds the worker's key and certificate, the list of households (each name with the SHA-256
  of its token, never the token) and `scratch/`. One worker uses a folder at a time.
  Keep a copy of `key.der` and `certificate.der`: when one is lost or cannot be read the worker does not
  start, because with another certificate every household has to pair again.
- `--models` is the folder of a search pack that `fotela-search install` or `download` put there.
  Without it the worker makes no search vectors.
- `--places` is how many photos are worked on at once (1), and `--each` how many of them may be one
  household's (all).
- `fotela-raw`, `fotela-faces` with its models, `fotela-search` and `heif-dec` are looked for as fotela
  does: beside the program, or in `FOTELA_RAW_DIR`, `FOTELA_FACES_DIR`, `FOTELA_SEARCH_DIR` and
  `FOTELA_HEIF_DIR`. Each is tried at the start, and what does not work is not offered. A changed model
  or decoder needs a new start.

## Who can see the photos

Whoever runs the worker's computer can: a photo is there in readable form while it is worked on.

**One household at a time in a container is the wall between households.** Run `--places 1`, one
container for each worker, its file system read-only but for `--data`, no network of its own to the
outside, and `scratch/` in memory. With more places, two households' photos are decoded side by side as
the same user, which is only for households who trust each other.

What the program itself does:

- **Each connection's photos are decoded in a process of their own** (`src/session.rs`), started at the
  first photo: with none of the front's environment but where the decoders are, and an empty folder for
  every temporary file. The front itself decodes nothing. It passes on only results that were asked for.
- **The photo is checked against its hash** before any decoder reads it, and removed after its job.
- **At the end of a connection everything it started is ended and its folder removed before anybody else
  gets the place.** On Linux that includes a process that made itself independent of its parent. If
  something cannot be ended or removed, the worker stops.
- **When the front is killed**, its sessions and their decoders end within a fraction of a second, and
  the next start removes their folders before it takes a connection.
- **It writes one line for each job**: a random number, the household's name, what was asked for, the
  bytes, the time and how it ended. Never a file name, a date, a hash of the photo, or a decoder's words.
- **No core files**, for the worker and the decoders.

What it does not do:

- A photo made to take over a decoder runs as the worker's user. It can read and change `--data`: the key,
  the list of households. It cannot learn a token from it, but it could add itself as a household or
  act as this worker. The container bounds this; run the worker as a user who can do nothing else.
- On macOS a decoder's process that made itself independent is not found, and on Windows only the
  session's own process is ended. The program is built and tested there, and is meant to be run on Linux.
  A front killed on Linux outside a container leaves such a process too.
- Where the computer hands crashed programs to a collector (`core_pattern` with a pipe), the worker's own
  memory is kept from it, but not a decoder's.
- The memory a photo was in is not wiped.

## Turns

A household that finds every place taken is told in how many seconds to ask again, and is remembered for
25 seconds. While somebody waits, a household that has had its place for 60 seconds gives it up after the
photo it is at, and does not get it back before those who waited (`src/places.rs`). So a household
with ten new photos waits about a minute at most behind each one with thousands.

A household whose connection was lost with nothing said, as when its computer lost power, gets that place
back once it has been unused for 15 seconds.

A job may take 10 minutes, the sending of its results with it. A connection that sends nothing for 30 seconds in the middle of a message, or
asks for nothing for 5 minutes, is ended. At most 256 connections are open, 128 of them, and 32 from one
address, before they have said a token.
