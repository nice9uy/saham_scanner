# Menu Peringatan

## Tujuan

Pengguna tidak perlu membuka Scanner dan Portofolio setiap hari untuk tahu ada yang berubah. Setelah
update data harian selesai, aplikasi mencatat peringatan dan menandai menu Peringatan dengan jumlah yang
belum dibaca.

Bukan tujuan: notifikasi di luar aplikasi (Telegram, email, push). Pengguna memilih "hanya di aplikasi".

## Jenis peringatan

1. **Scan diikuti dapat saham baru.** Scan tersimpan dipakai bersama semua akun, jadi setiap akun memilih
   sendiri scan mana yang diikuti. Setiap update harian, semua scan tersimpan dijalankan (seluruh hasil,
   bukan hanya batas baris yang dipilih) dan hasilnya disimpan di `saved_scans.matches`. Saham yang ada di
   hasil sekarang tetapi tidak ada di hasil sebelumnya menjadi satu peringatan per pengikut. Hasil pertama
   (belum ada pembanding) hanya disimpan. Mengubah aturan scan menghapus pembanding, supaya perubahan
   aturan tidak dianggap saham baru.
2. **Posisi Portofolio memburuk.** Status posisi (`Exit` < `Warn` < `Hold`) dibandingkan dengan status
   pada pemeriksaan sebelumnya (default `Hold`). Peringatan hanya muncul saat status makin mendesak:
   penutupan di bawah trailing stop (`Exit`), atau rating Sell/Best Sell (`Warn`). Posisi yang membaik
   tidak memicu peringatan, tetapi statusnya dicatat sehingga kalau memburuk lagi akan diperingatkan lagi.

## Waktu pemeriksaan

Hanya setelah update harian (terjadwal atau tombol Update) selesai dan cache dimuat ulang. Update
intraday tidak memeriksa, karena candle hari itu belum final.

## Penyimpanan

- `scan_follows(user_id, scan_id)`: akun yang mengikuti scan.
- `saved_scans.matches TEXT[]`: hasil scan pada pemeriksaan terakhir.
- `position_states(user_id, ticker, status)`: status posisi pada pemeriksaan terakhir.
- `alerts(user_id, date, kind, title, message, tickers, read_at)`: peringatan yang ditampilkan. Dihapus
  setelah 90 hari.

`user_id` kosong hanya saat login dimatikan, sama seperti `trades`.

## Tampilan

Halaman `/peringatan`: daftar peringatan terbaru (yang belum dibaca ditandai), tombol "Tandai semua
dibaca", dan daftar scan tersimpan dengan tombol Ikuti/Berhenti. Menu Peringatan di navigasi
menampilkan jumlah yang belum dibaca, diperbarui tiap menit.

## Pendekatan yang dipertimbangkan

- Hanya di aplikasi (dipilih): tanpa layanan luar dan tanpa kunci rahasia.
- Aplikasi dan Telegram: langsung ke HP, tetapi butuh token bot dan data lewat server Telegram. Bisa
  ditambahkan kemudian di atas tabel `alerts`.
