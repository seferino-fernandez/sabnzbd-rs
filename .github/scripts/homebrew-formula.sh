#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 6 ]]; then
    echo "usage: $0 <sabnzbd|sabnzbd-mcp> <version> <darwin-arm64-sha256> <darwin-x86_64-sha256> <linux-arm64-sha256> <linux-x86_64-sha256>" >&2
    exit 2
fi

binary="$1"
version="${2#v}"
sha_darwin_arm64="$3"
sha_darwin_x86_64="$4"
sha_linux_arm64="$5"
sha_linux_x86_64="$6"

if [[ -z "$version" ]]; then
    echo "version must not be empty" >&2
    exit 2
fi

for sha in "$sha_darwin_arm64" "$sha_darwin_x86_64" "$sha_linux_arm64" "$sha_linux_x86_64"; do
    if [[ ! "$sha" =~ ^[0-9a-f]{64}$ ]]; then
        echo "invalid sha256: $sha" >&2
        exit 2
    fi
done

case "$binary" in
    sabnzbd)
        class_name="Sabnzbd"
        desc="SABnzbd from the terminal"
        ;;
    sabnzbd-mcp)
        class_name="SabnzbdMcp"
        desc="MCP server exposing the SABnzbd API"
        ;;
    *)
        echo "unknown binary: $binary (expected sabnzbd or sabnzbd-mcp)" >&2
        exit 2
        ;;
esac

base_url="https://github.com/seferino-fernandez/sabnzbd-rs/releases/download/v${version}"

cat <<EOF
class ${class_name} < Formula
  desc "${desc}"
  homepage "https://github.com/seferino-fernandez/sabnzbd-rs"
  version "${version}"
  license "MIT"

  on_macos do
    on_arm do
      url "${base_url}/${binary}-aarch64-apple-darwin.tar.gz"
      sha256 "${sha_darwin_arm64}"
    end
    on_intel do
      url "${base_url}/${binary}-x86_64-apple-darwin.tar.gz"
      sha256 "${sha_darwin_x86_64}"
    end
  end

  on_linux do
    on_arm do
      url "${base_url}/${binary}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "${sha_linux_arm64}"
    end
    on_intel do
      url "${base_url}/${binary}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "${sha_linux_x86_64}"
    end
  end

  def install
    bin.install "${binary}"
    generate_completions_from_executable(bin/"${binary}", "completions")
    system bin/"${binary}", "man", buildpath/"man"
    man1.install Dir[buildpath/"man/*.1"]
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/${binary} --version")
  end
end
EOF
