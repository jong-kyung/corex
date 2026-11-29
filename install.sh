#!/bin/sh
# Installs corex from its GitHub releases:
#
#   curl -fsSL https://raw.githubusercontent.com/jong-kyung/corex/main/install.sh | sh
#
# COREX_VERSION picks a release, such as 0.1.0, instead of the latest one.
# COREX_INSTALL_DIR picks the directory, instead of ~/.local/bin.
# COREX_DOWNLOAD_URL picks where releases come from, for a mirror or a test.
set -eu

repository="https://github.com/jong-kyung/corex"
directory="${COREX_INSTALL_DIR:-$HOME/.local/bin}"

fail() {
  echo "corex: $*" >&2
  exit 1
}

case "$(uname -s)" in
  Darwin) system="apple-darwin" ;;
  Linux) system="unknown-linux-musl" ;;
  *) fail "corex runs on macOS and Linux, not $(uname -s)." ;;
esac
case "$(uname -m)" in
  arm64 | aarch64) machine="aarch64" ;;
  x86_64 | amd64) machine="x86_64" ;;
  *) fail "corex has no build for $(uname -m)." ;;
esac
asset="corex-$machine-$system.tar.gz"

if [ -n "${COREX_DOWNLOAD_URL:-}" ]; then
  base="$COREX_DOWNLOAD_URL"
elif [ -n "${COREX_VERSION:-}" ]; then
  base="$repository/releases/download/v${COREX_VERSION#v}"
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
curl -fsSL "$base/$asset.sha256" -o "$scratch/$asset.sha256" ||
  fail "Could not download the checksum of $asset."
expected="$(cut -d ' ' -f 1 <"$scratch/$asset.sha256")"
[ "$(sha256 "$scratch/$asset")" = "$expected" ] ||
  fail "$asset doesn't match its checksum, so nothing was installed."

tar -xzf "$scratch/$asset" -C "$scratch"
mkdir -p "$directory"
# Moved into place, so a corex that is running keeps its file until it quits.
cp "$scratch/corex" "$directory/corex.new"
chmod 755 "$directory/corex.new"
mv -f "$directory/corex.new" "$directory/corex"
echo "Installed $("$directory/corex" --version) in $directory"

case ":$PATH:" in
  *":$directory:"*) ;;
  *) echo "$directory isn't on PATH. Add it to your shell's profile, such as with: export PATH=\"$directory:\$PATH\"" ;;
esac
echo "Run \`corex install\` to open corex from Rex with shift+cmd+r."
