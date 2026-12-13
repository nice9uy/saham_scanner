#!/usr/bin/env bash
# Mengambil data transaksi investor asing dan mengujinya terhadap riwayat harga.
#
# Pemakaian:
#   scripts/dana-asing.sh plan [jumlah]    # saham yang akan diambil dan biayanya, tanpa mengambil
#   scripts/dana-asing.sh fetch [jumlah]   # ambil riwayat saham paling likuid (default 110)
#   scripts/dana-asing.sh import FILE...   # impor file Ringkasan Saham (XLSX/CSV) dari idx.co.id
#   scripts/dana-asing.sh test             # apakah saham yang diborong asing mengalahkan saham lain?
#
# Sumber dan kuncinya diatur di .env: FOREIGN_SOURCE, ZAPI_KEY, SECTORS_KEY.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

if [ -f "$ROOT/.env" ]; then
  set -a
  # shellcheck disable=SC1091
  source "$ROOT/.env"
  set +a
fi
export DATABASE_URL="${DATABASE_URL:-postgres://scanner:${DB_PASSWORD:-scanner}@localhost:${DB_PORT:-5440}/scanner}"
BIN="$ROOT/target/release/backend"
if [ ! -x "$BIN" ]; then
  echo "Binary backend belum ada. Jalankan ./prod.sh dulu." >&2
  exit 1
fi
exec "$BIN" foreign "$@"
