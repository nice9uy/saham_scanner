-- Win rate kini melewati sinyal yang tidak bisa dibeli keesokan harinya (tidak ada transaksi atau
-- terkunci di auto reject atas). Tabel dikosongkan supaya dihitung ulang saat aplikasi start.
DELETE FROM win_rates;
