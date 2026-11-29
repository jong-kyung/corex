#!/bin/sh
# Prints the Homebrew formula of corex VERSION, whose release archives and their
# .sha256 files are in DIRECTORY:
#
#   .github/scripts/homebrew-formula.sh 0.1.0 dist > Formula/corex.rb
set -eu

version="$1"
directory="$2"
base="https://github.com/jong-kyung/corex/releases/download/v$version"

# Checked here, since an exit within $(...) below would leave only its subshell.
for target in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-musl; do
  [ -s "$directory/corex-$target.tar.gz.sha256" ] || {
    echo "No checksum for $target in $directory" >&2
    exit 1
  }
done

sum() {
  cut -d ' ' -f 1 <"$directory/corex-$1.tar.gz.sha256"
}

asset() {
  printf '      url "%s/corex-%s.tar.gz"\n      sha256 "%s"\n' "$base" "$1" "$(sum "$1")"
}

cat <<EOF
# The release workflow of jong-kyung/corex writes this file.
class Corex < Formula
  desc "Terminal diff viewer for Rex with narrative LLM walkthroughs"
  homepage "https://github.com/jong-kyung/corex"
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
    bin.install "corex"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/corex --version")
  end
end
EOF
