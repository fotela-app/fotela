#!/bin/sh
# Install fotela for this user and run it in the background, or remove it.
#
#   curl -fsSL https://raw.githubusercontent.com/fotela-app/fotela/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/fotela-app/fotela/main/install.sh | sh -s -- --uninstall
#
# Options (after `sh -s --` when piped):
#
#   --version <v>       install this release instead of the latest one
#   --data <dir>        the data directory (default: $FOTELA_DATA, else ~/fotela-data)
#   --library <slug>    the library made in a new data directory (default: photos);
#                       a slug is permanent, it names the folder the photos go in
#   --origin <url>      let other devices reach fotela by this name (repeatable), e.g.
#                       http://nas.local:8470; fotela then listens on every address
#                       of this computer and needs an account, asked for here
#   --port <n>          the port (default: 8470)
#   --archive <file>    install from a release archive already downloaded
#   --uninstall         stop and remove fotela; the data directory is kept
#
# What it does: downloads the release archive for this computer from GitHub
# and checks it against the release's SHA256SUMS; puts the folder at
# ~/.local/share/fotela and a link at ~/.local/bin/fotela; makes the data
# directory and its first library if there is none; and starts `fotela serve`
# as a service of this user (systemd on Linux, launchd on macOS) at
# http://127.0.0.1:8470. Run it again to upgrade: the options given last time
# are kept. Nothing is installed for other users and nothing needs root.
#
# FOTELA_DOWNLOAD_URL replaces https://github.com/fotela-app/fotela/releases
# (a mirror, or a test).

set -eu

REPO_RELEASES=${FOTELA_DOWNLOAD_URL:-https://github.com/fotela-app/fotela/releases}
LABEL=app.fotela.serve

say() { printf '%s\n' "$*"; }
warn() { printf 'fotela: %s\n' "$*" >&2; }
die() { printf 'fotela: %s\n' "$*" >&2; exit 1; }

# --- where things go --------------------------------------------------------

set_paths() {
  [ -n "${HOME:-}" ] || die "HOME is not set"
  SHARE=${XDG_DATA_HOME:-$HOME/.local/share}
  APP=$SHARE/fotela
  BIN_DIR=$HOME/.local/bin
  LINK=$BIN_DIR/fotela
  CONFIG_DIR=${XDG_CONFIG_HOME:-$HOME/.config}/fotela
  CONFIG=$CONFIG_DIR/install.conf
  case $OS in
    linux) UNIT=${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/fotela.service ;;
    macos)
      PLIST=$HOME/Library/LaunchAgents/$LABEL.plist
      LOG=$HOME/Library/Logs/fotela.log
      ;;
  esac
}

detect_platform() {
  case $(uname -s) in
    Linux) OS=linux ;;
    Darwin) OS=macos ;;
    *) die "fotela has no release for $(uname -s); see https://github.com/fotela-app/fotela" ;;
  esac
  case $OS-$(uname -m) in
    linux-x86_64 | linux-amd64) TARGET=linux-x86_64 ;;
    linux-aarch64 | linux-arm64) TARGET=linux-arm64 ;;
    macos-arm64) TARGET=macos-arm64 ;;
    macos-x86_64)
      # Rosetta reports x86_64 for a translated shell on Apple silicon.
      if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ]; then TARGET=macos-arm64
      else die "fotela has no release for Intel Macs yet"; fi
      ;;
    *) die "fotela has no release for $(uname -s) $(uname -m)" ;;
  esac
  if [ "$OS" = linux ] && ldd --version 2>&1 | grep -qi musl; then
    die "this Linux uses musl (Alpine?); fotela's Linux releases need glibc. The Docker image runs anywhere Docker does."
  fi
}

# --- the previous install's choices ------------------------------------------

load_config() {
  OLD_DATA='' OLD_ORIGINS='' OLD_PORT=''
  [ -f "$CONFIG" ] || return 0
  # Written by write_config: three lines, KEY=value, nothing to evaluate.
  OLD_DATA=$(sed -n 's/^data=//p' "$CONFIG")
  OLD_ORIGINS=$(sed -n 's/^origins=//p' "$CONFIG")
  OLD_PORT=$(sed -n 's/^port=//p' "$CONFIG")
}

write_config() {
  mkdir -p "$CONFIG_DIR"
  printf 'data=%s\norigins=%s\nport=%s\n' "$DATA" "$ORIGINS" "$PORT" >"$CONFIG.part"
  mv "$CONFIG.part" "$CONFIG"
}

# --- downloading ---------------------------------------------------------------

need() { command -v "$1" >/dev/null 2>&1 || die "$1 is needed and was not found"; }

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

latest_version() {
  # GitHub answers /releases/latest with a redirect to /releases/tag/v<version>.
  url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$REPO_RELEASES/latest") ||
    die "cannot reach $REPO_RELEASES"
  case $url in
    */tag/v*) printf '%s\n' "${url##*/tag/v}" ;;
    *) die "there is no fotela release yet; see $REPO_RELEASES" ;;
  esac
}

download() {
  need curl
  [ -n "$VERSION" ] || VERSION=$(latest_version)
  name=fotela-$VERSION-$TARGET.tar.gz
  base=$REPO_RELEASES/download/v$VERSION
  say "Downloading fotela $VERSION for $TARGET"
  curl -fSL --progress-bar -o "$WORK/$name" "$base/$name" ||
    die "no $name in release $VERSION ($base)"
  curl -fsSL -o "$WORK/SHA256SUMS" "$base/SHA256SUMS" || die "release $VERSION has no SHA256SUMS"
  want=$(awk -v n="$name" '$2 == n || $2 == "*" n { print $1 }' "$WORK/SHA256SUMS")
  [ -n "$want" ] || die "SHA256SUMS of release $VERSION does not list $name"
  [ "$(sha256 "$WORK/$name")" = "$want" ] || die "$name does not match SHA256SUMS: not installed"
  ARCHIVE=$WORK/$name
}

unpack() {
  mkdir "$WORK/unpacked"
  tar -xzf "$ARCHIVE" -C "$WORK/unpacked" || die "cannot unpack $ARCHIVE"
  set -- "$WORK"/unpacked/*
  [ $# -eq 1 ] && [ -x "$1/fotela" ] || die "$ARCHIVE is not a fotela release archive"
  NEW=$1
  said=$("$NEW/fotela" --version 2>&1) || die "the fotela in $ARCHIVE does not run on this computer: $said"
  NEW_VERSION=${said##* }
}

# --- the service ------------------------------------------------------------------

has_systemd() {
  # A shell from su or sudo has no XDG_RUNTIME_DIR even when this user's
  # systemd runs.
  if [ -z "${XDG_RUNTIME_DIR:-}" ] && [ -S "/run/user/$(id -u)/bus" ]; then
    XDG_RUNTIME_DIR=/run/user/$(id -u)
    export XDG_RUNTIME_DIR
  fi
  command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1
}

service_stop() {
  case $OS in
    linux) if has_systemd; then systemctl --user stop fotela.service 2>/dev/null || true; fi ;;
    macos) launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true ;;
  esac
  # Until it has let go of the data directory.
  i=0
  while [ $i -lt 20 ] && curl -fs -o /dev/null "http://127.0.0.1:$PORT/" 2>/dev/null; do
    sleep 0.5
    i=$((i + 1))
  done
}

# The words after `fotela serve`, one per line.
serve_args() {
  if [ -z "$ORIGINS" ]; then
    [ "$PORT" = 8470 ] || printf '%s\n' --port "$PORT"
    return 0
  fi
  printf '%s\n' --listen "0.0.0.0:$PORT"
  for o in $ORIGINS; do printf '%s\n' --origin "$o"; done
}

xml() { printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'; }

write_service() {
  case $OS in
    linux)
      mkdir -p "$(dirname "$UNIT")"
      {
        say "# Written by fotela's install.sh; run it again rather than editing this."
        say "[Unit]"
        say "Description=fotela photo library"
        say ""
        say "[Service]"
        say "Environment=\"FOTELA_DATA=$DATA\""
        printf 'ExecStart="%s" serve' "$APP/fotela"
        serve_args | while read -r a; do printf ' "%s"' "$a"; done
        say ""
        say "Restart=on-failure"
        say "RestartSec=5"
        say ""
        say "[Install]"
        say "WantedBy=default.target"
      } >"$UNIT"
      ;;
    macos)
      mkdir -p "$(dirname "$PLIST")" "$(dirname "$LOG")"
      {
        say '<?xml version="1.0" encoding="UTF-8"?>'
        say '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
        say '<!-- Written by fotela'"'"'s install.sh; run it again rather than editing this. -->'
        say '<plist version="1.0"><dict>'
        say "  <key>Label</key><string>$LABEL</string>"
        say '  <key>ProgramArguments</key><array>'
        say "    <string>$(xml "$APP/fotela")</string><string>serve</string>"
        serve_args | while read -r a; do say "    <string>$(xml "$a")</string>"; done
        say '  </array>'
        say "  <key>EnvironmentVariables</key><dict><key>FOTELA_DATA</key><string>$(xml "$DATA")</string></dict>"
        say '  <key>RunAtLoad</key><true/>'
        say '  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>'
        say '  <key>ThrottleInterval</key><integer>5</integer>'
        say "  <key>StandardOutPath</key><string>$(xml "$LOG")</string>"
        say "  <key>StandardErrorPath</key><string>$(xml "$LOG")</string>"
        say '</dict></plist>'
      } >"$PLIST"
      ;;
  esac
}

service_start() {
  case $OS in
    linux)
      systemctl --user daemon-reload
      systemctl --user enable --now fotela.service >/dev/null 2>&1 ||
        die "the service did not start; see: journalctl --user -u fotela"
      # Without lingering, a user's services stop when they log out.
      if [ "$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null)" != yes ] &&
        ! loginctl enable-linger "$(id -un)" 2>/dev/null; then
        warn "fotela stops when you log out; to keep it running, run: sudo loginctl enable-linger $(id -un)"
      fi
      ;;
    macos)
      launchctl bootstrap "gui/$(id -u)" "$PLIST" ||
        die "launchd did not take the service; see $LOG"
      ;;
  esac
}

# A run that stops before the end leaves the service as it was configured
# before, running again.
restart_if_stopped() {
  [ "${STOPPED:-no}" = yes ] || return 0
  case $OS in
    linux) [ -f "$UNIT" ] && systemctl --user start fotela.service 2>/dev/null ;;
    macos) [ -f "$PLIST" ] && launchctl bootstrap "gui/$(id -u)" "$PLIST" 2>/dev/null ;;
  esac
  true
}

wait_until_serving() {
  i=0
  while [ $i -lt 30 ]; do
    if curl -fs -o /dev/null "http://127.0.0.1:$PORT/"; then return 0; fi
    sleep 1
    i=$((i + 1))
  done
  case $OS in
    linux) die "fotela did not answer on port $PORT; see: journalctl --user -u fotela" ;;
    macos) die "fotela did not answer on port $PORT; see $LOG" ;;
  esac
}

# --- the data directory --------------------------------------------------------------

prepare_data() {
  if [ -f "$DATA/instance.json" ]; then return 0; fi
  if [ -d "$DATA" ] && [ -n "$(ls -A "$DATA" 2>/dev/null)" ]; then
    die "$DATA is neither empty nor a fotela data directory; choose another with --data"
  fi
  say "Making the data directory $DATA with the library $LIBRARY"
  FOTELA_DATA=$DATA "$APP/fotela" init "$DATA" >/dev/null
  FOTELA_DATA=$DATA "$APP/fotela" library create "$LIBRARY" >/dev/null
}

has_account() {
  FOTELA_DATA=$DATA "$APP/fotela" account list --json | grep -q '"login"'
}

# Reachable from other devices, serve refuses to start with no account: the
# page's first-account form would be open to the whole network.
first_account() {
  [ -n "$ORIGINS" ] || return 0
  has_account && return 0
  if ! (: </dev/tty) 2>/dev/null; then
    die "other devices can reach fotela only once it has an account, and there is no terminal to ask for one in. Run this from a terminal, or stop fotela, make the account and run this again:
  echo 'a password' | FOTELA_DATA=\"$DATA\" \"$LINK\" account create <login> --admin"
  fi
  say "Other devices will reach fotela, so it needs an administrator account first."
  printf 'Login name: ' >/dev/tty
  read -r login </dev/tty
  stty -echo </dev/tty 2>/dev/null || true
  printf 'Password: ' >/dev/tty
  read -r password </dev/tty
  stty echo </dev/tty 2>/dev/null || true
  printf '\n' >/dev/tty
  printf '%s\n' "$password" | FOTELA_DATA=$DATA "$APP/fotela" account create "$login" --admin >/dev/null ||
    die "the account was not made; run this again to retry"
}

# --- install and uninstall ---------------------------------------------------------

# Only what this script put there is replaced or removed: the folder of a
# release archive (never a data directory), and a link to it.
app_is_ours() {
  [ -f "$APP/fotela" ] && [ -f "$APP/README.txt" ] && [ ! -e "$APP/instance.json" ]
}

link_is_ours() {
  [ -L "$LINK" ] && [ "$(readlink "$LINK")" = "$APP/fotela" ]
}

install() {
  [ "$(id -u)" != 0 ] || die "run this as the person who will own the photos, without sudo"
  need curl
  load_config
  DATA=${DATA:-${OLD_DATA:-${FOTELA_DATA:-$HOME/fotela-data}}}
  case $DATA in /*) ;; *) DATA=$(pwd)/$DATA ;; esac
  case $DATA/ in "$APP"/*) die "the data directory cannot be inside $APP, which an upgrade replaces" ;; esac
  [ "$ORIGINS_GIVEN" = yes ] || ORIGINS=$OLD_ORIGINS
  PORT=${PORT:-${OLD_PORT:-8470}}
  if [ -e "$APP" ] && ! app_is_ours; then
    die "$APP is in the way and is not a fotela this script installed; move it away first"
  fi
  if { [ -e "$LINK" ] || [ -L "$LINK" ]; } && ! link_is_ours; then
    die "$LINK is in the way and is not the link this script makes; move it away first"
  fi
  if [ "$OS" = linux ] && ! has_systemd; then
    die "this Linux has no systemd user session to run fotela in. Use the release archive by hand, or the Docker image."
  fi

  mkdir -p "$SHARE"
  WORK=$(mktemp -d "$SHARE/.fotela-install.XXXXXX")
  trap 'rm -rf "$WORK"; restart_if_stopped' EXIT
  trap 'exit 1' INT TERM
  if [ -n "$ARCHIVE" ]; then
    case $ARCHIVE in /*) ;; *) ARCHIVE=$(pwd)/$ARCHIVE ;; esac
  else
    download
  fi
  unpack

  # The data directory is used by one process at a time: stop the service
  # before the folder is replaced and the data directory is touched.
  service_stop
  STOPPED=yes
  if curl -fs -o /dev/null "http://127.0.0.1:$PORT/" 2>/dev/null; then
    die "another program answers on port $PORT; stop it, or choose another port with --port"
  fi
  rm -rf "$WORK/previous"
  if [ -e "$APP" ]; then mv "$APP" "$WORK/previous"; fi
  mv "$NEW" "$APP"
  mkdir -p "$BIN_DIR"
  ln -sfn "$APP/fotela" "$LINK"

  prepare_data
  first_account
  if has_account; then ACCOUNT=yes; else ACCOUNT=no; fi
  write_config
  write_service
  service_start
  STOPPED=no
  wait_until_serving

  say ""
  say "fotela $NEW_VERSION is running at http://127.0.0.1:$PORT"
  for o in $ORIGINS; do say "  and at $o"; done
  [ "$ACCOUNT" = yes ] || say "Open it to make the first account."
  say "Photos are kept in $DATA. The program is $LINK."
  case :$PATH: in *:"$BIN_DIR":*) ;; *) say "Add $BIN_DIR to your PATH to type fotela." ;; esac
  case $OS in
    linux) say "Commands that change the data directory need it stopped: systemctl --user stop fotela" ;;
    macos) say "Commands that change the data directory need it stopped: launchctl bootout gui/$(id -u)/$LABEL" ;;
  esac
  say "Run this script again to upgrade, or with --uninstall to remove fotela."
}

uninstall() {
  load_config
  PORT=${OLD_PORT:-8470}
  service_stop
  case $OS in
    linux)
      if [ -f "$UNIT" ]; then
        systemctl --user disable fotela.service >/dev/null 2>&1 || true
        rm -f "$UNIT"
        systemctl --user daemon-reload 2>/dev/null || true
      fi
      ;;
    macos) rm -f "$PLIST" "$LOG" ;;
  esac
  if link_is_ours; then rm -f "$LINK"; fi
  if app_is_ours; then rm -rf "$APP"
  elif [ -e "$APP" ]; then warn "$APP was left alone: it is not a fotela this script installed"; fi
  rm -f "$CONFIG"
  rmdir "$CONFIG_DIR" 2>/dev/null || true
  say "fotela is removed."
  if [ -n "$OLD_DATA" ] && [ -d "$OLD_DATA" ]; then
    say "Your photos are still in $OLD_DATA; delete that folder yourself if you no longer want them."
  fi
}

main() {
  VERSION='' DATA='' LIBRARY=photos ORIGINS='' ORIGINS_GIVEN=no PORT='' ARCHIVE='' ACTION=install
  while [ $# -gt 0 ]; do
    case $1 in
      --version) [ $# -ge 2 ] || die "--version needs a value"; VERSION=${2#v}; shift 2 ;;
      --data) [ $# -ge 2 ] || die "--data needs a value"; DATA=$2; shift 2 ;;
      --library) [ $# -ge 2 ] || die "--library needs a value"; LIBRARY=$2; shift 2 ;;
      --origin)
        [ $# -ge 2 ] || die "--origin needs a value"
        case $2 in *[[:space:]]*) die "--origin has a space in it: $2" ;; esac
        ORIGINS=${ORIGINS:+$ORIGINS }$2 ORIGINS_GIVEN=yes; shift 2 ;;
      --port)
        case ${2:-} in '' | *[!0-9]*) die "--port needs a number" ;; esac
        PORT=$2; shift 2 ;;
      --archive) [ $# -ge 2 ] || die "--archive needs a value"; ARCHIVE=$2; shift 2 ;;
      --uninstall) ACTION=uninstall; shift ;;
      -h | --help) sed -n '2,/^$/s/^# \{0,1\}//p' "$0" 2>/dev/null || say "see https://github.com/fotela-app/fotela"; exit 0 ;;
      *) die "unknown option $1 (see --help)" ;;
    esac
  done
  detect_platform
  set_paths
  $ACTION
}

# Last, so that a download cut short runs nothing.
main "$@"
