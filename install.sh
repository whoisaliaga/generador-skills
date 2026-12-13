#!/bin/sh
# skillgen installer for Linux and macOS.
#
#   curl -fsSL https://raw.githubusercontent.com/whoisaliaga/generador-skills/main/install.sh | sh
#
# Downloads the prebuilt binary for this machine from the latest GitHub release,
# verifies its SHA-256 checksum and installs it. Nothing runs as root.
#
# Environment:
#   SKILLGEN_VERSION      release tag to install (default: the latest release), e.g. v0.1.0
#   SKILLGEN_INSTALL_DIR  where to put the binary (default: $HOME/.local/bin)
#   SKILLGEN_BASE_URL     release host (default: the GitHub releases page; for testing)
set -eu

REPO="whoisaliaga/generador-skills"
BASE_URL="${SKILLGEN_BASE_URL:-https://github.com/$REPO/releases}"
INSTALL_DIR="${SKILLGEN_INSTALL_DIR:-$HOME/.local/bin}"

say() { printf '%s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "'$1' is required but was not found"; }

need curl
need tar
need uname

# --- which build do we need? ---------------------------------------------------
os=$(uname -s)
arch=$(uname -m)
case "$os" in
  Linux)
    case "$arch" in
      x86_64 | amd64) target="x86_64-unknown-linux-musl" ;;
      aarch64 | arm64) target="aarch64-unknown-linux-gnu" ;;
      *) die "unsupported Linux architecture: $arch" ;;
    esac ;;
  Darwin)
    case "$arch" in
      arm64 | aarch64) target="aarch64-apple-darwin" ;;
      x86_64) target="x86_64-apple-darwin" ;;
      *) die "unsupported macOS architecture: $arch" ;;
    esac ;;
  *) die "unsupported OS: $os (on Windows download the .zip from $BASE_URL)" ;;
esac

# --- which version? ------------------------------------------------------------
tag="${SKILLGEN_VERSION:-}"
if [ -z "$tag" ]; then
  # /releases/latest redirects to /releases/tag/<tag>; no API call, no rate limit.
  final=$(curl -fsSL -o /dev/null -w '%{url_effective}' "$BASE_URL/latest") || die "could not reach $BASE_URL/latest"
  tag="${final##*/}"
  case "$tag" in v[0-9]*) ;; *) die "could not work out the latest release (got '$tag'); set SKILLGEN_VERSION" ;; esac
fi

name="skillgen-$tag-$target"
archive="$name.tar.gz"
url="$BASE_URL/download/$tag"

# --- download and verify -------------------------------------------------------
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

say "Installing skillgen $tag for $target"
curl -fsSL -o "$tmp/$archive" "$url/$archive" || die "download failed: $url/$archive"
curl -fsSL -o "$tmp/SHA256SUMS" "$url/SHA256SUMS" || die "download failed: $url/SHA256SUMS"

expected=$(awk -v f="$archive" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")
[ -n "$expected" ] || die "no checksum listed for $archive"

if command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "$tmp/$archive" | awk '{ print $1 }')
elif command -v shasum >/dev/null 2>&1; then
  actual=$(shasum -a 256 "$tmp/$archive" | awk '{ print $1 }')
else
  die "need sha256sum or shasum to verify the download"
fi
[ "$expected" = "$actual" ] || die "checksum mismatch for $archive (expected $expected, got $actual); nothing was installed"

# --- install -------------------------------------------------------------------
tar -xzf "$tmp/$archive" -C "$tmp"
[ -f "$tmp/$name/skillgen" ] || die "the archive does not contain $name/skillgen"
mkdir -p "$INSTALL_DIR"
cp "$tmp/$name/skillgen" "$INSTALL_DIR/skillgen.new"
chmod 755 "$INSTALL_DIR/skillgen.new"
mv -f "$INSTALL_DIR/skillgen.new" "$INSTALL_DIR/skillgen"

say "Installed $INSTALL_DIR/skillgen"
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *) say "Add it to your PATH:  export PATH=\"$INSTALL_DIR:\$PATH\"" ;;
esac
say "Next:  skillgen init   then   skillgen check --live"
