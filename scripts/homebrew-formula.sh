#!/bin/sh
# Prints the Homebrew formula for the packages in dist/ (scripts/package.sh).
# Usage: scripts/homebrew-formula.sh BASE_URL, the address the packages are at
set -eu
base="$1"
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' fella/Cargo.toml | head -1)

# The url and checksum lines of one target's package, if it was built.
package() {
	file="fella-v$version-$1.tar.gz"
	[ -f "dist/$file.sha256" ] || return 0
	printf '      url "%s/%s"\n      sha256 "%s"\n' "$base" "$file" "$(cut -d' ' -f1 "dist/$file.sha256")"
}

cat <<EOF
# Written by scripts/homebrew-formula.sh in the agentfellows repository.
class Fella < Formula
  desc "Open-source backend for agent apps"
  homepage "https://github.com/agentfellows/agentfellows"
  version "$version"
  license "Apache-2.0"

  on_macos do
    depends_on arch: :arm64
    on_arm do
$(package aarch64-apple-darwin)
    end
  end

  on_linux do
    on_arm do
$(package aarch64-unknown-linux-gnu)
    end
    on_intel do
$(package x86_64-unknown-linux-gnu)
    end
  end

  def install
    bin.install "fella", "fella-server", "fella-broker", "fella-fs", "aw"
    doc.install "LICENSE", "NOTICE", "THIRD-PARTY-LICENSES"
  end

  def caveats
    <<~EOS
      fella is installed. To make your first system and start it, follow
      the quickstart from its second step:

        https://agentfellows.dev/docs/quickstart.html#2-make-a-system
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/fella version")
    # It finds the other programs, and writes a whole system.
    system bin/"fella", "init", testpath/"desk"
    assert_path_exists testpath/"desk/fella.toml"
  end
end
EOF
