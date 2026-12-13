-- Peringatan setelah update data harian. `user_id` kosong hanya saat login dimatikan
-- (AUTH_ENABLED=0), sama seperti `trades`.

-- Scan tersimpan dipakai bersama; setiap akun memilih sendiri scan yang diikuti.
CREATE TABLE scan_follows (
    user_id     BIGINT REFERENCES users(id) ON DELETE CASCADE,
    scan_id     BIGINT NOT NULL REFERENCES saved_scans(id) ON DELETE CASCADE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX scan_follows_key ON scan_follows (COALESCE(user_id, 0), scan_id);

-- Hasil scan pada pemeriksaan terakhir, pembanding untuk mencari saham baru. Kosong (NULL) berarti
-- belum pernah diperiksa sejak dibuat atau sejak aturannya diubah.
ALTER TABLE saved_scans ADD COLUMN matches TEXT[];

-- Status posisi portofolio pada pemeriksaan terakhir ('exit', 'warn', 'hold').
CREATE TABLE position_states (
    user_id  BIGINT REFERENCES users(id) ON DELETE CASCADE,
    ticker   TEXT NOT NULL,
    status   TEXT NOT NULL CHECK (status IN ('exit', 'warn', 'hold'))
);
CREATE UNIQUE INDEX position_states_key ON position_states (COALESCE(user_id, 0), ticker);

CREATE TABLE alerts (
    id          BIGSERIAL PRIMARY KEY,
    user_id     BIGINT REFERENCES users(id) ON DELETE CASCADE,
    date        DATE NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('scan', 'exit', 'warn')),
    title       TEXT NOT NULL,
    message     TEXT NOT NULL,
    tickers     TEXT[] NOT NULL,
    read_at     TIMESTAMPTZ,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX alerts_user_idx ON alerts (user_id, id DESC);
