#!/usr/bin/env bash
# Build Fairy-Stockfish (plays Crazyhouse) from the submodule in <repo>/engine/fairy-stockfish and
# install it as a Tauri sidecar together with its Crazyhouse network:
#   app/src-tauri/binaries/fairy-stockfish-<rust host triple>[.exe]
#   app/src-tauri/binaries/crazyhouse.nnue      (bundled as a resource)
#
# Usage:  scripts/build-fairy-stockfish.sh [--force] [--arch <ARCH>] [--no-pgo]
# Network use: only the one-time download of the Crazyhouse network, which is verified against the
# SHA-256 prefix in its published file name before it is installed.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
APP_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
SRC_DIR="$(cd "$APP_DIR/../engine/fairy-stockfish/src" && pwd)"
OUT_DIR="$APP_DIR/src-tauri/binaries"
NET_ID="1nieguR4yCb0BlME-AUhcrFYkmyIOGvqs"      # crazyhouse-8ebf84784ad2.nnue (fairy-stockfish.github.io/nnue)
NET_SHA_PREFIX="8ebf84784ad2"

FORCE=0; PGO=1; ARCH=""
while [ $# -gt 0 ]; do
  case "$1" in
    --force) FORCE=1 ;;
    --no-pgo) PGO=0 ;;
    --arch) ARCH="${2:?--arch needs a value}"; shift ;;
    -h|--help) sed -n '2,9p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"
EXE=""; case "$TRIPLE" in *windows*) EXE=".exe" ;; esac
DEST="$OUT_DIR/fairy-stockfish-$TRIPLE$EXE"
NET="$OUT_DIR/crazyhouse.nnue"

if [ -z "$ARCH" ]; then
  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64|Darwin-aarch64) ARCH="apple-silicon" ;;
    *-arm64|*-aarch64) ARCH="armv8" ;;
    *-x86_64|*-AMD64|*-amd64) ARCH="x86-64-avx2" ;;
    *) ARCH="general-64" ;;
  esac
fi
echo "target triple : $TRIPLE"
echo "fairy arch    : $ARCH"

# ---- network ---------------------------------------------------------------
mkdir -p "$OUT_DIR"
sha_of() { if command -v shasum >/dev/null; then shasum -a 256 "$1"; else sha256sum "$1"; fi | cut -c1-12; }
if [ ! -f "$NET" ] || [ "$(sha_of "$NET")" != "$NET_SHA_PREFIX" ]; then
  echo "downloading the Crazyhouse network..."
  curl -fsSL -o "$NET.tmp" "https://drive.google.com/uc?id=$NET_ID&export=download"
  [ "$(sha_of "$NET.tmp")" = "$NET_SHA_PREFIX" ] || { rm -f "$NET.tmp"; echo "network checksum mismatch" >&2; exit 1; }
  mv -f "$NET.tmp" "$NET"
fi

# ---- up-to-date check ------------------------------------------------------
if [ "$FORCE" -eq 0 ] && [ -x "$DEST" ]; then
  NEWER="$(find "$SRC_DIR" \( -name '*.cpp' -o -name '*.h' -o -name Makefile \) -newer "$DEST" -print -quit)"
  if [ -z "$NEWER" ]; then echo "up to date: $DEST (use --force to rebuild)"; exit 0; fi
fi

# ---- build -----------------------------------------------------------------
JOBS="$( (command -v nproc >/dev/null && nproc) || sysctl -n hw.ncpu 2>/dev/null || echo 4 )"
COMP_ARG=()
case "$TRIPLE" in
  *apple-darwin) COMP_ARG=(COMP=clang) ;;
  *windows*) COMP_ARG=(COMP=mingw) ;;
esac
TARGET=profile-build; [ "$PGO" -eq 1 ] || TARGET=build
cd "$SRC_DIR"
make clean >/dev/null 2>&1 || true
make -j"$JOBS" "$TARGET" ARCH="$ARCH" "${COMP_ARG[@]}"
BUILT="$SRC_DIR/stockfish$EXE"
[ -f "$BUILT" ] || { echo "build did not produce $BUILT" >&2; exit 1; }
make strip ARCH="$ARCH" "${COMP_ARG[@]}" >/dev/null 2>&1 || true

# ---- smoke test: a Crazyhouse mate by dropping a queen ----------------------
smoke() {
  local out
  out="$(printf 'uci\nsetoption name UCI_Variant value crazyhouse\nsetoption name EvalFile value %s\nisready\nposition fen 3k4/8/3K4/8/8/8/8/8[Q] w - - 0 1\ngo depth 6\n' "$NET" | (cat; sleep 3; echo quit) | "$1" 2>&1 || true)"
  echo "$out" | grep -q '^readyok' || { echo "smoke test failed: no readyok" >&2; return 1; }
  echo "$out" | grep -q '^bestmove Q@' || { echo "smoke test failed: no queen drop" >&2; return 1; }
}
smoke "$BUILT" || { make clean >/dev/null 2>&1 || true; exit 1; }
cp -f "$BUILT" "$DEST.new" && chmod +x "$DEST.new" && mv -f "$DEST.new" "$DEST"
make clean >/dev/null 2>&1 || true
echo "installed: $DEST"
smoke "$DEST" && echo "smoke test OK"
