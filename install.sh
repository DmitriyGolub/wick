#!/bin/sh
set -eu

repository="DmitriyGolub/wick"
install_dir="${WICK_INSTALL_DIR:-$HOME/.local/bin}"

case "$(uname -s)" in
  Darwin) system="apple-darwin" ;;
  Linux) system="unknown-linux-gnu" ;;
  *) echo "wick: no build for $(uname -s), try: cargo install --git https://github.com/$repository wick-cli" >&2; exit 1 ;;
esac

case "$(uname -m)" in
  arm64 | aarch64) machine="aarch64" ;;
  x86_64 | amd64) machine="x86_64" ;;
  *) echo "wick: no build for $(uname -m)" >&2; exit 1 ;;
esac

archive="wick-$machine-$system.tar.gz"
if [ -n "${WICK_VERSION:-}" ]; then
  base="https://github.com/$repository/releases/download/$WICK_VERSION"
else
  tag=$(curl -fsSL "https://api.github.com/repos/$repository/releases" | grep -m 1 '"tag_name"' | cut -d '"' -f 4)
  base="https://github.com/$repository/releases/download/$tag"
fi

workdir=$(mktemp -d)
trap 'rm -rf "$workdir"' EXIT

curl -fsSL "$base/$archive" -o "$workdir/$archive"
curl -fsSL "$base/$archive.sha256" -o "$workdir/$archive.sha256"
expected=$(cut -d ' ' -f 1 "$workdir/$archive.sha256")
if command -v sha256sum > /dev/null; then
  actual=$(sha256sum "$workdir/$archive" | cut -d ' ' -f 1)
else
  actual=$(shasum -a 256 "$workdir/$archive" | cut -d ' ' -f 1)
fi
if [ "$expected" != "$actual" ]; then
  echo "wick: checksum mismatch for $archive" >&2
  exit 1
fi

tar -xzf "$workdir/$archive" -C "$workdir"
mkdir -p "$install_dir"
install -m 755 "$workdir/wick-$machine-$system/wick" "$install_dir/wick"
echo "wick installed to $install_dir/wick"

case ":$PATH:" in
  *":$install_dir:"*) ;;
  *) echo "add it to PATH: export PATH=\"$install_dir:\$PATH\"" ;;
esac
