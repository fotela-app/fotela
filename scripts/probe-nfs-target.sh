#!/bin/bash
# Measure what a shared (NFS) filesystem really does when two clients use it.
#
#   scripts/probe-nfs-target.sh <dir-on-the-mount> a|b [--rounds N]
#
# fotela's lease design (design section 29, OpenSpec change
# `lockless-filesystems`) relies on two things being atomic across clients:
# creating a file with O_CREAT|O_EXCL ("create_new"), and renaming a file over
# an existing one, as seen by a reader on the other client. This script
# measures both, and also whether an exclusive flock is shared between the
# clients, what file and directory fsync return, and whether the mount is FUSE.
#
# Run it at the same time on two Linux machines that mount the same export:
# role `a` on one, role `b` on the other, both naming the same directory on the
# mount (it must exist). Start the two within two minutes of each other. Role a
# prints the summary and saves it as fotela-probe/summary.txt; role b prints
# only that it is done. --rounds (default 2000) is taken from role a.
#
# It writes only inside <dir>/fotela-probe/. At the end it removes its scratch
# files and keeps results.a, results.b and summary.txt. A check that did not
# run or could not decide is reported as inconclusive or error, never as good.
#
# Exit code (role a): 0 every answer measured and safe, 1 something measured
# as unsafe, 3 something inconclusive or an error, 2 usage, a missing tool or
# the other client did not show up. Role b exits 0 when it finished.
#
# Needs: bash, flock, findmnt (util-linux), stat, python3 (standard library).
# Linux only.
set -eu

usage() { echo "usage: $0 <dir-on-the-mount> a|b [--rounds N]" >&2; exit 2; }

[ "$(uname -s)" = Linux ] || { echo "$0 needs Linux (found $(uname -s))" >&2; exit 2; }
for tool in flock findmnt stat python3; do
  command -v "$tool" >/dev/null 2>&1 || { echo "missing tool: $tool" >&2; exit 2; }
done

[ $# -ge 2 ] || usage
DIR=$1
ROLE=$2
shift 2
ROUNDS=2000
if [ $# -gt 0 ]; then
  [ $# -eq 2 ] && [ "$1" = --rounds ] || usage
  ROUNDS=$2
fi
case $ROLE in
  a) OTHER=b ;;
  b) OTHER=a ;;
  *) usage ;;
esac
case $ROUNDS in
  '' | *[!0-9]* | 0) echo "--rounds needs a positive number" >&2; exit 2 ;;
esac
[ -d "$DIR" ] || { echo "not a directory: $DIR" >&2; exit 2; }
DIR=$(cd "$DIR" && pwd)
P=$DIR/fotela-probe
R=$P/results.$ROLE
MEET_LIMIT=120

# meet <name>: say we reached it, wait until the other client has too.
meet() {
  : > "$P/$ROLE.$1"
  local deadline=$((SECONDS + MEET_LIMIT))
  while [ ! -e "$P/$OTHER.$1" ]; do
    if [ "$SECONDS" -ge "$deadline" ]; then
      echo "the other client (role $OTHER) did not reach $1" >&2
      exit 2
    fi
    sleep 0.2
  done
}

# get <file> <key>: the value of key=value in a results file.
get() { grep "^$2=" "$1" 2>/dev/null | head -n 1 | cut -d= -f2- || true; }

note() { echo "$1=$2" >> "$R"; }

# --- start: the two runs find each other -----------------------------------

START_TS=$(date +%s)
mkdir -p "$P"
if [ "$ROLE" = a ]; then
  # leftovers of an earlier run must not satisfy a meeting
  find "$P" -mindepth 1 ! -name 'results.*' -delete
  : > "$R"
  echo "$ROUNDS" > "$P/a.rounds"
else
  : > "$R"
  # a.start must come from this run: a started at most MEET_LIMIT before us
  # (a clears the directory when it starts, so an old one disappears)
  deadline=$((SECONDS + MEET_LIMIT))
  while :; do
    if [ -e "$P/a.start" ] && [ -e "$P/a.rounds" ]; then
      mt=$(stat -c %Y "$P/a.start" 2>/dev/null || echo 0)
      [ "$mt" -ge $((START_TS - MEET_LIMIT - 5)) ] && break
    fi
    if [ "$SECONDS" -ge "$deadline" ]; then
      echo "the other client (role a) did not reach start" >&2
      exit 2
    fi
    sleep 0.2
  done
  ROUNDS=$(cat "$P/a.rounds")
fi
meet start
echo "role $ROLE: rounds $ROUNDS, directory $P" >&2

# --- 1. mount ---------------------------------------------------------------

FS_TYPE=$(findmnt -n -o FSTYPE -T "$DIR" 2>/dev/null | head -n 1 || true)
FS_OPTS=$(findmnt -n -o OPTIONS -T "$DIR" 2>/dev/null | head -n 1 || true)
STAT_TYPE=$(stat -f -c %T "$DIR" 2>/dev/null || true)
note mount_type "${FS_TYPE:-unknown}"
note stat_type "${STAT_TYPE:-unknown}"
case "$FS_TYPE $STAT_TYPE" in *fuse*) FUSE=yes ;; *) FUSE=no ;; esac
case "$FS_TYPE" in nfs | nfs4) NFS=yes ;; *) NFS=no ;; esac
note fuse "$FUSE"
note nfs "$NFS"
if [ "$NFS" = no ]; then
  echo "warning: $DIR is not on NFS (type ${FS_TYPE:-unknown}); the answers say nothing about NFS" >&2
fi
KEPT=
IFS=, read -r -a OPT_LIST <<< "$FS_OPTS"
for o in "${OPT_LIST[@]}"; do
  case $o in hard | soft | actimeo=* | vers=*) KEPT=${KEPT:+$KEPT,}$o ;; esac
done
note options "${KEPT:-none of hard, soft, actimeo, vers listed}"

# --- 2. flock ---------------------------------------------------------------

meet flock
FLOCK_PID=
if [ "$ROLE" = a ]; then
  flock -x "$P/lockfile" sh -c ": > '$P/a.lockheld'; sleep 15" 2> "$P/a.lockerr" &
  FLOCK_PID=$!
  held=0
  for _ in $(seq 1 100); do
    if [ -e "$P/a.lockheld" ]; then held=1; break; fi
    sleep 0.1
  done
  if [ "$held" = 0 ]; then
    : > "$P/a.lockfailed"
    kill "$FLOCK_PID" 2>/dev/null || true
  fi
fi
meet flock-held
if [ "$ROLE" = b ]; then
  if [ -e "$P/a.lockfailed" ]; then
    note flock "error: client a could not take the lock, nothing was tested"
  else
    rc=0
    err=$(flock -xn "$P/lockfile" true 2>&1) || rc=$?
    case $rc in
      1) note flock refused ;;
      0) note flock granted ;;
      *) note flock "error: exit $rc $err" ;;
    esac
  fi
fi
meet flock-done
if [ -n "$FLOCK_PID" ]; then
  kill "$FLOCK_PID" 2>/dev/null || true
  wait "$FLOCK_PID" 2>/dev/null || true
fi

# --- 3. create_new race -----------------------------------------------------

# Both loops must run at the same moment, or one client wins every round and
# nothing is raced: a names a start instant 3 s ahead and both wait for it on
# their own clocks (NTP keeps two machines far closer than that).
#
# Starting together is not enough. If both simply ran through the names, the
# client with the shorter round trip to the server would pull ahead in the
# first round and win every later one, so nothing would be raced after round
# 1 (measured 2026-11-29: 2.0 ms against 13.8 ms per create, a won 2000 of
# 2000). So each round has its own start instant, STEP apart, and each client
# adds its own random delay of up to JITTER to it, so that which request
# reaches the server first changes from round to round. STEP must exceed
# JITTER plus the slower client's create; a round that starts late is counted.
if [ "$ROLE" = a ]; then
  python3 -c 'import time; print("%.3f" % (time.time() + 3))' > "$P/a.go.tmp"
  mv "$P/a.go.tmp" "$P/a.go"
fi
meet race
GO=$(cat "$P/a.go")
if python3 -c '
import os, random, sys, time
p, role, n, go = sys.argv[1], sys.argv[2], int(sys.argv[3]), float(sys.argv[4])
STEP, JITTER = 0.05, 0.02
late = time.time() - go
if late > 0.5:
    sys.stderr.write("started %.1f s after the agreed instant (clock skew?)\n" % late)
won = []
overran = 0
for i in range(1, n + 1):
    at = go + (i - 1) * STEP + random.uniform(0, JITTER)
    now = time.time()
    if now > at:
        overran += 1
    else:
        time.sleep(max(0.0, at - now - 0.002))
        while time.time() < at:
            pass
    try:
        fd = os.open("%s/race.%d" % (p, i), os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o644)
    except FileExistsError:
        continue
    os.write(fd, role.encode())
    os.close(fd)
    won.append(i)
with open("%s/won.%s" % (p, role), "w") as f:
    f.write("".join("%d\n" % i for i in won))
with open("%s/overran.%s" % (p, role), "w") as f:
    f.write("%d\n" % overran)
' "$P" "$ROLE" "$ROUNDS" "$GO" 2> "$P/$ROLE.raceerr"; then
  note race_status ok
else
  note race_status "error: $(tr '\n' ' ' < "$P/$ROLE.raceerr")"
fi
meet race-done
if [ "$ROLE" = a ]; then
  RACE=$(python3 -c '
import os, sys
p, n = sys.argv[1], int(sys.argv[2])
won = {}
for role in "ab":
    try:
        with open("%s/won.%s" % (p, role)) as f:
            won[role] = set(int(x) for x in f.read().split())
    except OSError as e:
        print("error (no list of wins from client %s: %s)" % (role, e))
        sys.exit(0)
both = neither = 0
for i in range(1, n + 1):
    c = (i in won["a"]) + (i in won["b"])
    if c == 2:
        both += 1
    elif c == 0:
        neither += 1
wa, wb = len(won["a"]), len(won["b"])
late = {}
for role in "ab":
    try:
        with open("%s/overran.%s" % (p, role)) as f:
            late[role] = f.read().strip()
    except OSError:
        late[role] = "?"
tail = "a won %d, b won %d, neither won %d of %d rounds; rounds started late: a %s, b %s" % (
    wa, wb, neither, n, late["a"], late["b"])
if both:
    print("NOT atomic (%d rounds both won; %s)" % (both, tail))
elif wa == 0 or wb == 0:
    print("inconclusive (one side won every round, the starts were too far apart for a race; %s)" % tail)
elif neither:
    print("inconclusive (%d rounds neither client won; %s)" % (neither, tail))
else:
    print("atomic (%s)" % tail)
' "$P" "$ROUNDS" || echo "error (analysis failed)")
  if [ "$(get "$R" race_status)" != ok ] || [ "$(get "$P/results.b" race_status)" != ok ]; then
    RACE="error (a: $(get "$R" race_status), b: $(get "$P/results.b" race_status))"
  fi
fi

# --- 4. rename over ---------------------------------------------------------

meet rename
if [ "$ROLE" = a ]; then
  python3 -c '
import os, sys
p = sys.argv[1]
fd = os.open(p + "/target", os.O_CREAT | os.O_WRONLY | os.O_TRUNC, 0o644)
os.write(fd, b"v0".ljust(4096, b"."))
os.fsync(fd)
os.close(fd)
' "$P" || note rename_status "error: could not write the first target"
fi
meet rename-ready
if [ "$ROLE" = a ]; then
  python3 -c '
import os, sys
p, n = sys.argv[1], int(sys.argv[2])
for i in range(1, n + 1):
    fd = os.open(p + "/tmp.a", os.O_CREAT | os.O_WRONLY | os.O_TRUNC, 0o644)
    os.write(fd, ("v%d" % i).encode().ljust(4096, b"."))
    os.fsync(fd)
    os.close(fd)
    os.rename(p + "/tmp.a", p + "/target")
' "$P" "$ROUNDS" 2> "$P/a.renameerr" || note rename_status "error: writer failed: $(tr '\n' ' ' < "$P/a.renameerr")"
else
  COUNTS=$(python3 -c '
import errno, os, re, sys
p, n = sys.argv[1], 5 * int(sys.argv[2])
pat = re.compile(rb"v(\d+)\.*\Z")
gap = torn = ok = other = changed = 0
errs = {}
for _ in range(n):
    try:
        fd = os.open(p + "/target", os.O_RDONLY)
        try:
            chunks = []
            while True:
                c = os.read(fd, 8192)
                if not c:
                    break
                chunks.append(c)
        finally:
            os.close(fd)
    except FileNotFoundError:
        gap += 1
        continue
    except OSError as e:
        other += 1
        k = errno.errorcode.get(e.errno, str(e.errno))
        errs[k] = errs.get(k, 0) + 1
        continue
    d = b"".join(chunks)
    m = pat.match(d)
    if len(d) != 4096 or not m:
        torn += 1
        continue
    ok += 1
    if m.group(1) != b"0":
        changed += 1
print(gap, torn, ok, other, changed, ",".join("%s x%d" % kv for kv in sorted(errs.items())) or "-")
' "$P" "$ROUNDS" 2> "$P/b.renameerr") || COUNTS=
  if [ -z "$COUNTS" ]; then
    note rename "error: reader failed: $(tr '\n' ' ' < "$P/b.renameerr")"
  else
    read -r GAP TORN OKR OTHERR CHANGED ERRS <<< "$COUNTS"
    note rename_counts "gaps $GAP, torn $TORN, good $OKR, failed $OTHERR ($ERRS), saw a new value in $CHANGED"
    TOTAL=" (reads: gaps $GAP, torn $TORN, good $OKR, failed $OTHERR [$ERRS], new value seen $CHANGED)"
    if [ "$GAP" -gt 0 ] || [ "$TORN" -gt 0 ]; then
      note rename "NOT atomic$TOTAL"
    elif [ "$OTHERR" -gt 0 ]; then
      note rename "inconclusive (some reads failed)$TOTAL"
    elif [ "$CHANGED" -eq 0 ]; then
      note rename "inconclusive: the reader never saw a change$TOTAL"
    else
      note rename "atomic as seen from the other client$TOTAL"
    fi
  fi
fi
meet rename-done

# --- 5. fsync ---------------------------------------------------------------

FSYNC=$(python3 -c '
import errno, os, sys
p, role = sys.argv[1], sys.argv[2]
def name(e):
    return errno.errorcode.get(e.errno, str(e.errno))
try:
    fd = os.open("%s/fsync.%s" % (p, role), os.O_CREAT | os.O_WRONLY, 0o644)
    try:
        os.write(fd, b"x")
        os.fsync(fd)
    finally:
        os.close(fd)
    f = "ok"
except OSError as e:
    f = name(e)
try:
    fd = os.open(p, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)
    d = "ok"
except OSError as e:
    if e.errno in (errno.EINVAL, errno.ENOTSUP, errno.EOPNOTSUPP):
        d = "unsupported (%s)" % name(e)
    else:
        d = "error (%s)" % name(e)
print(f)
print(d)
' "$P" "$ROLE" 2>&1) || FSYNC=$'error (python failed)\nerror (python failed)'
note fsync_file "$(echo "$FSYNC" | sed -n 1p)"
note fsync_dir "$(echo "$FSYNC" | sed -n 2p)"

# --- 6. finish --------------------------------------------------------------

meet end
if [ "$ROLE" = b ]; then
  : > "$P/b.done"
  echo "done; the summary is on the machine running role a"
  exit 0
fi

RB=$P/results.b
MOUNT_A="$(get "$R" mount_type) (FUSE: $(get "$R" fuse)) options: $(get "$R" options)"
MOUNT_LINE=$MOUNT_A
if [ "$(get "$RB" mount_type)" != "$(get "$R" mount_type)" ] || [ "$(get "$RB" options)" != "$(get "$R" options)" ]; then
  MOUNT_LINE="$MOUNT_A  [b: $(get "$RB" mount_type) (FUSE: $(get "$RB" fuse)) options: $(get "$RB" options)]"
fi
FLOCK=$(get "$RB" flock)
[ -n "$FLOCK" ] || FLOCK="error: no answer from client b"
RENAME=$(get "$RB" rename)
[ -n "$RENAME" ] || RENAME="error: no answer from client b"
if [ -n "$(get "$R" rename_status)" ]; then
  RENAME="error (client a: $(get "$R" rename_status))"
fi
FILE_A=$(get "$R" fsync_file); FILE_B=$(get "$RB" fsync_file)
DIR_A=$(get "$R" fsync_dir); DIR_B=$(get "$RB" fsync_dir)

SUMMARY=$(
  echo "mount:       $MOUNT_LINE"
  echo "flock:       $FLOCK"
  echo "create_new:  $RACE"
  echo "rename:      $RENAME"
  echo "fsync file:  a: ${FILE_A:-error (none)}  b: ${FILE_B:-error (none)}"
  echo "fsync dir:   a: ${DIR_A:-error (none)}  b: ${DIR_B:-error (none)}"
)
echo "$SUMMARY" > "$P/summary.txt"
echo "$SUMMARY"
[ "$NFS" = yes ] || echo "warning: the target is not NFS" >&2

# exit code: unsafe wins over undecided
UNSAFE=0
UNDECIDED=0
for v in "$FLOCK" "$RACE" "$RENAME" "$DIR_A" "$DIR_B"; do
  case $v in inconclusive* | error*) UNDECIDED=1 ;; esac
done
for v in "$FILE_A" "$FILE_B"; do
  case $v in ok) ;; '' | error*) UNDECIDED=1 ;; *) UNSAFE=1 ;; esac
done
for v in "$FLOCK" "$RACE" "$RENAME"; do
  case $v in granted* | "NOT atomic"*) UNSAFE=1 ;; esac
done
[ -n "$(get "$RB" mount_type)" ] || UNDECIDED=1
CODE=0
[ "$UNDECIDED" = 0 ] || CODE=3
[ "$UNSAFE" = 0 ] || CODE=1
echo
echo "exit code $CODE: 0 every answer measured and safe; 1 something measured as unsafe (granted, NOT atomic, failed file fsync); 3 something inconclusive or an error; 2 usage, missing tool or the other client did not show up"

# let b see a.end and write b.done before the meeting files go
deadline=$((SECONDS + MEET_LIMIT))
while [ ! -e "$P/b.done" ] && [ "$SECONDS" -lt "$deadline" ]; do sleep 0.2; done
find "$P" -mindepth 1 ! -name 'results.*' ! -name summary.txt -delete
exit "$CODE"
