#!/usr/bin/env bash
# Menjalankan Scanner Saham sepenuhnya lewat Podman:
#   container scanner-saham-db  (PostgreSQL 16)
#   container scanner-saham-app (backend + frontend)
# Binary backend dan frontend di-build di host, lalu dikemas ke image (lihat Containerfile).
# `start` baru selesai setelah aplikasi siap dipakai: alat build yang kurang dipasang, akun
# superuser pertama dibuat, dan data harga sudah dimuat.
# Pemakaian: ./prod.sh [start|stop|restart|status|logs]
# Tanpa terminal: SUPERUSER_PASSWORD='...' [SUPERUSER_NAME=admin] ./prod.sh
set -euo pipefail
cd "$(dirname "$0")"

if [ -f .env ]; then
  set -a
  # shellcheck disable=SC1091
  source .env
  set +a
fi

# Semua variabel yang dipakai compose.yaml harus terisi: podman-compose 1.3 membiarkan
# `${VAR}` apa adanya kalau variabel tidak di-set.
export DB_PORT="${DB_PORT:-5440}"
export DB_PASSWORD="${DB_PASSWORD:-scanner}"
export AUTH_ENABLED="${AUTH_ENABLED:-1}"
export COOKIE_SECURE="${COOKIE_SECURE:-0}"
export APP_PORT="${APP_PORT:-3000}"
export INGEST_AT="${INGEST_AT:-17:00}"
export INGEST_CONCURRENCY="${INGEST_CONCURRENCY:-4}"
export BACKFILL_YEARS="${BACKFILL_YEARS:-5}"
export CACHE_BARS="${CACHE_BARS:-300}"
export LIVE_UPDATE="${LIVE_UPDATE:-1}"
export LIVE_GAP_SECS="${LIVE_GAP_SECS:-3}"
export LIVE_INTERVAL_MIN="${LIVE_INTERVAL_MIN:-2}"
export RUST_LOG="${RUST_LOG:-info,sqlx=warn,tower_http=warn}"
URL="http://localhost:${APP_PORT}"
# Batas menunggu data harga pertama (menit).
DATA_WAIT_MIN="${DATA_WAIT_MIN:-15}"

info() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!!\033[0m %s\n' "$*" >&2; }
die() {
  warn "$*"
  exit 1
}

require() {
  command -v podman >/dev/null 2>&1 || die "podman tidak ditemukan"
  podman compose version >/dev/null 2>&1 || die "podman compose tidak tersedia (sudo apt install podman-compose)"
  command -v curl >/dev/null 2>&1 || die "curl tidak ditemukan (sudo apt install curl)"
}

# Kompilasi paralel butuh banyak memori (polars): tanpa batas, mesin 16 GB bisa kehabisan memori.
# Satu job per 6 GB RAM, kecuali CARGO_BUILD_JOBS sudah diisi.
limit_jobs() {
  [ -n "${CARGO_BUILD_JOBS:-}" ] && return
  local mem_gb cores jobs
  mem_gb=$(awk '/^MemTotal/ {printf "%d", $2 / 1000000}' /proc/meminfo 2>/dev/null || true)
  cores=$(nproc)
  jobs=$((${mem_gb:-6} / 6))
  [ "$jobs" -ge 1 ] || jobs=1
  [ "$jobs" -le "$cores" ] || jobs=$cores
  export CARGO_BUILD_JOBS="$jobs"
}

# Memasang target WebAssembly dan trunk kalau belum ada.
ensure_tools() {
  command -v cargo >/dev/null 2>&1 || die "cargo tidak ditemukan; pasang Rust dari https://rustup.rs"
  if [ ! -d "$(rustc --print sysroot)/lib/rustlib/wasm32-unknown-unknown" ]; then
    command -v rustup >/dev/null 2>&1 || die "target wasm32-unknown-unknown belum terpasang, dan rustup tidak ada"
    info "Memasang target WebAssembly"
    rustup target add wasm32-unknown-unknown
  fi
  if ! command -v trunk >/dev/null 2>&1; then
    info "Memasang trunk (hanya sekali, bisa beberapa menit)"
    cargo install trunk --locked
    export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
    command -v trunk >/dev/null 2>&1 || die "trunk terpasang tapi tidak ada di PATH"
  fi
  info "Menyiapkan alat build frontend"
  local tools
  tools=$(scripts/frontend-tools.sh) || die "Alat build frontend gagal disiapkan"
  export PATH="$tools:$PATH"
}

running() { [ "$(podman inspect -f '{{.State.Running}}' "$1" 2>/dev/null)" = "true" ]; }

# Gagal sebelum build yang lama kalau port sudah dipakai program lain.
check_port() {
  local container=$1 port=$2 var=$3
  running "$container" && return
  # Di WSL, koneksi ke port yang kosong bisa menggantung, bukan langsung ditolak.
  if timeout 2 bash -c "exec 3<>/dev/tcp/127.0.0.1/$port" 2>/dev/null; then
    die "Port $port sudah dipakai program lain. Ubah $var di .env, lalu coba lagi"
  fi
}

# Backend versi lama yang berjalan langsung di host (sebelum memakai container).
stop_legacy_backend() {
  local pid_file=.run/backend.pid
  if [ -f "$pid_file" ] && kill -0 "$(cat "$pid_file")" 2>/dev/null; then
    info "Menghentikan backend lama yang berjalan di host"
    kill "$(cat "$pid_file")" || true
    sleep 1
  fi
  rm -f "$pid_file"
}

build() {
  limit_jobs
  ensure_tools
  info "Build frontend (trunk, release)"
  (cd crates/frontend && trunk build --release)
  info "Build backend (cargo, release)"
  cargo build --release -p backend
}

wait_health() {
  for _ in $(seq 1 60); do
    curl -fsS --max-time 2 "$URL/api/health" >/dev/null 2>&1 && return
    if ! running scanner-saham-app; then
      warn "Container aplikasi berhenti saat startup. Log terakhir:"
      podman logs --tail 30 scanner-saham-app >&2 || true
      exit 1
    fi
    sleep 0.5
  done
  die "Aplikasi belum merespons setelah 30 detik; cek ./prod.sh logs"
}

# Login wajib dan akun tidak bisa dibuat lewat web, jadi akun pertama dibuat di sini.
ensure_superuser() {
  local status
  status=$(curl -fsS --max-time 10 "$URL/api/auth/status") || die "Status login tidak bisa dibaca; cek ./prod.sh logs"
  case "$status" in
    *'"auth_enabled":false'* | *'"has_users":true'*) return ;;
  esac
  if [ -n "${SUPERUSER_PASSWORD:-}" ]; then
    info "Membuat superuser ${SUPERUSER_NAME:-admin}"
    export SUPERUSER_PASSWORD
    scripts/create-superuser.sh "${SUPERUSER_NAME:-admin}" </dev/null || die "Superuser gagal dibuat"
  elif [ -t 0 ]; then
    info "Belum ada akun. Buat superuser pertama untuk login"
    until scripts/create-superuser.sh; do warn "Coba lagi (Ctrl+C untuk batal)"; done
  else
    warn "Belum ada akun, jadi belum bisa login. Jalankan: scripts/create-superuser.sh"
    NOT_READY=1
  fi
}

# Saat pertama kali jalan, aplikasi mengunduh riwayat harga; sebelum selesai, scan belum bisa dipakai.
wait_data() {
  local body code message last="" deadline=$((SECONDS + DATA_WAIT_MIN * 60))
  while [ "$SECONDS" -lt "$deadline" ]; do
    body=$(curl -sS --max-time 10 -w '\n%{http_code}' "$URL/api/ready" 2>/dev/null) || body=$'\n000'
    code=${body##*$'\n'}
    [ "$code" = 200 ] && return
    message=$(sed -n 's/.*"message":"\([^"]*\)".*/\1/p' <<<"$body")
    case "$body" in
      *'"error":"unavailable"'*)
        warn "Data harga belum ada dan tidak sedang diunduh. Cek ./prod.sh logs, lalu klik Update sekarang di halaman Data"
        NOT_READY=1
        return
        ;;
    esac
    running scanner-saham-app || die "Container aplikasi berhenti; cek ./prod.sh logs"
    if [ -n "$message" ] && [ "$message" != "$last" ]; then
      info "$message"
      last=$message
    fi
    sleep 5
  done
  warn "Data harga belum selesai setelah $DATA_WAIT_MIN menit; unduhan tetap berjalan di background"
  NOT_READY=1
}

start() {
  require
  stop_legacy_backend
  check_port scanner-saham-app "$APP_PORT" APP_PORT
  check_port scanner-saham-db "$DB_PORT" DB_PORT
  build
  info "Menyiapkan database (container scanner-saham-db, port $DB_PORT)"
  scripts/db.sh start
  info "Membuat image dan menjalankan container scanner-saham-app"
  local old_image new_image
  old_image=$(podman image inspect -f '{{.Id}}' localhost/scanner-saham:latest 2>/dev/null || true)
  podman compose up -d --build --force-recreate --no-deps app
  # Image versi sebelumnya tidak dipakai lagi; tanpa ini setiap build menambah ±180 MB.
  new_image=$(podman image inspect -f '{{.Id}}' localhost/scanner-saham:latest 2>/dev/null || true)
  if [ -n "$old_image" ] && [ "$old_image" != "$new_image" ]; then
    podman rmi "$old_image" >/dev/null 2>&1 || true
  fi
  NOT_READY=0
  wait_health
  ensure_superuser
  wait_data
  if [ "$NOT_READY" = 0 ]; then
    info "Scanner Saham siap dipakai di $URL"
  else
    warn "Scanner Saham berjalan di $URL, tapi belum siap dipakai (lihat peringatan di atas)"
  fi
  info "Log: ./prod.sh logs   ·   Status: ./prod.sh status   ·   Berhenti: ./prod.sh stop"
}

case "${1:-start}" in
  start | restart) start ;;
  stop)
    require
    stop_legacy_backend
    info "Menghentikan semua container (data database tetap tersimpan)"
    podman compose down
    ;;
  status) podman compose ps ;;
  logs) podman logs -f --tail 100 scanner-saham-app ;;
  *)
    echo "Pemakaian: $0 [start|stop|restart|status|logs]" >&2
    exit 2
    ;;
esac
