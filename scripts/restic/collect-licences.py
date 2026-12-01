"""Collect the licence texts and notices of everything inside the official restic binaries.

    python3 -I scripts/restic/collect-licences.py <folder with the five release archives> <LICENCES.txt> <table.md>

The modules are read from the build information inside each binary, and their
texts from the module archives at proxy.golang.org, each checked against the
checksum the binary records for it. Run again when the pinned restic changes;
read the table: a new licence is the user's decision.
"""
import base64, bz2, concurrent.futures as cf, hashlib, io, os, re, sys, urllib.request, zipfile

RESTIC, GO = "0.20.0", "go1.27.4"
NAMES = re.compile(r"(?i)(.*/)?(LICEN[CS]E|COPYING|NOTICE|PATENTS|UNLICENSE)([._-][^/]*)?")


def fetch(url):
    return urllib.request.urlopen(url, timeout=120).read()


def modules(folder):
    found = {}
    for name in sorted(os.listdir(folder)):
        raw = open(os.path.join(folder, name), "rb").read()
        if name.endswith(".bz2"):
            binary = bz2.decompress(raw)
        elif name.endswith(".zip"):
            with zipfile.ZipFile(io.BytesIO(raw)) as z:
                binary = z.read([n for n in z.namelist() if n.endswith(".exe")][0])
        else:
            continue
        info = re.search(rb"path\tgithub\.com/restic/restic[^\n]*\n(?:mod\t[^\n]*\n)?((?:(?:dep|=>)\t[^\n]*\n)+)", binary)
        assert info and GO.encode() in binary, name
        for line in info.group(1).decode().splitlines():
            kind, module, version, checksum = line.split("\t")
            assert kind == "dep", f"a replaced module: {line}"
            found.setdefault((module, version, checksum), set()).add(name.split(RESTIC + "_")[1].split(".")[0])
    return found


def escaped(text):
    return re.sub("[A-Z]", lambda c: "!" + c.group().lower(), text)


def h1(archive):
    """The checksum Go records for a module: over the sorted names and hashes of its files."""
    lines = "".join(f"{hashlib.sha256(archive.read(n)).hexdigest()}  {n}\n" for n in sorted(archive.namelist()))
    return "h1:" + base64.b64encode(hashlib.sha256(lines.encode()).digest()).decode()


def texts(key):
    module, version, checksum = key
    z = zipfile.ZipFile(io.BytesIO(fetch(f"https://proxy.golang.org/{escaped(module)}/@v/{escaped(version)}.zip")))
    assert h1(z) == checksum, f"{module} {version}: not the bytes restic was built from"
    out = {}
    for name in sorted(z.namelist()):
        rel = name[len(f"{module}@{version}/"):]
        if NAMES.fullmatch(rel) and not rel.endswith(".go") and "testdata" not in rel:
            out[rel] = z.read(name).decode("utf-8", "replace").replace("\r\n", "\n").strip("\n") + "\n"
    assert any("/" not in r for r in out), f"{module}: no licence"
    return key, out


def kinds(text):
    t, k = " ".join(text.split()), set()
    if "Mozilla Public License" in t:
        return {"MPL-2.0"}
    if re.search("GNU (LESSER|AFFERO|GENERAL)", t, re.I):
        k.add("GPL family")
    if "Apache License" in t:
        k.add("Apache-2.0")
    if "Permission is hereby granted, free of charge" in t:
        k.add("MIT")
    if "Redistribution and use in source and binary forms" in t:
        three = "Neither the name" in t or "endorse or promote" in t
        k.add("BSD-3-Clause" if three else "BSD-2-Clause")
    return k


def main(folder, licences, table):
    mods = modules(folder)
    with cf.ThreadPoolExecutor(8) as pool:
        found = dict(pool.map(texts, mods))
    raw = "https://raw.githubusercontent.com"
    found[("restic", RESTIC, "")] = {"LICENSE": fetch(f"{raw}/restic/restic/v{RESTIC}/LICENSE").decode()}
    found[("the Go standard library and runtime", GO, "")] = {
        "LICENSE": fetch(f"{raw}/golang/go/{GO}/LICENSE").decode(),
        "PATENTS": fetch(f"{raw}/golang/go/{GO}/PATENTS").decode(),
    }
    by_text = {}
    for key in sorted(found):
        for rel, text in found[key].items():
            by_text.setdefault(text, []).append(f"{key[0]} {key[1]} ({rel})")
    with open(licences, "w", encoding="utf-8", newline="\n") as f:
        f.write(f"The licences and notices of what is inside restic {RESTIC}.\n")
        for text, users in sorted(by_text.items(), key=lambda x: x[1]):
            f.write("\n" + "=" * 78 + "\n" + "\n".join(users) + "\n" + "-" * 78 + "\n\n" + text)
    unknown = []
    with open(table, "w", encoding="utf-8", newline="\n") as f:
        f.write("| Module | Version | Licence | Only in |\n| --- | --- | --- | --- |\n")
        for key in sorted(found):
            k = set().union(*(kinds(t) for r, t in found[key].items() if "/" not in r and "NOTICE" not in r.upper()))
            if not k or "GPL family" in k:
                unknown.append(key[0])
            only = sorted(mods.get(key, []))
            f.write(f"| {key[0]} | {key[1]} | {', '.join(sorted(k)) or '?'} | {'' if len(only) in (0, 5) else ', '.join(only)} |\n")
    print(len(mods), "modules; not recognised:", unknown)


main(*sys.argv[1:])
