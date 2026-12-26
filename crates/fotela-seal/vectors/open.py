#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["cryptography==51.0.1"]
# ///
"""The encrypted format a second time, without a line of fotela's Rust.

    uv run crates/fotela-seal/vectors/open.py        (or python3, with the package `cryptography`)

Opens every vector in vectors.json and makes every one again.

    uv run crates/fotela-seal/vectors/open.py <data directory> [<new folder>]

Opens every file of an encrypted data directory, with the passphrase or the
recovery code as the first line of the standard input, and writes what they
hold into the new folder, at the same paths. It only reads the data directory.
A file that does not open is named and passed over. With --check-names it also
compares each original with its name, about a second for a megabyte.

Written from docs/reference/encrypted-format.md alone. ChaCha20-Poly1305 and
Argon2id are OpenSSL's; BLAKE3 and HChaCha20 are here, and are checked against
their authors' own vectors first.
"""

import hashlib
import json
import pathlib
import re
import struct
import sys

from cryptography.exceptions import InvalidTag
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.argon2 import Argon2id

CHUNK, TAG, HEADER, MAX_TEXT = 1 << 20, 16, 64, 1 << 24
MASK = 0xFFFFFFFF


# --- BLAKE3

IV = (0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19)
PERMUTATION = (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)
CHUNK_START, CHUNK_END, PARENT, ROOT, KEYED_HASH, DERIVE_CONTEXT, DERIVE_MATERIAL = 1, 2, 4, 8, 16, 32, 64


def blake3_block(chaining, words, counter, length, flags):
    s = [*chaining, *IV[:4], counter & MASK, counter >> 32, length, flags]

    def mix(a, b, c, d, x, y):
        for word, first, second in ((x, 16, 12), (y, 8, 7)):
            s[a] = (s[a] + s[b] + word) & MASK
            s[d] = right(s[d] ^ s[a], first)
            s[c] = (s[c] + s[d]) & MASK
            s[b] = right(s[b] ^ s[c], second)

    def right(v, n):
        return (v >> n | v << (32 - n)) & MASK

    for _ in range(7):
        for i in range(4):
            mix(i, 4 + i, 8 + i, 12 + i, words[2 * i], words[2 * i + 1])
        for i in range(4):
            mix(i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4, words[8 + 2 * i], words[9 + 2 * i])
        words = [words[p] for p in PERMUTATION]
    return [s[i] ^ s[i + 8] for i in range(8)]


def blake3(data, key=IV, mode=0):
    return struct.pack("<8I", *blake3_tree(data, 0, key, mode, ROOT))


def blake3_tree(data, counter, key, mode, root):
    if len(data) > 1024:
        # The left half is the largest power of two of chunks that leaves something for the right.
        left = 1024 << ((len(data) - 1) // 1024).bit_length() - 1
        words = (*blake3_tree(data[:left], counter, key, mode, 0),
                 *blake3_tree(data[left:], counter + left // 1024, key, mode, 0))
        return blake3_block(key, words, 0, 64, mode | PARENT | root)
    blocks = [data[i:i + 64] for i in range(0, len(data), 64)] or [b""]
    chaining = key
    for i, block in enumerate(blocks):
        flags = mode | (CHUNK_START if i == 0 else 0) | (CHUNK_END | root if i == len(blocks) - 1 else 0)
        words = struct.unpack("<16I", block.ljust(64, b"\0"))
        chaining = blake3_block(chaining, words, counter, len(block), flags)
    return chaining


def keyed_hash(key, data):
    return blake3(data, struct.unpack("<8I", key), KEYED_HASH)


def derive_key(context, material):
    context_key = blake3(context.encode(), mode=DERIVE_CONTEXT)
    return blake3(material, struct.unpack("<8I", context_key), DERIVE_MATERIAL)


# --- XChaCha20-Poly1305: HChaCha20 over OpenSSL's ChaCha20-Poly1305

def hchacha20(key, nonce):
    s = [*struct.unpack("<4I", b"expand 32-byte k"), *struct.unpack("<8I", key), *struct.unpack("<4I", nonce)]

    def quarter(a, b, c, d):
        for first, second in ((16, 12), (8, 7)):
            s[a] = (s[a] + s[b]) & MASK
            s[d] = left(s[d] ^ s[a], first)
            s[c] = (s[c] + s[d]) & MASK
            s[b] = left(s[b] ^ s[c], second)

    def left(v, n):
        return (v << n | v >> (32 - n)) & MASK

    for _ in range(10):
        for i in range(4):
            quarter(i, 4 + i, 8 + i, 12 + i)
        for i in range(4):
            quarter(i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4)
    return struct.pack("<8I", *s[:4], *s[12:])


def xchacha(key, nonce):
    return ChaCha20Poly1305(hchacha20(key, nonce[:16])), bytes(4) + nonce[16:]


def xopen(key, nonce, sealed, aad):
    aead, short = xchacha(key, nonce)
    return aead.decrypt(short, sealed, aad)


def xseal(key, nonce, text, aad):
    aead, short = xchacha(key, nonce)
    return nonce + aead.encrypt(short, text, aad)


# --- The format

CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"


def ulid_bytes(text):
    value = 0
    for c in text:
        value = value << 5 | CROCKFORD.index(c)
    return value.to_bytes(16, "big")


class Damaged(Exception):
    pass


def file_key(key, salt, kind, name):
    return derive_key("fotela v1 file key", key + salt + blake3(bytes([kind]) + name.encode()))


def header_check(key, header):
    return derive_key("fotela v1 header check", key + header[:48])[:16]


def read_header(file, key, library, kind, form, name):
    """The header, the file's key and the nonce prefix."""
    header = file[:HEADER]
    if len(header) < HEADER or header[:6] != b"FOTELA" or header[6] != 0:
        raise Damaged("not a sealed file of version 0")
    if (header[7], header[8:24], header[24]) != (kind, library, form):
        raise Damaged("another kind, library or form")
    key = file_key(key, header[25:41], kind, name)
    if header_check(key, header) != header[48:]:
        raise Damaged("another key or name")
    return header, key, header[41:48]


def container_nonce(prefix, number, last):
    return prefix + number.to_bytes(4, "big") + bytes([last])


def open_container(file, key, library, kind, name):
    header, key, prefix = read_header(file, key, library, kind, 20, name)
    aead = ChaCha20Poly1305(key)
    chunks = [file[i:i + CHUNK + TAG] for i in range(HEADER, len(file), CHUNK + TAG)]
    if not chunks or (len(chunks) > 1 and len(chunks[-1]) <= TAG):
        raise Damaged("no such length")
    return b"".join(aead.decrypt(container_nonce(prefix, i, i == len(chunks) - 1), chunk, header)
                    for i, chunk in enumerate(chunks))


def seal_container(plain, key, library, kind, name, salt, prefix):
    header = b"FOTELA" + bytes([0, kind]) + library + bytes([20]) + salt + prefix
    key = file_key(key, salt, kind, name)
    header += header_check(key, header)
    aead = ChaCha20Poly1305(key)
    chunks = [plain[i:i + CHUNK] for i in range(0, len(plain), CHUNK)] or [b""]
    return header + b"".join(aead.encrypt(container_nonce(prefix, i, i == len(chunks) - 1), chunk, header)
                             for i, chunk in enumerate(chunks))


def open_records(file, key, library, kind, name):
    """Each record's text and nonce, and what the file ends in: "end", "torn" or "damaged"."""
    header, key, prefix = read_header(file, key, library, kind, 0, name)
    if prefix != bytes(7):
        raise Damaged("a file of records has no nonce prefix")
    at, found = HEADER, []
    while at < len(file):
        length, rest = file[at:at + 4], file[at:]
        if len(rest) < 8:
            return found, "torn"
        if rest[4:8] != blake3(length)[:4]:
            return found, "damaged" if any(rest) else "torn"
        end = at + 32 + int.from_bytes(length, "big")
        if not TAG <= end - at - 32 <= MAX_TEXT + TAG:
            return found, "damaged"
        if end > len(file):
            return found, "torn"
        nonce = file[at + 8:at + 32]
        try:
            text = xopen(key, nonce, file[at + 32:end], header + len(found).to_bytes(8, "big"))
        except InvalidTag:
            return found, "torn" if end == len(file) else "damaged"
        found.append((text, nonce))
        at = end
    return found, "end"


def seal_record(text, number, nonce, key, header):
    length = (len(text) + TAG).to_bytes(4, "big")
    return length + blake3(length)[:4] + xseal(key, nonce, text, header + number.to_bytes(8, "big"))


def typed(line):
    """A code that fotela made, however it was typed, or a person's own words."""
    code = re.sub("[- ]", "", line).upper().replace("O", "0").replace("I", "1").replace("L", "1")
    return code if re.fullmatch(f"[0-7][{CROCKFORD}]{{25}}", code) else line


def open_entry(key, entry, role):
    return xopen(key, bytes.fromhex(entry["nonce"]), bytes.fromhex(entry["sealed"]), b"fotela v1 keyring" + role)


def open_master(entry, line, role):
    assert entry["kdf"] == "argon2id"
    under = Argon2id(salt=bytes.fromhex(entry["salt"]), length=32, iterations=entry["t"], lanes=entry["p"],
                     memory_cost=entry["m_kib"]).derive(typed(line).encode())
    return open_entry(under, entry, role)


# --- The checks

BLAKE3_LONG = (
    (1025, "d00278ae47eb27b34faecf67b4fe263f82d5412916c1ffd97c8cb7fb814b8444"),
    (2048, "e776b6028c7cd22a4d0ba182a8bf62205d2ef576467e838ed6f2529b85fba24a"),
    (31744, "62b6960e1a44bcc1eb1a611a8d6235b6b4b78f32e7abc4fb4c6cdcce94895c47"),
)

def content(length):
    return bytes((i ^ i >> 8 ^ i >> 16) & 255 for i in range(length))


def same(got, want, what):
    if got != want:
        sys.exit(f"{what}: not the same")


def refused(what, call, *args):
    try:
        call(*args)
    except (InvalidTag, Damaged):
        return
    sys.exit(f"{what}: opened, and should not have")


def check_primitives():
    # BLAKE3's test_vectors.json, input byte i = i % 251.
    pattern = bytes(i % 251 for i in range(31744))
    word, context = b"whats the Elvish word for friend", "BLAKE3 2019-12-27 16:29:52 test vectors context"
    for length, plain, keyed, derived in (
        (0, "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262",
         "92b2b75604ed3c761f9d6f62392c8a9227ad0ea3f09573e783f1498a4ed60d26",
         "2cc39783c223154fea8dfb7c1b1660f2ac2dcbd1c1de8277b0b0dd39b7e50d7d"),
        (1, "2d3adedff11b61f14c886e35afa036736dcd87a74d27b5c1510225d0f592e213",
         "6d7878dfff2f485635d39013278ae14f1454b8c0a3a2d34bc1ab38228a80c95b",
         "b3e2e340a117a499c6cf2398a19ee0d29cca2bb7404c73063382693bf66cb06c"),
        (1024, "42214739f095a406f3fc83deb889744ac00df831c10daa55189b5d121c855af7",
         "75c46f6f3d9eb4f55ecaaee480db732e6c2105546f1e675003687c31719c7ba4",
         "7356cd7720d5b66b6d0697eb3177d9f8d73a4a5c5e968896eb6a689684302706"),
    ):
        same(blake3(pattern[:length]).hex(), plain, "BLAKE3")
        same(keyed_hash(word, pattern[:length]).hex(), keyed, "BLAKE3, keyed")
        same(derive_key(context, pattern[:length]).hex(), derived, "BLAKE3, derive_key")
    for length, plain in BLAKE3_LONG:
        same(blake3(pattern[:length]).hex(), plain, f"BLAKE3 of {length} bytes")
    # draft-irtf-cfrg-xchacha-03, sections 2.2.1 and A.3.1.
    same(hchacha20(bytes(range(32)), bytes.fromhex("000000090000004a0000000031415927")).hex(),
         "82413b4227b27bfed30e42508a877d73a0f9e4d58a74a853c12ec41326d3ecdc", "HChaCha20")
    text = (b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, "
            b"sunscreen would be it.")
    sealed = xseal(bytes(range(0x80, 0xA0)), bytes(range(0x40, 0x58)), text, bytes.fromhex("50515253c0c1c2c3c4c5c6c7"))
    same(sealed[-TAG:].hex(), "c0875924c1c7987947deafd8780acf49", "XChaCha20-Poly1305")


# --- A whole data directory

PLAIN = {"instance.json", "config.toml"}
KINDS = {"original": 1, "sidecar": 2, "derived": 3, "document": 4, "segment": 5, "upload": 6, "vectors": 7}


def what_lies_at(path):
    """The library (None for the system key), the kind and the name of the file at this path (A.1, A.7)."""
    top, *rest = path.split("/")
    if top == "originals" and len(rest) == 3:
        return rest[0], "upload" if rest[1] == ".staging" else "original", rest[2]
    if top == "meta" and rest[0] != "system":
        library, name = path.split("/", 2)[1:]
        if name.startswith("assets/"):
            return library, "sidecar", rest[-1]
        return (library, "segment", rest[-1]) if name.startswith("journal/") else (library, "document", name)
    if top == "derived":
        library, kind, *name = rest
        return (library, "vectors", f"{kind}/{name[0]}") if kind.startswith("vectors-") else (library, "derived", f"{kind}/{name[-1]}")
    return None, "document", path


def open_library_folder(root, out, line, check):
    ring = json.loads((root / "keys/keyring").read_text())
    try:
        master = open_master(ring["passphrase"], line, b"/passphrase")
    except InvalidTag:
        master = open_master(ring["recovery"], line, b"/recovery")
    keys = {None: (open_entry(master, ring["system"], b"/system"), bytes(16))}
    for entry in ring["libraries"]:
        library = entry["library_id"]
        keys[library] = open_entry(master, entry, b"/library/" + library.encode()), ulid_bytes(library)

    counts, originals, journals, bad = {}, [], {}, []
    for file in sorted(f for f in root.rglob("*") if f.is_file()):
        path = file.relative_to(root).as_posix()
        if path in PLAIN or path == "keys/keyring" or path.startswith(("db/index.db", "db/models/", ".fotela-lock/")) \
                and path != "db/models/settings.json":
            continue
        data = file.read_bytes()
        try:
            library, kind, name = what_lies_at(path)
            key, whose = keys[library]
            place = key, whose, KINDS[kind], name
            if data[24:25] == bytes([20]):
                text = open_container(data, *place)
            else:
                found, end = open_records(data, *place)
                if end != "end":
                    print(f"{path}: it ends in a record that is {end}", file=sys.stderr)
                joint = b"\n" if kind == "segment" else b""
                text = b"".join(record + joint for record, _ in found)
        except (InvalidTag, Damaged, KeyError, IndexError):
            # What a crash or damage left. The rest is still worth having.
            bad.append(path)
            print(f"{path}: does not open", file=sys.stderr)
            continue
        counts[kind] = counts.get(kind, 0) + 1
        if kind == "segment":
            journals.setdefault(library, []).extend(json.loads(record) for record in text.splitlines()[1:])
        if kind == "original" and check:
            originals.append((library, name, blake3(text)))
        if out:
            to = out / path
            to.parent.mkdir(parents=True, exist_ok=True)
            to.write_bytes(text)

    # An original's name says what it holds, and how often that was purged before.
    for library, name, content in originals:
        purges = [r for r in journals.get(library, []) if r.get("op") == "asset.purge" and content.hex() in json.dumps(r)]
        naming = derive_key("fotela v1 blob name", keys[library][0])
        if name not in (keyed_hash(naming, content + n.to_bytes(4, "big")).hex() for n in range(len(purges) + 1)):
            bad.append(name)
            print(f"{name}: is not the name of what it holds", file=sys.stderr)
    print("opened: " + ", ".join(f"{n} {kind}" for kind, n in sorted(counts.items())))
    if bad:
        sys.exit(f"{len(bad)} files are not right")


def main():
    check_primitives()
    if len(sys.argv) > 1:
        args = [a for a in sys.argv[1:] if a != "--check-names"]
        root, *out = map(pathlib.Path, args)
        if out:
            out[0].mkdir()
        open_library_folder(root, out[0] if out else None, sys.stdin.readline().rstrip("\r\n"),
                            "--check-names" in sys.argv)
        return
    v = json.loads(pathlib.Path(__file__).with_name("vectors.json").read_text())
    same(v["version"], 0, "the version")
    library = ulid_bytes(v["library_id"])
    keys = {"library": (bytes.fromhex(v["library_key"]), library), "system": (bytes.fromhex(v["system_key"]), bytes(16))}
    dek, sk = keys["library"][0], keys["system"][0]

    same(derive_key("fotela v1 index db", sk).hex(), v["database_key"], "the database key")
    for one in v["names"]:
        got = keyed_hash(derive_key("fotela v1 blob name", dek),
                         bytes.fromhex(one["content_hash"]) + one["purged"].to_bytes(4, "big"))
        same(got.hex(), one["blob_id"], "a blob_id")
    for one in v["derived_names"]:
        got = keyed_hash(derive_key("fotela v1 derived name", dek),
                         bytes.fromhex(one["content_hash"]) + one["kind"].encode())
        same(got.hex(), one["derived_id"], "a derived_id")
    for one in v["external_sidecar_names"]:
        got = keyed_hash(derive_key("fotela v1 external sidecar name", dek), ulid_bytes(one["asset_id"]))
        same(got.hex(), one["name"], "the name of an external library's sidecar")

    for one in v["containers"]:
        what, plain = f"container {one['kind']} of {one['length']} bytes", content(one["length"])
        key, whose = keys[one["whose"]]
        place = (key, whose, one["kind"], one["name"])
        # The vectors' random bytes are 0, 1, 2, …: the salt, then the prefix.
        file = seal_container(plain, *place, bytes(range(16)), bytes(range(16, 23)))
        same(len(file), one["size"], what)
        same(hashlib.sha256(file).hexdigest(), one["sha256"], what)
        same(file.hex(), one.get("file", file.hex()), what)
        same(open_container(file, *place), plain, what)
        refused(what + ", under another name", open_container, file, *place[:3], one["name"] + "x")
        refused(what + ", its last byte gone", open_container, file[:-1], *place)
        refused(what + ", its header changed", open_container, file[:30] + b"\xff" + file[31:], *place)
        if one["length"] > CHUNK:
            refused(what + ", cut after a chunk", open_container, file[:HEADER + CHUNK + TAG], *place)

    r = v["records"]
    key, whose = keys[r["whose"]]
    file = bytes.fromhex(r["file"])
    found, end = open_records(file, key, whose, r["kind"], r["name"])
    same(end, "end", "the records' end")
    same([text.decode() for text, _ in found], r["texts"], "the records")
    header = file[:HEADER]
    again = b"".join(seal_record(text, i, nonce, file_key(key, header[25:41], r["kind"], r["name"]), header)
                     for i, (text, nonce) in enumerate(found))
    same(header + again, file, "the records, sealed again")
    refused("the records, under another name", open_records, file, key, whose, r["kind"], "seg-000000000001")
    refused("the records, under another key", open_records, file, sk, whose, r["kind"], r["name"])
    for one in v["ends"]:
        got, end = open_records(bytes.fromhex(one["file"]), key, whose, r["kind"], r["name"])
        same((len(got), end), (one["records"], one["end"]), one["what"])

    k = v["keyring"]
    ring = k["file"]
    same(ring["v"], 0, "the keyring's version")
    master = open_master(ring["passphrase"], k["passphrase"], b"/passphrase")
    for code in (k["recovery_code"], k["recovery_code"].lower().replace("-", " ")):
        same(open_master(ring["recovery"], code, b"/recovery"), master, "the recovery code")
    same(master.hex(), k["master_key"], "the master key")
    same(open_entry(master, ring["system"], b"/system").hex(), k["system_key"], "the system key")
    entry = ring["libraries"][0]
    same(open_entry(master, entry, b"/library/" + entry["library_id"].encode()).hex(), k["library_key"], "a library's key")
    refused("a library's key as the system's", open_entry, master, entry, b"/system")
    refused("a wrong passphrase", open_master, ring["passphrase"], k["passphrase"] + "s", b"/passphrase")

    print(f"the second implementation: {len(v['containers'])} containers, {len(found)} records, {len(v['ends'])} ends and a keyring "
          "opened and made again")


if __name__ == "__main__":
    main()
