-- Transaksi portofolio, terpisah per pengguna. `user_id` kosong hanya saat login dimatikan
-- (AUTH_ENABLED=0).
CREATE TABLE trades (
    id          BIGSERIAL PRIMARY KEY,
    user_id     BIGINT REFERENCES users(id) ON DELETE CASCADE,
    ticker      TEXT NOT NULL REFERENCES stocks(ticker),
    side        TEXT NOT NULL CHECK (side IN ('buy', 'sell')),
    date        DATE NOT NULL,
    lots        INTEGER NOT NULL CHECK (lots > 0),
    price       DOUBLE PRECISION NOT NULL CHECK (price > 0),
    -- Penutupan pada tanggal acuan saat transaksi dicatat. Sumber data menyesuaikan harga lama setelah
    -- split, jadi perbandingan dengan harga sekarang di tanggal yang sama menunjukkan rasio splitnya.
    ref_date    DATE NOT NULL,
    ref_close   DOUBLE PRECISION NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX trades_user_idx ON trades (user_id);
