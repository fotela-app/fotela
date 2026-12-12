#!/usr/bin/env python3
"""Write latest.json, which an installed Fotela.app reads to find an update.

    python3 -I scripts/mac-update-manifest.py <version> <Fotela.app.tar.gz> <tauri.conf.json> <latest.json>

The archive's signature is <archive>.sig, as `cargo tauri build` leaves it.
It is refused when another key made it than the one whose public half is in
tauri.conf.json, or when it was made for another version: Tauri only warns
about the first, and every installed app would refuse the update.
"""

import base64, json, pathlib, sys

RELEASES = "https://github.com/fotela-app/fotela/releases/download"


def minisign(text):
    """The lines of a minisign file that Tauri wrapped in base64."""
    return base64.b64decode(text, validate=True).decode().splitlines()


def key_id(line):
    """Two bytes name the algorithm; the next eight name the key."""
    return base64.b64decode(line, validate=True)[2:10]


version, archive, config, out = sys.argv[1:]
public = json.loads(pathlib.Path(config).read_text())["plugins"]["updater"]["pubkey"]
if not public:
    sys.exit(f"{config} has no updater pubkey: no installed app could check this update")
signature = pathlib.Path(archive + ".sig").read_text().strip()
_, signed, comment, _ = minisign(signature)
if key_id(signed) != key_id(minisign(public)[1]):
    sys.exit(f"{archive}.sig was made with another key than the pubkey in {config}")
if f"version:{version}" not in comment.removeprefix("trusted comment: ").split("\t"):
    sys.exit(f"{archive}.sig was not made for version {version}: {comment}")

name = pathlib.Path(archive).name
manifest = {
    "version": version,
    "platforms": {"darwin-aarch64": {"signature": signature, "url": f"{RELEASES}/v{version}/{name}"}},
}
pathlib.Path(out).write_text(json.dumps(manifest, indent=2) + "\n")
