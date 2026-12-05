#!/usr/bin/env python3
"""Faces found by `fotela serve` while a client keeps asking: one run.

    python3 -I scripts/faces-under-load.py --bin <fotela> --template <data dir> --work <folder> \
        --faces-dir <folder of fotela-faces> [--poll 50] [--thumbs 300] [--faces on|off] [--cap 60] [--trace]

Copies the template, a data directory with a library `family` and no account
(a clone on macOS), into --work, starts `serve` on it, sets up an administrator,
then asks GET .../faces every --poll ms and, with --thumbs, a thumbnail not made
yet (/t/{id}/256, each asset once) every --thumbs ms, at a fixed rate, each from
a connection of its own. With --faces on, faces are turned on first. It stops
when an answer says every photo was looked at (so that time is known to --poll)
or --cap seconds after, and prints one JSON line: when finding ended, the last
progress, failed answers, and the median, 90th percentile and longest answer of
each route while finding ran and after. Measured with it: docs/architecture/faces.md.
"""

import argparse
import http.client
import json
import os
import shutil
import socket
import statistics
import subprocess
import sys
import threading
import time

TUNING = "durable=0,password_memory_kib=64,password_passes=1"


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
    s.close()
    return port


class Api:
    def __init__(self, port, cookie=None):
        self.port = port
        self.host = f"127.0.0.1:{port}"
        self.cookie = cookie
        self.conn = http.client.HTTPConnection("127.0.0.1", port, timeout=30)

    def send(self, method, path, body=None):
        headers = {"Host": self.host}
        if self.cookie:
            headers["Cookie"] = self.cookie
        if method != "GET":
            headers.update({"Origin": f"http://{self.host}", "X-Fotela-Request": "1", "Content-Type": "application/json"})
        data = json.dumps(body).encode() if body is not None else None
        for attempt in range(2):
            try:
                self.conn.request(method, path, body=data, headers=headers)
                r = self.conn.getresponse()
                payload = r.read()
                return r.status, r.getheader("Set-Cookie"), payload
            except (http.client.HTTPException, ConnectionError, OSError):
                self.conn.close()
                self.conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=30)
                if attempt:
                    raise


def stats(samples):
    if not samples:
        return None
    ms = sorted(s * 1000 for s in samples)
    return {
        "n": len(ms),
        "median": round(statistics.median(ms), 2),
        "p90": round(ms[int(0.9 * (len(ms) - 1))], 2),
        "max": round(ms[-1], 2),
    }


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--bin", required=True)
    a.add_argument("--template", required=True)
    a.add_argument("--work", required=True)
    a.add_argument("--faces-dir", required=True)
    a.add_argument("--poll", type=int, default=50)
    a.add_argument("--thumbs", type=int, default=0)
    a.add_argument("--faces", choices=["on", "off"], default="on")
    a.add_argument("--cap", type=float, default=60, help="seconds after turning faces on (or not) to stop at")
    a.add_argument("--tail", type=float, default=0, help="seconds to keep asking after done")
    a.add_argument("--label", default="")
    a.add_argument("--trace", action="store_true", help="print when the count of photos looked at changed")
    o = a.parse_args()

    data = os.path.join(o.work, f"data-{os.getpid()}-{time.time_ns()}")
    if sys.platform == "darwin":
        subprocess.run(["cp", "-cR", o.template, data], check=True)
    else:
        shutil.copytree(o.template, data)
    port = free_port()
    env = dict(os.environ, FOTELA_DATA=data, FOTELA_DEBUG_TUNING=TUNING, FOTELA_FACES_DIR=o.faces_dir)
    log = open(data + ".log", "w")
    server = subprocess.Popen([o.bin, "serve", "--port", str(port)], env=env, stdout=log, stderr=log)
    try:
        started = time.monotonic()
        while True:
            try:
                Api(port).send("GET", "/favicon.ico")
                break
            except OSError:
                if time.monotonic() - started > 30:
                    raise SystemExit("serve did not answer")
                time.sleep(0.05)
        admin = Api(port)
        status, cookie, body = admin.send("POST", "/api/setup", {"login": "anna", "name": "Anna", "password": "anna-password-1"})
        assert status in (200, 201), (status, body)
        cookie = cookie.split(";")[0]
        admin.cookie = cookie
        ids = []
        for undated in (0, 1):
            after = ""
            while True:
                status, _, body = admin.send("GET", f"/api/v1/libraries/family/timeline?undated={undated}&limit=200{after}")
                assert status == 200, (status, body)
                page = json.loads(body)
                ids += [item["id"] for item in page["items"]]
                if not page["more"]:
                    break
                after = f"&after={page['next']}"
        # The helper's check runs once the server answers: let it end.
        time.sleep(3)

        stop = threading.Event()
        polls = []  # (start, seconds, status, progress)
        thumbs = []  # (start, seconds, status)

        def poller():
            api = Api(port, cookie)
            k = 0
            t0 = time.monotonic()
            while not stop.is_set():
                due = t0 + k * o.poll / 1000
                k += 1
                now = time.monotonic()
                if due > now:
                    time.sleep(due - now)
                s = time.monotonic()
                status, _, body = api.send("GET", "/api/v1/libraries/family/faces")
                took = time.monotonic() - s
                progress = json.loads(body).get("progress") if status == 200 else None
                polls.append((s, took, status, progress))

        def thumber():
            api = Api(port, cookie)
            k = 0
            t0 = time.monotonic()
            while not stop.is_set() and k < len(ids):
                due = t0 + k * o.thumbs / 1000
                now = time.monotonic()
                if due > now:
                    time.sleep(due - now)
                s = time.monotonic()
                status, _, _ = api.send("GET", f"/t/{ids[k]}/256")
                k += 1
                thumbs.append((s, time.monotonic() - s, status))

        threads = [threading.Thread(target=poller, daemon=True)]
        if o.thumbs:
            threads.append(threading.Thread(target=thumber, daemon=True))
        if o.faces == "on":
            status, _, body = admin.send("POST", "/api/admin/libraries/family/faces", {"enabled": True})
            assert status == 200, (status, body)
        enabled = time.monotonic()
        for t in threads:
            t.start()
        done_at = None
        while time.monotonic() - enabled < o.cap:
            time.sleep(0.01)
            last = polls[-1][3] if polls else None
            if done_at is None and last and last["total"] and last["done"] == last["total"] and not last["running"]:
                done_at = polls[-1][0] + polls[-1][1] - enabled
                if o.tail == 0:
                    break
            if done_at is not None and time.monotonic() - enabled > done_at + o.tail:
                break
        stop.set()
        for t in threads:
            t.join(timeout=35)
        last = next((p[3] for p in reversed(polls) if p[3]), None)
        end = done_at if done_at is not None else o.cap
        during = lambda rows: [r for r in rows if r[0] - enabled < end]
        after = lambda rows: [r for r in rows if r[0] - enabled > end]
        out = {
            "label": o.label,
            "bin": os.path.basename(o.bin),
            "poll_ms": o.poll,
            "thumbs_ms": o.thumbs,
            "faces": o.faces,
            "done_at_s": None if done_at is None else round(done_at, 2),
            "progress": last,
            "errors": sum(1 for p in polls if p[2] != 200),
            "thumb_statuses": {str(c): sum(1 for t in thumbs if t[2] == c) for c in sorted({t[2] for t in thumbs})},
            "faces_route": {"during": stats([p[1] for p in during(polls)]), "after": stats([p[1] for p in after(polls)])},
            "thumbs_route": {"during": stats([t[1] for t in during(thumbs)]), "after": stats([t[1] for t in after(thumbs)])},
        }
        if o.trace:
            seen = None
            for start, _, _, progress in polls:
                if progress and progress["done"] != seen:
                    seen = progress["done"]
                    print(f"{start - enabled:7.2f} s  {seen}", file=sys.stderr)
        print(json.dumps(out), flush=True)
    finally:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
        log.close()
        shutil.rmtree(data, ignore_errors=True)


if __name__ == "__main__":
    main()
