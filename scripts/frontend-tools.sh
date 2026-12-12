#!/usr/bin/env bash
# Menyiapkan alat build frontend (tailwindcss, wasm-bindgen, wasm-opt), lalu mencetak foldernya.
# Trunk bisa mengunduhnya sendiri, tapi menyerah setelah 30 detik per file, sehingga build selalu
# gagal di jaringan lambat (tailwindcss > 100 MB). Di sini unduhan yang terputus dilanjutkan.
# Trunk memakai alat di PATH kalau versinya sama dengan yang diminta.
#
# Pemakaian: PATH="$(scripts/frontend-tools.sh):$PATH" trunk build --release
set -euo pipefail
cd "$(dirname "$0")/.."

DIR="${XDG_CACHE_HOME:-$HOME/.cache}/scanner-saham/tools"
BIN="$DIR/bin"
mkdir -p "$BIN"

log() { printf '%s\n' "$*" >&2; }
die() {
  log "$*"
  exit 1
}

tool_version() { sed -n "s/^$1 = \"\(.*\)\"/\1/p" crates/frontend/Trunk.toml; }

TAILWIND=$(tool_version tailwindcss)
WASM_OPT=$(tool_version wasm_opt)
# Harus sama persis dengan crate wasm-bindgen yang dipakai frontend.
BINDGEN=$(awk '/^name = "wasm-bindgen"$/ {getline; gsub(/version = |"/, ""); print; exit}' Cargo.lock)
[ -n "$TAILWIND" ] && [ -n "$WASM_OPT" ] && [ -n "$BINDGEN" ] || die "Versi alat frontend tidak terbaca dari Trunk.toml atau Cargo.lock"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) tw_arch=x64 wb_arch=x86_64-unknown-linux-musl wo_arch=x86_64-linux ;;
  Linux-aarch64) tw_arch=arm64 wb_arch=aarch64-unknown-linux-gnu wo_arch=aarch64-linux ;;
  # Platform lain: biarkan trunk mengunduh sendiri.
  *) echo "$BIN" && exit 0 ;;
esac

download() {
  local url=$1 out=$2 progress=-sS
  [ -t 2 ] && progress=--progress-bar
  for _ in $(seq 1 20); do
    if curl -fL -C - --connect-timeout 20 --speed-limit 1000 --speed-time 30 "$progress" -o "$out.part" "$url" >&2; then
      mv "$out.part" "$out"
      return
    fi
    log "Unduhan terputus, dilanjutkan..."
    sleep 3
  done
  die "Gagal mengunduh $url"
}

# install_tool <nama> <versi> <url> <path binary di dalam arsip; kosong = file langsung>
install_tool() {
  local name=$1 version=$2 url=$3 inner=$4
  local target="$DIR/$name-$version"
  if [ ! -e "$target/ok" ]; then
    log "Mengunduh $name $version"
    mkdir -p "$target"
    if [ -n "$inner" ]; then
      download "$url" "$target/arsip.tar.gz"
      tar -xzf "$target/arsip.tar.gz" -C "$target"
      rm "$target/arsip.tar.gz"
    else
      inner=$name
      download "$url" "$target/$name"
      chmod +x "$target/$name"
    fi
    "$target/$inner" --help >/dev/null 2>&1 || {
      rm -rf "$target"
      die "$name $version tidak bisa dijalankan di mesin ini"
    }
    echo "$inner" >"$target/ok"
  fi
  ln -sfn "$target/$(cat "$target/ok")" "$BIN/$name"
}

GH=https://github.com
install_tool tailwindcss "$TAILWIND" \
  "$GH/tailwindlabs/tailwindcss/releases/download/v$TAILWIND/tailwindcss-linux-$tw_arch" ""
install_tool wasm-bindgen "$BINDGEN" \
  "$GH/wasm-bindgen/wasm-bindgen/releases/download/$BINDGEN/wasm-bindgen-$BINDGEN-$wb_arch.tar.gz" \
  "wasm-bindgen-$BINDGEN-$wb_arch/wasm-bindgen"
install_tool wasm-opt "$WASM_OPT" \
  "$GH/WebAssembly/binaryen/releases/download/$WASM_OPT/binaryen-$WASM_OPT-$wo_arch.tar.gz" \
  "binaryen-$WASM_OPT/bin/wasm-opt"

echo "$BIN"
