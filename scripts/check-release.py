#!/usr/bin/env python3
"""Check a release archive as a person would get it.

    python3 -I scripts/check-release.py <archive.tar.gz> <version>

Unpacks the archive into an empty folder, then with only what is inside it:
the version is the one named; a new data directory takes a JPEG, a HEIC, a
DNG and a video; `serve` says that every helper is the included one and
serves a thumbnail of each of the four; the face helper passes its check with
SFace; EdgeFace is not in the archive; verify --full passes. A Linux archive
holds the photo worker, which makes the thumbnails of another data directory's
photos over TLS and offers SFace; the others do not. Decoders found
on PATH do not count: each must be "(included)". Exits 1 with the reason on
the first thing that is wrong.
"""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
SAMPLES = {
    "exif.jpg": ROOT / "crates/fotela-media/tests/fixtures/exif.jpg",
    "exif.heic": ROOT / "crates/fotela-media/tests/fixtures/exif.heic",
    "quarters.dng": ROOT / "crates/fotela-media/assets/quarters.dng",
    "clip.mov": ROOT / "crates/fotela-media/tests/fixtures/clip.mov",
}
# What serve says at start, each naming the program that came with fotela.
INCLUDED = [
    "HEIC photos are decoded by heif-dec",
    "DNG photos are developed by fotela-raw",
    "Video thumbnails are made by ffmpeg",
    "Backups are made by restic",
]


def fail(why):
    print(f"check-release: {why}", file=sys.stderr)
    sys.exit(1)


def run(exe, *args, env):
    done = subprocess.run([str(exe), *args], env=env, capture_output=True, text=True, timeout=300)
    if done.returncode != 0:
        fail(f"fotela {' '.join(args)} exited {done.returncode}:\n{done.stdout}{done.stderr}")
    return done.stdout


def faces_work(exe, env):
    """Fail unless the face helper beside `exe` passes its check with SFace."""
    status = json.loads(run(exe, "--json", "faces", "status", "--library", "family", env=env))
    if status.get("model") != "sface" or not status.get("version"):
        fail(f"{exe}: the face helper does not work as shipped: {status}")
    print(f"faces: {status['model']} {status['version']}")


def worker_works(folder, env, source, work):
    """Fail unless `serve` gets thumbnails from the `fotela-worker` beside it."""
    exe, program = folder / "fotela", folder / "fotela-worker"
    own, data, token_file = work / "worker", work / "data-2", work / "token"
    env = {**env, "FOTELA_DATA": str(data)}
    run(exe, "init", str(data), env=env)
    run(exe, "library", "create", "family", env=env)
    run(exe, "import", str(source), "--library", "family", env=env)
    code = run(program, "household", "add", "check", "--data", str(own), env=env).split()[-1].split(".")
    if len(code) != 3 or code[0] != "fw1":
        fail("fotela-worker household add printed no pairing code")
    worker = subprocess.Popen([str(program), "serve", "--listen", "127.0.0.1:0", "--data", str(own)],
                              env=env, stdout=subprocess.PIPE, text=True)
    try:
        said = worker.stdout.readline()
        if "listening on " not in said:
            fail(f"fotela-worker serve did not start: {said!r}")
        token_file.write_text(code[1])
        with open(data / "config.toml", "a") as config:
            config.write(f'\n[[workers]]\naddress = "{said.split()[-1]}"\n'
                         f'fingerprint = "{code[2]}"\ntoken_file = "{token_file}"\n')
        server, log, _, _ = start(exe, env, work / "workers.log")
        try:
            # Both sizes of the three photos, asked for by nobody. A video's are made here.
            deadline = time.monotonic() + 120
            while True:
                made = [f for f in (data / "derived").rglob("*") if f.is_file() and "/thumb" in str(f)]
                if len(made) >= 6:
                    break
                if time.monotonic() > deadline:
                    log.seek(0)
                    fail(f"the photo worker made {len(made)} of 6 thumbnails:\n{log.read()}")
                time.sleep(0.5)
            log.seek(0)
            offers = [l for l in log.read().splitlines() if " takes photos: " in l]
            if not offers or "sface-" not in offers[0]:
                fail(f"the photo worker does not offer SFace: {offers}")
            print(offers[0])
        finally:
            stop(server, log)
    finally:
        worker.terminate()
        worker.wait(timeout=30)


def get(url):
    try:
        with urllib.request.urlopen(url, timeout=60) as reply:
            return reply.status, reply.headers.get("content-type"), reply.read()
    except urllib.error.HTTPError as e:
        return e.code, e.headers.get("content-type"), e.read()


def start(exe, env, log_path):
    """Start `serve` on a free port; fail unless it says every helper is the included one."""
    log = open(log_path, "w+")
    server = subprocess.Popen([str(exe), "serve", "--listen", "127.0.0.1:0"],
                              env=env, stdout=log, stderr=subprocess.STDOUT, text=True)
    url, deadline = None, time.monotonic() + 60
    while url is None and time.monotonic() < deadline:
        if server.poll() is not None:
            break
        log.seek(0)
        for line in log.read().splitlines():
            if line.startswith("serving at "):
                url = line.split()[2]
        time.sleep(0.2)
    log.seek(0)
    said = log.read()
    print(said.strip())
    try:
        if url is None:
            fail(f"{exe} serve did not start")
        for begin in INCLUDED:
            if not any(l.startswith(begin) and l.endswith("(included)") for l in said.splitlines()):
                fail(f"{exe} serve did not say {begin!r} ... (included)")
    except SystemExit:
        stop(server, log)
        raise
    return server, log, url, said


def stop(server, log):
    server.terminate()
    server.wait(timeout=30)
    log.close()


def main():
    if len(sys.argv) != 3:
        fail("usage: check-release.py <archive.tar.gz> <version>")
    archive, version = pathlib.Path(sys.argv[1]), sys.argv[2]
    work = pathlib.Path(tempfile.mkdtemp(prefix="fotela-release-"))
    try:
        with tarfile.open(archive) as tar:
            try:
                tar.extractall(work, filter="data")
            except TypeError:  # a Python without extraction filters
                tar.extractall(work)
        tops = list(work.iterdir())
        if len(tops) != 1 or not tops[0].is_dir():
            fail(f"the archive must hold one folder, it holds {[t.name for t in tops]}")
        folder = tops[0]
        if folder.name != archive.name.removesuffix(".tar.gz"):
            fail(f"the folder is {folder.name}, the archive {archive.name}")
        for need in ["fotela", "fotela-raw", "README.txt", "licenses/LICENSE",
                     "licenses/fotela-raw-LICENSE-LGPL-2.1",
                     "licenses/fotela-raw-NOTICE", "licenses/rust-crates.txt",
                     "fotela-heif/MANIFEST.txt",
                     "fotela-video/MANIFEST.txt", "fotela-backup/MANIFEST.txt",
                     "fotela-faces", "fotela-search", "fotela-face-models/MANIFEST.txt",
                     "fotela-face-models/face_detection_yunet_2026may.onnx",
                     "fotela-face-models/face_recognition_sface_2021dec.onnx",
                     "fotela-face-models/licenses/LICENSE-YuNet",
                     "fotela-face-models/licenses/LICENSE-SFace"]:
            if not (folder / need).is_file():
                fail(f"{need} is missing")
        # EdgeFace is for personal, non-commercial use only: never in a release.
        for banned in ["fotela-face-models/edgeface_base.onnx",
                       "fotela-face-models/licenses/NOTICE-EdgeFace"]:
            if (folder / banned).exists():
                fail(f"{banned} must not ship in a release")
        exe = folder / "fotela"
        has_worker = "-linux-" in archive.name
        if (folder / "fotela-worker").is_file() != has_worker:
            fail("fotela-worker belongs in the Linux archives, and in no other")

        # Nothing from the build: no FOTELA_* variable, no cargo.
        env = {k: v for k, v in os.environ.items() if not k.startswith(("FOTELA_", "CARGO"))}
        data = work / "data"
        env["FOTELA_DATA"] = str(data)

        said = run(exe, "--version", env=env).strip()
        # The binary carries the crate's version; a rehearsal's name adds to it.
        if said.split()[-1] != version.split("-dev.")[0]:
            fail(f"--version says {said!r}, the release is {version}")

        source = work / "photos"
        source.mkdir()
        for name, path in SAMPLES.items():
            shutil.copy(path, source / name)
        run(exe, "init", str(data), env=env)
        run(exe, "library", "create", "family", env=env)
        print(run(exe, "import", str(source), "--library", "family", env=env).strip())
        faces_work(exe, env)

        server, log, url, said = start(exe, env, work / "serve.log")
        try:
            if "without the web page" in said:
                fail("this build has no web page")
            status, kind, body = get(url + "/")
            if status != 200 or b"<script" not in body:
                fail(f"the page answered {status} {kind}")

            items = []
            for undated in (0, 1):
                page = json.loads(get(f"{url}/api/v1/libraries/family/timeline?limit=100&undated={undated}")[2])
                items += page["items"]
            names = sorted(i["name"] for i in items)
            if names != sorted(SAMPLES):
                fail(f"the timeline holds {names}")
            for item in items:
                status, kind, body = get(f"{url}/t/{item['id']}/256?v={item['version']}")
                if status != 200 or kind != "image/jpeg" or not body.startswith(b"\xff\xd8"):
                    fail(f"no thumbnail for {item['name']}: {status} {kind}")
                print(f"thumbnail of {item['name']}: {len(body)} bytes")
        finally:
            stop(server, log)

        # Linked onto PATH, as install.sh does: the helpers are still found
        # beside the real file (macOS reports the link as the executable).
        linked = work / "bin" / "fotela"
        linked.parent.mkdir()
        linked.symlink_to(exe)
        stop(*start(linked, env, work / "linked.log")[:2])
        faces_work(linked, env)

        run(exe, "verify", "--full", env=env)
        if has_worker:
            worker_works(folder, env, source, work)
        print(f"{archive.name}: works as shipped")
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
