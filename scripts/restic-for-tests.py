"""A restic whose repositories open fast, for the tests (scripts/restic-for-tests.sh).

restic turns the password into a key on every run and makes that take half a second on purpose; a
backup test runs it ten to thirty times and stores a few kilobytes. `setup` puts a `restic` in a
folder that is the real one, except that `init` writes a repository whose key costs nothing.
Everything after that is the real restic reading the real format.
"""

import base64
import datetime
import hashlib
import json
import os
import pathlib
import subprocess
import sys
import tempfile

from cryptography.hazmat.primitives.ciphers import Cipher, algorithms, modes
from cryptography.hazmat.primitives.poly1305 import Poly1305

COST = {"N": 2, "r": 1, "p": 1}
FOLDERS = ["data", "index", "keys", "locks", "snapshots"]


def b64(data):
    return base64.b64encode(data).decode()


def seal(key, plain):
    """restic's own form: nonce, AES-256-CTR, Poly1305-AES. `key` is encrypt (32), k (16), r (16)."""
    nonce = os.urandom(16)
    cipher = Cipher(algorithms.AES(key[:32]), modes.CTR(nonce)).encryptor()
    text = cipher.update(plain) + cipher.finalize()
    # The nonce as one enciphered block: what counter mode makes of zeros when it begins there.
    pad = Cipher(algorithms.AES(key[32:48]), modes.CTR(nonce)).encryptor().update(bytes(16))
    return nonce + text + Poly1305.generate_tag(key[48:64] + pad, text)


def init(repo, password, polynomial):
    for folder in FOLDERS + [f"data/{n:02x}" for n in range(256)]:
        (repo / folder).mkdir(mode=0o700, parents=True, exist_ok=True)
    master, salt = os.urandom(64), os.urandom(64)
    config = {"version": 2, "id": os.urandom(32).hex(), "chunker_polynomial": polynomial}
    secret = {"mac": {"k": b64(master[32:48]), "r": b64(master[48:])}, "encrypt": b64(master[:32])}
    user = hashlib.scrypt(password, salt=salt, n=COST["N"], r=COST["r"], p=COST["p"], dklen=64)
    key = {
        "created": datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "username": "tests",
        "hostname": "tests",
        "kdf": "scrypt",
        **COST,
        "salt": b64(salt),
        "data": b64(seal(user, json.dumps(secret).encode())),
    }
    text = json.dumps(key).encode()
    for path, content in [
        (repo / "keys" / hashlib.sha256(text).hexdigest(), text),
        (repo / "config", seal(master, json.dumps(config).encode())),
    ]:
        path.write_bytes(content)
        path.chmod(0o400)
    print(json.dumps({"message_type": "initialized", "id": config["id"], "repository": str(repo)}))


def setup(real, out):
    """`out`/restic, made with the real one's own chunker polynomial and tried with it."""
    out.mkdir(parents=True, exist_ok=True)
    (out / "restic.real").unlink(missing_ok=True)
    (out / "restic.real").symlink_to(real.resolve(strict=True))

    def run(program, repo, *args, password="a password"):
        args = [program, "--no-cache", "-r", repo, *args]
        if password is None:
            args.insert(1, "--insecure-no-password")
        env = {} if password is None else {"RESTIC_PASSWORD": password}
        return subprocess.run(args, env=env, check=True, stdout=subprocess.PIPE).stdout

    with tempfile.TemporaryDirectory() as tmp:
        run(real, f"{tmp}/slow", "init")
        polynomial = json.loads(run(real, f"{tmp}/slow", "cat", "config"))["chunker_polynomial"]
        wrapper = out / "restic"
        wrapper.write_text(
            "#!/bin/sh\n"
            "# Made by scripts/restic-for-tests.sh.\n"
            f"here='{out.resolve()}'\n"
            'for last; do :; done\n'
            'if [ "$last" = init ]; then\n'
            f"  exec '{sys.executable}' '{pathlib.Path(__file__).resolve()}' init {polynomial} \"$here/restic.real\" \"$@\"\n"
            "fi\n"
            'exec "$here/restic.real" "$@"\n'
        )
        wrapper.chmod(0o755)
        for repo, password in [(f"{tmp}/with", "a password"), (f"{tmp}/without", None)]:
            run(wrapper, repo, "init", password=password)
            run(real, repo, "backup", __file__, password=password)
            run(real, repo, "check", "--read-data", password=password)
    print(wrapper)


def main(what, *args):
    if what == "setup":
        return setup(pathlib.Path(args[0]), pathlib.Path(args[1]))
    polynomial, real, *asked = args
    repo = next((b for a, b in zip(asked, asked[1:]) if a in ("-r", "--repo")), None)
    # What it would refuse, or was asked in another way, is the real one's to answer.
    if repo is None or (pathlib.Path(repo) / "config").exists():
        os.execv(real, [real, *asked])
    password = "" if "--insecure-no-password" in asked else os.environ.get("RESTIC_PASSWORD", "")
    init(pathlib.Path(repo), password.encode(), polynomial)


main(*sys.argv[1:])
