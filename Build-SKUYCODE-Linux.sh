#!/usr/bin/env bash
# Build the native Linux SKUYCODE client and stage its Linux packages.
#
#   ./Build-SKUYCODE-Linux.sh [--skip-build] [--bin <path>] [--out <dir>] [--version <version>]
#
# Run on Linux (x86_64 or aarch64). Installs nothing itself. Prerequisites: Rust stable (rustup),
# Node.js 18+, git, clang, cmake, pkg-config, nasm, and the development packages for fontconfig,
# xkbcommon, wayland, X11, xcb, dbus, udev and OpenSSL; packaging needs rpm, squashfs-tools, zstd,
# binutils (readelf/strip) and curl for the pinned AppImage runtime. See README.md
# ("Build on Linux / Arch") for the Arch and Debian/Ubuntu package lists.
#
# By default this builds `target/release-quick/opencode-desktop` and writes to
# target/SKUYCODE-Linux:
#   SKUYCODE-<version>-linux-<arch>.tar.zst   bin/ + share/ (an XDG ~/.local prefix; extract there)
#   SKUYCODE-<version>-linux-<arch>.deb       Debian/Ubuntu
#   SKUYCODE-<version>-linux-<arch>.rpm       Fedora/openSUSE
#   SKUYCODE-<version>-linux-<arch>.AppImage  portable single file (x86_64/aarch64 runtime)
#   SHA256SUMS
set -euo pipefail

die() { echo "Build-SKUYCODE-Linux: $*" >&2; exit 1; }

root=$(cd "$(dirname "$0")" && pwd)
out=${SKUYCODE_OUT:-$root/target/SKUYCODE-Linux}
version=${OPENCODE_RUNE_VERSION:-}
skip_build=0
bin=${SKUYCODE_BIN:-}

while [ $# -gt 0 ]; do
  case "$1" in
    --skip-build)
      skip_build=1
      shift
      ;;
    --out)
      [ $# -ge 2 ] || die "--out needs a directory"
      out=$2
      shift 2
      ;;
    --bin)
      [ $# -ge 2 ] || die "--bin needs a path"
      bin=$2
      shift 2
      ;;
    --version)
      [ $# -ge 2 ] || die "--version needs a value"
      version=$2
      shift 2
      ;;
    -h | --help)
      sed -n '2,18p' "$0"
      exit 0
      ;;
    *) die "unknown argument '$1' (try --help)" ;;
  esac
done

if [ -z "$version" ]; then
  version=$(sed -n 's/^pub(crate) const SKUYCODE_VERSION: &str = "\(.*\)";$/\1/p' "$root/apps/desktop/src/skuycode/version.rs")
  [ -n "$version" ] || die "could not read SKUYCODE_VERSION from apps/desktop/src/skuycode/version.rs"
fi
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+([-.+][0-9A-Za-z.+-]+)?$ ]] || die "invalid version '$version'"
[ "$(uname -s)" = "Linux" ] || die "run this on Linux (it builds and packages the Linux client)"

cd "$root"
export OPENCODE_RUNE_EMBED_PLUGINS=1
export OPENCODE_RUNE_WINDOW_TITLE='SKUYCODE'
export OPENCODE_RUNE_BUNDLE_ID='dev.skuycode.app'
export OPENCODE_RUNE_URL_SCHEME='skuycode'
export OPENCODE_RUNE_VERSION="$version"
export OPENCODE_RUNE_BUILD_CHANNEL="${OPENCODE_RUNE_BUILD_CHANNEL:-local}"
command -v node >/dev/null 2>&1 || die "Node.js 18+ is required (scripts/fetch-cli.mjs downloads the bundled OpenCode CLI)"

case $(uname -m) in
  x86_64) target_triple=x86_64-unknown-linux-gnu ;;
  aarch64) target_triple=aarch64-unknown-linux-gnu ;;
  *) die "unsupported machine $(uname -m)" ;;
esac
target_dir=${CARGO_TARGET_DIR:-$root/target}
if [ "$skip_build" != 1 ]; then
  [ -z "$bin" ] || die "--bin and a build cannot be combined (use --skip-build)"
  cargo build --locked -p opencode-desktop -p skuycode-connect --profile release-quick
fi
if [ -z "$bin" ]; then
  for candidate in "$target_dir/release-quick/opencode-desktop" "$target_dir/$target_triple/release-quick/opencode-desktop"; do
    if [ -x "$candidate" ]; then
      bin=$candidate
      break
    fi
  done
fi
[ -n "$bin" ] && [ -x "$bin" ] || die "release binary not found; build it with: cargo build --locked -p opencode-desktop --profile release-quick"

connect_bin=${SKUYCODE_CONNECT_BIN:-}
if [ -z "$connect_bin" ]; then
  for candidate in "$(dirname "$bin")/skuycode-connect" "$target_dir/release-quick/skuycode-connect" "$target_dir/$target_triple/release-quick/skuycode-connect"; do
    if [ -x "$candidate" ]; then
      connect_bin=$candidate
      break
    fi
  done
fi
if [ -z "$connect_bin" ] || [ ! -x "$connect_bin" ]; then
  die "skuycode-connect binary not found; build it with: cargo build --locked -p skuycode-connect --profile release-quick"
fi

mkdir -p "$out"
echo "Build-SKUYCODE-Linux: packaging SKUYCODE $version from $bin"
OPENCODE_RUNE_VERSION="$version" SKUYCODE_CONNECT_BIN="$connect_bin" \
  bash "$root/packaging/linux/package-skuycode-linux.sh" "$bin" "$out"
