#!/bin/sh
# Installs rexview from its GitHub releases:
#
#   curl -fsSL https://raw.githubusercontent.com/jong-kyung/rexview/main/install.sh | sh
#
# REXVIEW_VERSION picks a release, such as 0.1.0, instead of the latest one.
# REXVIEW_INSTALL_DIR picks the directory, instead of ~/.local/bin.
# REXVIEW_DOWNLOAD_URL picks where releases come from, for a mirror or a test.
set -eu

repository="https://github.com/jong-kyung/rexview"
directory="${REXVIEW_INSTALL_DIR:-$HOME/.local/bin}"

fail() {
  echo "rexview: $*" >&2
  exit 1
}

case "$(uname -s)" in
  Darwin) system="apple-darwin" ;;
  Linux) system="unknown-linux-musl" ;;
  *) fail "rexview runs on macOS and Linux, not $(uname -s)." ;;
esac
case "$(uname -m)" in
  arm64 | aarch64) machine="aarch64" ;;
  x86_64 | amd64) machine="x86_64" ;;
  *) fail "rexview has no build for $(uname -m)." ;;
esac
asset="rexview-$machine-$system.tar.gz"

if [ -n "${REXVIEW_DOWNLOAD_URL:-}" ]; then
  base="$REXVIEW_DOWNLOAD_URL"
elif [ -n "${REXVIEW_VERSION:-}" ]; then
  base="$repository/releases/download/v${REXVIEW_VERSION#v}"
else
  base="$repository/releases/latest/download"
fi

if command -v sha256sum >/dev/null 2>&1; then
  sha256() { sha256sum "$1" | cut -d ' ' -f 1; }
elif command -v shasum >/dev/null 2>&1; then
  sha256() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
else
  fail "Neither sha256sum nor shasum is installed, so the download can't be checked."
fi

scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

echo "Downloading $base/$asset"
curl -fsSL "$base/$asset" -o "$scratch/$asset" || fail "Could not download $asset."
curl -fsSL "$base/rexview-checksum.txt" -o "$scratch/rexview-checksum.txt" ||
  fail "Could not download the release's checksums."
expected="$(awk -v name="$asset" '$2 == name { print $1 }' "$scratch/rexview-checksum.txt")"
actual="$(sha256 "$scratch/$asset")"
# A pipe hides the hash program's failure, so an empty sum must not match an empty file.
is_sum() { printf '%s' "$1" | grep -Eqx '[0-9a-f]{64}'; }
is_sum "$expected" || fail "rexview-checksum.txt has no checksum of $asset, so nothing was installed."
is_sum "$actual" || fail "The checksum of $asset couldn't be worked out, so nothing was installed."
[ "$actual" = "$expected" ] ||
  fail "$asset doesn't match its checksum, so nothing was installed."

tar -xzf "$scratch/$asset" -C "$scratch"
mkdir -p "$directory"
# Staged beside the installed rexview under a name of its own, checked to run, and then
# moved into place, so a rexview that doesn't run never replaces one that does, and a
# rexview that is running keeps its file until it quits.
staged="$(mktemp "$directory/.rexview.XXXXXX")"
trap 'rm -rf "$scratch"; rm -f "$staged"' EXIT
cp "$scratch/rexview" "$staged"
chmod 755 "$staged"
version="$("$staged" --version 2>&1)" ||
  fail "The rexview in $asset doesn't run here, so the installed one stays: $version"
# A release must hold the rexview it names, which a mistake in publishing could break.
requested="${REXVIEW_VERSION:-}"
case "$version" in
  "rexview "*) ;;
  *) fail "$asset holds no rexview, but $version, so the installed one stays." ;;
esac
[ -z "$requested" ] || [ "$version" = "rexview ${requested#v}" ] ||
  fail "$asset holds $version, not rexview ${requested#v}, so the installed one stays."
mv -f "$staged" "$directory/rexview"
echo "Installed $version in $directory"

case ":$PATH:" in
  *":$directory:"*) ;;
  *) echo "$directory isn't on PATH. Add it to your shell's profile, such as with: export PATH=\"$directory:\$PATH\"" ;;
esac
# Rex's terminals name its directory, and its rex says "rex <version>" to `rex version`,
# which tells it from another program of the same name, such as a deployment tool's.
in_rex() {
  [ -x "${REX_BIN_DIR:-}/rex" ] && return 0
  command -v rex >/dev/null 2>&1 &&
    rex version 2>/dev/null </dev/null | head -n 1 | grep -Eq '^rex [0-9]'
}

# In a terminal, rexview sets itself up: in Rex when Rex is there, and otherwise the
# agent skill alone. Its questions read the terminal, since sh reads this from a pipe.
if [ -t 1 ] && (: </dev/tty) 2>/dev/null; then
  if in_rex; then
    "$directory/rexview" install </dev/tty ||
      echo "Run \`rexview install\` again to open rexview from Rex with shift+cmd+r."
  else
    "$directory/rexview" skill </dev/tty ||
      echo "Run \`rexview skill\` again for the agent skill."
    echo "To open rexview from Rex with shift+cmd+r, run \`rexview install\` there."
  fi
else
  echo "Run \`rexview install\` to open rexview from Rex with shift+cmd+r, or \`rexview skill\` for the agent skill alone."
fi
