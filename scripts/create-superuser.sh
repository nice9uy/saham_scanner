#!/usr/bin/env bash
# Membuat akun superuser Scanner Saham, atau mengganti password-nya kalau nama sudah ada
# (semua sesi akun itu ikut dikeluarkan). Password diketik dua kali dan tidak tampil di layar.
#
# Pemakaian:
#   scripts/create-superuser.sh            # ditanya nama pengguna
#   scripts/create-superuser.sh admin      # langsung untuk "admin"
#
# Tanpa terminal (mis. otomatisasi): SUPERUSER_PASSWORD='...' scripts/create-superuser.sh admin
set -euo pipefail
cd "$(dirname "$0")/.."

APP=scanner-saham-app

if [ "$(podman inspect -f '{{.State.Running}}' "$APP" 2>/dev/null)" = "true" ]; then
  # Aplikasi berjalan di container: pakai binary dan koneksi database milik container.
  tty=()
  [ -t 0 ] && tty=(-it)
  exec podman exec "${tty[@]}" ${SUPERUSER_PASSWORD:+-e SUPERUSER_PASSWORD} "$APP" /app/backend create-superuser "$@"
fi

# Container aplikasi belum berjalan: pakai binary di host dan database di port host.
if [ -f .env ]; then
  set -a
  # shellcheck disable=SC1091
  source .env
  set +a
fi
export DATABASE_URL="${DATABASE_URL:-postgres://scanner:${DB_PASSWORD:-scanner}@localhost:${DB_PORT:-5440}/scanner}"
scripts/db.sh start >/dev/null
BIN=target/release/backend
[ -x "$BIN" ] || BIN=target/debug/backend
if [ ! -x "$BIN" ]; then
  echo "Binary backend belum ada. Jalankan ./prod.sh start dulu, atau cargo build -p backend." >&2
  exit 1
fi
exec "$BIN" create-superuser "$@"
