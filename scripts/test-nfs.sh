#!/bin/bash
# Run fotela's NFS tests on a real NFS mount, made on this machine.
#
#   scripts/test-nfs.sh [arguments for the test binary, e.g. a test name]
#
# OpenSpec `lockless-filesystems` task 8.1. Linux, as root, with the kernel's
# NFS server running (Debian: apt install nfs-kernel-server). It exports a
# new temporary folder to localhost over NFSv4 (a `sync` export, so that a
# flush means the data is on the server's disk), mounts it twice with
# `hard,vers=4.1,actimeo=1` (the second with `nosharecache`, so with caches
# of its own: a stand-in for a second computer), runs
# `cargo test -p fotela --test integration nfs::` with FOTELA_TEST_NFS=works, and then
# unmounts, unexports and removes everything it made, whatever happened.
#
# Both mounts are in one kernel, so they share one NFS client identity: this
# is not two computers. What it does test is fotela on a real NFS mount:
# `statfs` says NFS, `auto` picks the lease, the probe runs against the
# server, and lease records are read through the NFS client's caches.
#
# It changes nothing else: no line in /etc/exports, no service started or
# stopped. Set CARGO_TARGET_DIR to build somewhere other than ./target.
#
# Exit code: that of the tests; 2 for usage, a missing tool, or a server that
# is not running.
set -eu

[ "$(uname -s)" = Linux ] || { echo "$0 needs Linux (found $(uname -s))" >&2; exit 2; }
[ "$(id -u)" = 0 ] || { echo "$0 needs root (to export and mount)" >&2; exit 2; }
for tool in exportfs mount.nfs4 umount cargo; do
  command -v "$tool" >/dev/null 2>&1 || { echo "missing tool: $tool" >&2; exit 2; }
done
threads=$(cat /proc/fs/nfsd/threads 2>/dev/null || echo 0)
if [ "${threads:-0}" -eq 0 ]; then
  echo "the kernel NFS server is not running (systemctl start nfs-server)" >&2
  exit 2
fi

cd "$(dirname "$0")/.."

# Not /tmp: it can be a tmpfs, which an NFS export handles differently.
BASE=$(mktemp -d /var/tmp/fotela-nfs.XXXXXX)
EXPORT=$BASE/export
A=$BASE/a
B=$BASE/b
mkdir -p "$EXPORT" "$A" "$B"
# fsid: an export of a folder needs one of its own; random, so that it does
# not collide with the server's real exports.
FSID=$(( (RANDOM << 15 | RANDOM) + 1000 ))
exported=0

cleanup() {
  set +e
  for m in "$B" "$A"; do
    mountpoint -q "$m" && umount "$m"
  done
  [ "$exported" = 1 ] && exportfs -u "localhost:$EXPORT"
  rm -rf "$BASE"
}
trap cleanup EXIT

exportfs -o "rw,sync,no_subtree_check,no_root_squash,insecure,fsid=$FSID" "localhost:$EXPORT"
exported=1
mount -t nfs4 -o hard,vers=4.1,actimeo=1 "localhost:$EXPORT" "$A"
mount -t nfs4 -o hard,vers=4.1,actimeo=1,nosharecache "localhost:$EXPORT" "$B"
echo "exported $EXPORT; mounted at $A and (nosharecache) $B:"
findmnt -n -o TARGET,FSTYPE,OPTIONS "$A"
findmnt -n -o TARGET,FSTYPE,OPTIONS "$B"

set +e
FOTELA_TEST_NFS=works FOTELA_TEST_NFS_DIR="$A" FOTELA_TEST_NFS_DIR_B="$B" \
  cargo test -p fotela --test integration nfs:: -- "$@"
status=$?
set -e
exit "$status"
