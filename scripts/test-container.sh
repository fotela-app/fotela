#!/bin/bash
# Try the container image as people start it (docker/fotela-start).
#
#   scripts/test-container.sh <image>
#
# Every container, volume and image it makes is named fotela-try-* and removed at the end. It needs
# docker, curl and jq, and about half a minute. release.yml runs it on the image it has built.
set -euo pipefail

[ $# = 1 ] || { echo "usage: $0 <image>" >&2; exit 2; }
IMAGE=$1
RUN=fotela-try-$$
WORK=$(mktemp -d)
failed=0

clean() {
  docker ps -aq --filter "name=^$RUN" | xargs -r docker rm -fv >/dev/null
  docker volume ls -q --filter "name=^$RUN" | xargs -r docker volume rm >/dev/null
  rm -rf "$WORK"
}
trap clean EXIT

ok() { echo "ok    $1"; }
bad() { echo "BAD   $1"; [ -z "${2:-}" ] || sed 's/^/        /; s/fr1_[0-9A-Za-z_]*/fr1_…/g' <<<"$2"; failed=1; }
# check <what> <text> <pattern>: the text has the pattern
check() { if grep -Eq -- "$3" <<<"$2"; then ok "$1"; else bad "$1" "$2"; fi; }
# is <what> <got> <wanted> [text to show when it is not]
is() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1: got \"$2\", not \"$3\"" "${4:-}"; fi; }
# lacks <what> <text> <pattern>
lacks() { if grep -Eq -- "$3" <<<"$2"; then bad "$1" "$2"; else ok "$1"; fi; }

# A volume whose folder belongs to $2, as a folder of the host would. Docker gives an empty volume the
# image's owner on every mount unless told not to.
volume() {
  docker volume create "$RUN-$1" >/dev/null
  docker run --rm --network none -u 0 --mount "$(mount "$1")" --entrypoint chown "$IMAGE" "$2" /data
}
mount() { echo "type=volume,src=$RUN-$1,dst=/data,volume-nocopy"; }
# refused <what> <pattern> <docker run arguments>: it ends by itself with 2 and says so
refused() {
  local what=$1 pattern=$2 said code=0
  shift 2
  said=$(timeout 30 docker run --rm --network none --name "$RUN-refused" "$@" 2>&1) || code=$?
  [ "$code" = 2 ] || { bad "$what: exit code $code, not 2" "$said"; docker rm -fv "$RUN-refused" >/dev/null 2>&1 || true; return; }
  check "$what" "$said" "$pattern"
}
log() { docker logs "$RUN-$1" 2>&1; }
# await <name> <text>: wait until its log has the text
await() {
  for _ in $(seq 60); do
    if grep -q "$2" <<<"$(log "$1")"; then return; fi
    sleep 0.5
  done
  bad "$1: waited for \"$2\"" "$(log "$1")"
}

echo "== a first start as another user, with a folder and an address and nothing else"
volume first 99:100
start() { # <port>
  docker run -d --name "$RUN-first" --user 99:100 --mount "$(mount first)" -p "127.0.0.1:$1:8470" \
    -e "FOTELA_ORIGIN=http://localhost:$1 http://nas.example:8470" "$IMAGE" >/dev/null
}
PORT=$((20000 + $$ % 20000))
URL=http://localhost:$PORT
start "$PORT"
await first '/reset#fr1_'
said=$(log first)
check "the link begins with the first address" "$said" "^ *$URL/reset#fr1_"
check "it says whom to log in as" "$said" "log in as admin"
token=$(grep -o 'fr1_[0-9A-Za-z_]*' <<<"$said" | tail -n 1)
status() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
is "the page answers at the first address" "$(status "$URL/")" 200
is "and at the second" "$(status -H 'Host: nas.example:8470' "$URL/")" 200
is "and at no other" "$(status -H 'Host: other.example:8470' "$URL/")" 403

echo "== started again before there is a password"
docker restart --timeout 30 "$RUN-first" >/dev/null
for _ in $(seq 60); do [ "$(log first | grep -c '/reset#fr1_')" -lt 2 ] || break; sleep 0.5; done
again=$(log first | grep -o 'fr1_[0-9A-Za-z_]*' | tail -n 1)
is "a new link is made" "$([ "$again" = "$token" ] && echo the same || echo new)" new
own=(-H "Origin: $URL" -H 'X-Fotela-Request: 1' -H 'Content-Type: application/json')
reset() { status "${own[@]}" -d "$(jq -n --arg t "$1" '{token: $t, password: "a long enough password"}')" "$URL/api/reset"; }
is "the old one does not work" "$(reset "$token")" 404
is "the new one sets the password" "$(reset "$again")" 204
device=$(curl -s -H 'Content-Type: application/json' -d '{"login":"admin","password":"a long enough password","name":"try"}' "$URL/api/v1/devices" | jq -r '.token // empty')
libraries=$(curl -s -H "Authorization: Bearer $device" "$URL/api/v1/libraries")
check "the administrator logs in and sees the library" "$libraries" '"photos"'

echo "== started again with a password"
before=$(log first | wc -l)
docker stop --timeout 30 "$RUN-first" >/dev/null
is "stopping it does not take a kill" "$([ "$(docker inspect "$RUN-first" --format '{{.State.ExitCode}}')" = 137 ] && echo killed || echo stopped)" stopped
docker start "$RUN-first" >/dev/null
for _ in $(seq 60); do
  said=$(log first | tail -n "+$((before + 1))")
  if grep -q '^serving at ' <<<"$said"; then break; fi
  sleep 0.5
done
# The link would come about a second after that.
sleep 4
said=$(log first | tail -n "+$((before + 1))")
check "it serves" "$said" '^serving at '
lacks "no link is printed" "$said" 'fr1_'
is "the phone is still logged in" "$(status -H "Authorization: Bearer $device" "$URL/api/v1/libraries")" 200
is "config.toml was written once" "$(docker exec "$RUN-first" grep -c '^\[operator\]' /data/config.toml)" 1

echo "== made anew, as an update of the image does: only /data is still there"
docker stop --timeout 30 "$RUN-first" >/dev/null
docker rm --volumes "$RUN-first" >/dev/null
start "$PORT"
await first '^serving at '
is "it serves, and the phone is still logged in" "$(status -H "Authorization: Bearer $device" "$URL/api/v1/libraries")" 200 "$(log first)"
docker rm -f --volumes "$RUN-first" >/dev/null
docker run -d --name "$RUN-first" --network none --user 99:100 --mount "$(mount first)" "$IMAGE" serve >/dev/null
await first '^serving at '
check "and so does \"fotela serve\"" "$(log first)" '^serving at '
docker rm -f --volumes "$RUN-first" >/dev/null

echo "== with arguments it is fotela"
code=0
said=$(docker run --rm --network none --user 99:100 --mount "$(mount first)" "$IMAGE" --json verify --full) || code=$?
is "a command's exit code is its own" "$code" 0 "$said"
is "and its output" "$(jq -r type <<<"$said" 2>&1)" object "$said"
code=0
docker run --rm --network none "$IMAGE" no-such-command >/dev/null 2>&1 || code=$?
is "a wrong one's too" "$code" 2

echo "== a first start that was cut off"
volume cut 1000:1000
docker run --rm --network none --mount "$(mount cut)" "$IMAGE" init /data >/dev/null
docker run -d --name "$RUN-cut" --network none --mount "$(mount cut)" -e FOTELA_ADMIN=anna "$IMAGE" >/dev/null
await cut '/reset#fr1_'
said=$(log cut)
check "the next one finishes it, with the login name it was given" "$said" 'log in as anna'
check "without FOTELA_ORIGIN the address is localhost" "$said" 'http://localhost:8470/reset#fr1_'

echo "== an encrypted data directory"
volume sealed 1000:1000
printf 'a long enough passphrase\na long enough passphrase\n' |
  docker run -i --rm --network none --shm-size 1g --mount "$(mount sealed)" "$IMAGE" init --encrypted /data >/dev/null 2>&1 ||
  bad "init --encrypted"
code=0
said=$(printf 'a long enough passphrase\n' | timeout 60 docker run -i --rm --network none --shm-size 1g --name "$RUN-sealed" \
  --mount "$(mount sealed)" "$IMAGE" 2>&1) || code=$?
check "no account is made in it, and fotela says so" "$said" 'there is no account yet'

echo "== what is refused, and nothing made"
refused "no folder" 'no folder is given for /data' "$IMAGE"
refused "a folder in memory" 'is in memory' --user 99:100 --tmpfs /data:uid=99,gid=100 "$IMAGE"
volume empty 1000:1000
refused "an empty address" 'FOTELA_ORIGIN is empty' --mount "$(mount empty)" -e FOTELA_ORIGIN= "$IMAGE"
left=$(docker run --rm --network none --mount "$(mount empty)" --entrypoint ls "$IMAGE" -A /data)
is "the folder is still empty" "$left" ""
docker run --rm --network none --mount "$(mount empty)" --entrypoint touch "$IMAGE" /data/letter.txt
refused "a folder with something else in it" 'is not empty' --mount "$(mount empty)" "$IMAGE"
left=$(docker run --rm --network none --mount "$(mount empty)" --entrypoint ls "$IMAGE" -A /data)
is "nothing was added to it" "$left" letter.txt

[ "$failed" = 0 ] || { echo "the image does not start as it should" >&2; exit 1; }
