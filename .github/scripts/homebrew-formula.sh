#!/bin/sh
# Prints the Homebrew formula of rexview VERSION, whose release's rexview-checksum.txt is
# in DIRECTORY:
#
#   .github/scripts/homebrew-formula.sh 0.1.0 dist > Formula/rexview.rb
set -eu

version="$1"
directory="$2"
base="https://github.com/jong-kyung/rexview/releases/download/v$version"

# Checked here, since an exit within $(...) below would leave only its subshell.
sum() {
  awk -v name="rexview-$1.tar.gz" '$2 == name { print $1 }' "$directory/rexview-checksum.txt"
}

for target in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-musl; do
  sum "$target" | grep -Eqx '[0-9a-f]{64}' || {
    echo "No checksum for $target in $directory/rexview-checksum.txt" >&2
    exit 1
  }
done

asset() {
  printf '      url "%s/rexview-%s.tar.gz"\n      sha256 "%s"\n' "$base" "$1" "$(sum "$1")"
}

cat <<EOF
# The release workflow of jong-kyung/rexview writes this file.
class Rexview < Formula
  desc "Terminal diff viewer for Rex with narrative LLM walkthroughs"
  homepage "https://github.com/jong-kyung/rexview"
  version "$version"
  license "MIT"

  on_macos do
    on_arm do
$(asset aarch64-apple-darwin)
    end
    on_intel do
$(asset x86_64-apple-darwin)
    end
  end

  on_linux do
    on_arm do
$(asset aarch64-unknown-linux-musl)
    end
    on_intel do
$(asset x86_64-unknown-linux-musl)
    end
  end

  def install
    bin.install "rexview"
  end

  def caveats
    <<~TEXT
      Run "rexview install" to open rexview from Rex with shift+cmd+r,
      or "rexview skill" for the agent skill alone.
    TEXT
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/rexview --version")
  end
end
EOF
