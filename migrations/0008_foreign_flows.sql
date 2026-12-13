-- Transaksi investor asing per saham per hari, dalam rupiah. Nilai rupiah tidak berubah oleh split
-- dan seragam untuk semua sumber; sumber yang hanya memberi jumlah lembar dikalikan harga penutupan.
CREATE TABLE foreign_flows (
    ticker      TEXT NOT NULL REFERENCES stocks(ticker) ON DELETE CASCADE,
    date        DATE NOT NULL,
    buy_value   DOUBLE PRECISION NOT NULL,
    sell_value  DOUBLE PRECISION NOT NULL,
    source      TEXT NOT NULL,
    PRIMARY KEY (ticker, date)
);
