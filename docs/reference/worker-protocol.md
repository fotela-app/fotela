---
title: Photo worker messages
status: current
last_reviewed: 2026-12-24
applies_to: [crates/fotela-job/]
---

# Photo worker messages

A photo worker makes a photo's thumbnails, faces and search vector on another computer. This page is
what fotela and a worker say to each other, for somebody who writes either in another language. The
same messages as Rust types are the crate `fotela-job`, whose tests hold every line below. The worker
is [`fotela-worker`](../../crates/fotela-worker/README.md); how `serve` uses it is in
[Photo workers](../architecture/workers.md).

fotela connects to the worker and sends it the photo. A worker connects to nothing, and is told
neither where a photo is kept nor what it is called, so it holds no key to a library.

## The connection

- TLS 1.3 only, on a TCP connection fotela opens. The worker has a certificate of its own making.
  fotela compares its SHA-256 with the one in its settings and sends nothing, not even the token, when
  it is another one.
- Every message is one line of JSON ending in a newline, at most 64 KiB, the first at most 4 KiB. Some
  announce `bytes`: exactly that many follow the line, and then the next line.
- `message` says which message it is. A field that is not known is passed over; a message, a
  credential or a kind of result that is not known is refused, and ends the connection.
- One job at a time on a connection. More photos at once take more connections.

## The conversation

fotela begins. The worker reads nothing else before it knows the token, and the encrypted connection
and this line together may take 10 seconds:

```json
{"message":"hello","protocol":1,"credential":{"kind":"token","token":"<32 hexadecimal digits>"}}
```

The worker says what it can do, or an `error`:

```json
{"message":"welcome","protocol":1,"worker":"0.2.0","can":{"types":["image/jpeg"],"max_bytes":1073741824,"thumbnails":3,"pixels":1,"faces":["sface-d7911c85"],"search":[{"id":"eg2","dim":768,"identity":"eg2-1a2b3c4d","previous":[]}]}}
```

| Field of `can` | Meaning |
| --- | --- |
| `types` | The types it can decode, by what works on it and not by what is installed |
| `max_bytes` | The largest original it takes, at most 1 GiB |
| `thumbnails` | The version of the thumbnails it makes (`THUMB_VERSION`) |
| `pixels` | The version of the decoding a vector is made from (`PIXELS`) |
| `faces` | The versions of its face models that passed their check |
| `search` | Its search models: the identity it makes vectors under, and `previous` ones it still can |

Then a job, followed by the original:

```json
{"message":"job","mime":"image/jpeg","orientation":6,"size":[4032,3024],"bytes":3145728,"hash":"<BLAKE3>","want":{"thumbnails":{"version":3,"edges":[256,1440]},"faces":"sface-d7911c85","vector":{"identity":"eg2-1a2b3c4d","pixels":1}}}
```

`orientation` (EXIF, 1 to 8) and `size` (width and height as stored) are left out when they are not
known. `want` has at least one result, each under the version fotela asks for. The worker makes it
under that version or not at all. Neither the file name, the asset, the library, the date nor the
place is in a job; what the original holds inside does reach the worker.

The worker sends each result as soon as it is there, the thumbnails first and in the order asked for,
or says that there will be none, and then that the job is done:

```json
{"message":"made","result":{"kind":"thumbnail","edge":256,"version":3},"bytes":14210}
{"message":"made","result":{"kind":"vector","identity":"eg2-1a2b3c4d","pixels":1},"bytes":3072}
{"message":"not_made","what":{"kind":"faces"},"code":"failed"}
{"message":"done"}
```

`"leave":true` in `done` means that the connection ends now because another household waits; fotela
connects again for the next photo. A household keeps a place that another waits for at most 60
seconds, and never loses it in the middle of a job.

An `error` stands in place of `welcome`, or of what is left of a job, and ends the connection. With
`busy` it says in how many seconds to ask again:

```json
{"message":"error","code":"busy","seconds":10}
```

## The results

| `kind` | Its bytes |
| --- | --- |
| `thumbnail` | A JPEG, upright, its longer edge at most `edge`. `"provisional":true` when the worker's decoder could not hand over the colour profile: it may be shown and is not kept |
| `faces` | The entry fotela keeps, as [faces](../architecture/faces.md) describes it (`ffc1`): it holds the orientation, and the photo's faces with their vectors. A photo without faces has one too |
| `vector` | `dim` little-endian 32-bit floating-point numbers, of unit length |

A result is at most 16 MiB. Each is byte for byte what fotela makes itself from the photo with the same
decoders and models. fotela checks every one before it keeps it, and keeps none that it did not ask
for, or that is under another version.

## The codes

| Code | Meaning | The same photo again |
| --- | --- | --- |
| `busy` | Every place is taken | After `seconds` |
| `refused` | The token is not known, or the message is not one the worker takes | No: something is set up wrong |
| `protocol` | The worker does not speak that version | No: one of the two has to be upgraded |
| `unsupported` | It cannot read this type (an `error`, said before the photo is received), or has no such version or model (`not_made`) | Not to this worker |
| `undecodable` | No picture can be made of the photo | No |
| `too_large` | The original is larger than the worker takes | Not to this worker |
| `wrong_hash` | The bytes that came are not those announced | Yes |
| `failed` | Anything else, and any code the reader does not know: a decoder that was ended or took too long, a full disk | Yes, a few times: a photo can be what ends a decoder |

A code comes without more words, because what a decoder says of a file can quote the file.

## Versions

`protocol` is raised only when an older reader would misunderstand a message; a new field alone does
not raise it. fotela says the highest version it speaks, and the worker answers with the one they go on
in, which is not higher, or with `protocol` when it speaks none so old.
