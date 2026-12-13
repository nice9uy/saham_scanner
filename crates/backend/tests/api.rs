mod common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use common::*;
use serde_json::json;
use shared::*;
use sqlx::PgPool;

fn close_gt_zero() -> serde_json::Value {
    json!({"conditions": [{"left": {"source": {"indicator": {"kind": "close"}}},
                           "cmp": {"op": "gt"},
                           "right": {"source": {"constant": 0.0}}}]})
}

async fn app_with_data(pool: PgPool) -> TestApp {
    seed_stock(&pool, "AAAA", "Alpha Tbk", &rising_bars(30, 100.0)).await;
    seed_stock(&pool, "BBBB", "Beta Tbk", &rising_bars(30, 200.0)).await;
    let state = state(pool, FakeSource::default());
    state.cache.reload(&state.pool, 300).await.unwrap();
    TestApp::new(state)
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn scan_503_when_cache_empty(pool: PgPool) {
    let app = TestApp::new(state(pool, FakeSource::default()));
    let (status, err): (_, ApiError) = app.json(Method::POST, "/api/scan", Some(close_gt_zero())).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err.error, "unavailable");
    let (status, _) = app.request(Method::GET, "/api/market/summary", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn scan_returns_results_after_cache_reload(pool: PgPool) {
    let app = app_with_data(pool).await;
    let (status, result): (_, ScanResultDto) = app.json(Method::POST, "/api/scan", Some(close_gt_zero())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result.total_matched, 2);
    assert_eq!(result.rows[0].ticker, "BBBB", "default urut nilai transaksi terbesar");
    assert_eq!(result.rows[0].name, "Beta Tbk");

    let (status, presets): (_, Vec<PresetDto>) = app.json(Method::GET, "/api/presets", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(presets.len(), 14);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn scan_invalid_rules_400(pool: PgPool) {
    let app = app_with_data(pool).await;
    let (status, err): (_, ApiError) = app.json(Method::POST, "/api/scan", Some(json!({"conditions": []}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(err.message.contains("Minimal"));
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn stocks_search_detail_and_candles(pool: PgPool) {
    let app = app_with_data(pool).await;
    let (_, list): (_, Vec<StockDto>) = app.json(Method::GET, "/api/stocks?q=alp", None).await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].ticker, "AAAA");

    let (status, detail): (_, StockDetailDto) = app.json(Method::GET, "/api/stocks/aaaa", None).await;
    assert_eq!(status, StatusCode::OK);
    let stats = detail.stats.unwrap();
    assert_eq!(stats.close, 129.0);
    assert!(stats.change_1m.is_some());
    assert!(detail.signal.is_some(), "detail saham menyertakan rating sinyal");
    let risk = detail.risk.expect("detail saham menyertakan peringatan risiko");
    assert!(risk.stop_loss.is_some() && risk.atr_14.is_some());

    let (status, _) = app.request(Method::GET, "/api/stocks/ZZZZ", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, candles): (_, CandlesDto) =
        app.json(Method::GET, "/api/stocks/AAAA/candles?range=3m&indicators=sma:5,bb:20:20,macd:12:26:9", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(candles.candles.len(), 30);
    assert_eq!(candles.series.len(), 7);
    assert!(candles.series.iter().all(|s| s.values.len() == 30));
    assert_eq!(candles.series[0].values[29], Some(127.0));
    assert_eq!(candles.candles[29].date, "2024-01-30");

    let (_, flow): (_, CandlesDto) =
        app.json(Method::GET, "/api/stocks/AAAA/candles?indicators=obv,ad,cmf:20,mfi:14,rvol:20", None).await;
    assert_eq!(flow.series.len(), 5);

    let (status, _) = app.request(Method::GET, "/api/stocks/AAAA/candles?indicators=foo:1", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = app.request(Method::GET, "/api/stocks/AAAA/candles?range=2y", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn watchlist_crud_and_scan_filter(pool: PgPool) {
    let app = app_with_data(pool).await;
    let (status, wl): (_, WatchlistDto) =
        app.json(Method::POST, "/api/watchlists", Some(json!({"name": "Favorit"}))).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = app.request(Method::POST, &format!("/api/watchlists/{}/items/aaaa", wl.id), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = app.request(Method::POST, &format!("/api/watchlists/{}/items/ZZZZ", wl.id), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (_, lists): (_, Vec<WatchlistDto>) = app.json(Method::GET, "/api/watchlists", None).await;
    assert_eq!(lists[0].items.len(), 1);
    assert_eq!(lists[0].items[0].close, Some(129.0));
    assert!(lists[0].items[0].change_pct.is_some());

    let (status, _) = app.request(Method::POST, "/api/watchlists", Some(json!({"name": "Favorit"}))).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let mut req = close_gt_zero();
    req["universe"] = json!({"watchlist_id": wl.id});
    let (_, result): (_, ScanResultDto) = app.json(Method::POST, "/api/scan", Some(req)).await;
    assert_eq!(result.rows.iter().map(|r| r.ticker.as_str()).collect::<Vec<_>>(), ["AAAA"]);

    let (status, _) = app.request(Method::DELETE, &format!("/api/watchlists/{}/items/AAAA", wl.id), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = app.request(Method::DELETE, &format!("/api/watchlists/{}", wl.id), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = app.request(Method::POST, &format!("/api/watchlists/{}/items/AAAA", wl.id), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let mut req = close_gt_zero();
    req["universe"] = json!({"watchlist_id": wl.id});
    let (status, _) = app.request(Method::POST, "/api/scan", Some(req)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn saved_scans_crud(pool: PgPool) {
    let app = app_with_data(pool).await;
    let body = json!({"name": "Close positif", "rules": close_gt_zero()});
    let (status, saved): (_, SavedScanDto) = app.json(Method::POST, "/api/scans", Some(body.clone())).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = app.request(Method::POST, "/api/scans", Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let (_, list): (_, Vec<SavedScanDto>) = app.json(Method::GET, "/api/scans", None).await;
    assert_eq!(list.len(), 1);

    let updated = json!({"name": "Diubah", "rules": close_gt_zero()});
    let (status, s): (_, SavedScanDto) = app.json(Method::PUT, &format!("/api/scans/{}", saved.id), Some(updated.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(s.name, "Diubah");
    let (status, _) = app.request(Method::PUT, "/api/scans/9999", Some(updated)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let invalid = json!({"name": "Rusak", "rules": {"conditions": []}});
    let (status, _) = app.request(Method::POST, "/api/scans", Some(invalid)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = app.request(Method::DELETE, &format!("/api/scans/{}", saved.id), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn market_summary_and_ingest_status(pool: PgPool) {
    let app = app_with_data(pool).await;
    let (status, summary): (_, MarketSummaryDto) = app.json(Method::GET, "/api/market/summary", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(summary.advancers, 2);
    assert_eq!(summary.as_of, "2024-01-30");

    let (status, ingest): (_, IngestStatusDto) = app.json(Method::GET, "/api/ingest/status", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(ingest.current.is_none());
    assert!(ingest.history.is_empty());

    let (status, _) = app.request(Method::GET, "/api/tidak-ada", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn import_csv(pool: PgPool) {
    let app = TestApp::new(state(pool, FakeSource::default()));
    let boundary = "XBOUNDARY";
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"saham.csv\"\r\nContent-Type: text/csv\r\n\r\nKode,Nama Perusahaan\nBBCA,Bank Central Asia Tbk\nTLKM,Telkom Indonesia Tbk\n\r\n--{boundary}--\r\n"
    );
    let req = Request::builder()
        .method(Method::POST)
        .uri("/api/stocks/import")
        .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
        .body(Body::from(body))
        .unwrap();
    let (status, bytes) = app.send(req).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&bytes));
    let result: ImportResultDto = serde_json::from_slice(&bytes).unwrap();
    assert_eq!((result.inserted, result.updated), (2, 0));
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn backtest_needs_history_then_reports_all_levels(pool: PgPool) {
    // 30 bar: terlalu pendek untuk backtest (butuh > 200 bar per saham).
    let app = app_with_data(pool.clone()).await;
    let (status, _) = app.request(Method::GET, "/api/backtest", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);

    seed_stock(&pool, "LONG", "Long Tbk", &rising_bars(260, 2000.0)).await;
    let (status, dto): (_, BacktestDto) = app.json(Method::GET, "/api/backtest?liquid=false", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(dto.tickers, 1);
    assert!(!dto.liquid_only);
    assert_eq!(dto.rows.len(), 7, "6 rating + pembanding");
    assert!(dto.rows.iter().any(|r| r.level.is_none() && r.stats[0].count > 0));
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn backtest_is_recomputed_after_startup_fetches_ihsg(pool: PgPool) {
    use backend::db::index_prices;
    // Tren naik bergelombang: setiap koreksi kecil selesai, MACD memotong naik dan muncul Best Buy baru.
    let days = 400;
    let wavy = (0..days).map(|i| 2000.0 + 3.0 * i as f64 + 60.0 * (i as f64 * 0.16).sin());
    seed_stock(&pool, "WAVE", "Wave Tbk", &bars_from(wavy)).await;
    // IHSG turun terus: selalu di bawah SMA 50, jadi semua Best Buy harus dibatalkan.
    let falling = bars_from((0..days).map(|i| 9000.0 - i as f64));
    let app = TestApp::new(state(pool.clone(), FakeSource::default().with_index(falling)));
    let best_buys = || async {
        let (status, dto): (_, BacktestDto) = app.json(Method::GET, "/api/backtest?liquid=false", None).await;
        assert_eq!(status, StatusCode::OK);
        dto.rows.iter().find(|r| r.level == Some(SignalLevel::BestBuy)).unwrap().stats[0].count
    };

    // Backtest diminta sebelum data IHSG selesai diambil saat start.
    assert!(best_buys().await > 0, "tanpa IHSG, Best Buy tidak dibatasi kondisi pasar");
    backend::ingest::ensure_index(&app.state);

    let mut last = usize::MAX;
    for _ in 0..50 {
        last = best_buys().await;
        if last == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(index_prices::last_date(&pool, index_prices::IHSG).await.unwrap().is_some(), "IHSG tersimpan");
    assert_eq!(last, 0, "hasil lama dari sebelum IHSG masuk masih dipakai");
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn strategy_tests_scanner_rules_on_history(pool: PgPool) {
    let app = app_with_data(pool.clone()).await;
    let run = |body: serde_json::Value| app.request(Method::POST, "/api/strategy", Some(body));
    assert_eq!(run(close_gt_zero()).await.0, StatusCode::SERVICE_UNAVAILABLE, "30 bar terlalu pendek");

    // UPUP melewati 2.230 sekali, di hari ke-231; FLAT tidak pernah.
    seed_stock(&pool, "UPUP", "Up Tbk", &rising_bars(260, 2000.0)).await;
    seed_stock(&pool, "FLAT", "Flat Tbk", &bars_from(vec![1000.0; 260])).await;
    let mut rule = close_gt_zero();
    rule["conditions"][0]["right"]["source"]["constant"] = json!(2230.0);
    let (status, body) = run(rule.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let d: StrategyDto = serde_json::from_slice(&body).unwrap();
    assert_eq!((d.tickers, d.all[0].stats.count), (2, 1));
    assert!(d.all[0].edge.unwrap() > 0.0);

    // Watchlist berisi FLAT saja: tidak ada sinyal. Watchlist yang tidak ada: 404.
    let (_, w): (_, WatchlistDto) = app.json(Method::POST, "/api/watchlists", Some(json!({"name": "Datar"}))).await;
    app.request(Method::POST, &format!("/api/watchlists/{}/items/FLAT", w.id), None).await;
    rule["universe"] = json!({"watchlist_id": w.id});
    let d: StrategyDto = serde_json::from_slice(&run(rule.clone()).await.1).unwrap();
    assert_eq!((d.tickers, d.all[0].stats.count), (1, 0));
    rule["universe"] = json!({"watchlist_id": 999});
    assert_eq!(run(rule.clone()).await.0, StatusCode::NOT_FOUND);

    rule["universe"] = json!({"quality": ["healthy"]});
    let (status, body) = run(rule).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(String::from_utf8_lossy(&body).contains("fundamental"));
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn simulation_runs_rules_with_limited_capital(pool: PgPool) {
    let app = app_with_data(pool.clone()).await;
    let body = |rules: serde_json::Value, capital: f64| {
        json!({"rules": rules, "capital": capital, "max_positions": 2, "exit": {"kind": "hold", "days": 20}})
    };
    let run = |b: serde_json::Value| app.request(Method::POST, "/api/simulation", Some(b));
    assert_eq!(run(body(close_gt_zero(), 1e8)).await.0, StatusCode::SERVICE_UNAVAILABLE, "30 bar terlalu pendek");

    // UPUP melewati 2.230 sekali, di hari ke-231 (2024-08-19), dan dibeli keesokan harinya.
    seed_stock(&pool, "UPUP", "Up Tbk", &rising_bars(260, 2000.0)).await;
    let mut rule = close_gt_zero();
    rule["conditions"][0]["right"]["source"]["constant"] = json!(2230.0);
    let (status, bytes) = run(body(rule.clone(), 1e8)).await;
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&bytes));
    let d: SimulationDto = serde_json::from_slice(&bytes).unwrap();
    assert_eq!((d.signals, d.trades.len()), (1, 1));
    assert_eq!(d.trades[0].ticker, "UPUP");
    assert_eq!(d.trades[0].entry_date, "2024-08-20", "hari ke-232");
    assert!(d.final_equity > 1e8);
    assert_eq!(d.curve.len(), 60, "hari ke-200 sampai 259");

    let (status, bytes) = run(body(rule, 10.0)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(String::from_utf8_lossy(&bytes).contains("Modal"));
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn brief_summarizes_market(pool: PgPool) {
    let app = TestApp::new(state(pool.clone(), FakeSource::default()));
    let (status, _) = app.request(Method::GET, "/api/brief", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "belum ada data");

    let app = app_with_data(pool).await;
    let (status, dto): (_, BriefDto) = app.json(Method::GET, "/api/brief", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(dto.headline.contains("Best Buy"), "{}", dto.headline);
    assert_eq!(dto.sections.first().unwrap().title, "Kondisi pasar");
    assert_eq!(dto.sections.last().unwrap().title, "Catatan");
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn fundamentals_feed_quality_detail_and_scan_filter(pool: PgPool) {
    use scanner_core::quality::Fundamentals;
    let app = app_with_data(pool.clone()).await;
    let f = |eps, bv| Fundamentals { eps: Some(eps), book_value: Some(bv), dividend_yield: None, market_cap: None };
    let rows = vec![("AAAA".to_string(), f(20.0, 100.0)), ("BBBB".to_string(), f(-1.0, 50.0)), ("NOPE".to_string(), f(1.0, 1.0))];
    assert_eq!(backend::db::fundamentals::upsert_many(&pool, &rows).await.unwrap(), 2, "emiten tak dikenal dilewati");
    app.state.cache.reload(&pool, 300).await.unwrap();

    let (_, d): (_, StockDetailDto) = app.json(Method::GET, "/api/stocks/AAAA", None).await;
    let q = d.quality.unwrap();
    // ROE 20% (+2) dan PER sama dengan median pasar (+1).
    assert_eq!((q.level, q.score), (Some(QualityLevel::Healthy), 3));
    let (_, d): (_, StockDetailDto) = app.json(Method::GET, "/api/stocks/BBBB", None).await;
    assert_eq!(d.quality.unwrap().level, Some(QualityLevel::Poor));

    let (status, r): (_, ScanResultDto) =
        app.json(Method::POST, "/api/scan", Some(json!({"conditions": [], "universe": {"quality": ["healthy"]}}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(r.rows.iter().map(|r| r.ticker.as_str()).collect::<Vec<_>>(), ["AAAA"]);
    assert_eq!(r.rows[0].quality, Some(QualityLevel::Healthy));
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn server_status_reports_machine_and_database(pool: PgPool) {
    let app = app_with_data(pool).await;
    let (status, s): (_, ServerStatusDto) = app.json(Method::GET, "/api/server", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(s.cpu.cores >= 1);
    assert!(s.memory.total > 0 && s.memory.app_rss > 0);
    assert!(s.disks.first().is_some_and(|d| d.total > 0));
    assert!(s.database.size > 0 && s.database.tables.iter().any(|t| t.name == "daily_prices"));
    assert_eq!((s.cache.stocks, s.cache.bars), (2, 60));
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn win_rates_are_stored_and_filterable(pool: PgPool) {
    let app = app_with_data(pool.clone()).await;
    let rows = std::collections::HashMap::from([
        ("AAAA".to_string(), WinRateDto { signals: 10, wins: 7, avg_return: 2.5 }),
        ("BBBB".to_string(), WinRateDto { signals: 3, wins: 3, avg_return: 5.0 }),
    ]);
    assert_eq!(backend::db::win_rates::replace_all(&pool, &rows).await.unwrap(), 2);
    app.state.cache.reload(&pool, 300).await.unwrap();

    let (_, d): (_, StockDetailDto) = app.json(Method::GET, "/api/stocks/AAAA", None).await;
    assert_eq!(d.win_rate.map(|w| (w.signals, w.wins)), Some((10, 7)));
    // BBBB 3/3 = 100%, tapi kurang dari 5 sinyal: tidak lolos filter.
    let (status, r): (_, ScanResultDto) =
        app.json(Method::POST, "/api/scan", Some(json!({"conditions": [], "universe": {"min_win_rate": 60.0}}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(r.rows.iter().map(|r| r.ticker.as_str()).collect::<Vec<_>>(), ["AAAA"]);

    // Perhitungan dari riwayat harga (30 bar: terlalu pendek untuk sinyal) mengosongkan tabel.
    backend::ingest::refresh_win_rates(&pool).await.unwrap();
    assert!(backend::db::win_rates::load(&pool).await.unwrap().is_empty());
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn login_protects_api(pool: PgPool) {
    use backend::config::Config;
    use tower::ServiceExt;
    let mut config = Config::for_tests("");
    config.auth_enabled = true;
    let app = TestApp::new(backend::AppState::new(pool.clone(), std::sync::Arc::new(FakeSource::default()), config));
    let get = |uri: &str, cookie: Option<&str>| {
        let mut b = Request::builder().method(Method::GET).uri(uri);
        if let Some(c) = cookie {
            b = b.header(header::COOKIE, c);
        }
        b.body(Body::empty()).unwrap()
    };
    let login = |user: &str, pass: &str| {
        Request::builder()
            .method(Method::POST)
            .uri("/api/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({"username": user, "password": pass}).to_string()))
            .unwrap()
    };

    // Belum ada akun: API terkunci, status memberi tahu.
    let (status, _) = app.send(get("/api/watchlists", None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, body) = app.send(get("/api/auth/status", None)).await;
    assert_eq!(status, StatusCode::OK);
    let s: AuthStatusDto = serde_json::from_slice(&body).unwrap();
    assert_eq!((s.user, s.has_users, s.auth_enabled), (None, false, true));
    assert_eq!(app.send(get("/api/health", None)).await.0, StatusCode::OK);

    // Akun dibuat seperti oleh scripts/create-superuser.sh.
    let hash = backend::auth::hash_password("rahasia123").unwrap();
    assert!(backend::db::users::upsert_superuser(&pool, "admin", &hash).await.unwrap());

    assert_eq!(app.send(login("admin", "salah-sekali")).await.0, StatusCode::BAD_REQUEST);
    let resp = app.router().clone().oneshot(login("admin", "rahasia123")).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let set_cookie = resp.headers()[header::SET_COOKIE].to_str().unwrap().to_string();
    assert!(set_cookie.contains("HttpOnly") && set_cookie.contains("SameSite=Strict"));
    let cookie = set_cookie.split(';').next().unwrap().to_string();

    assert_eq!(app.send(get("/api/watchlists", Some(&cookie))).await.0, StatusCode::OK);
    let (_, body) = app.send(get("/api/auth/status", Some(&cookie))).await;
    let s: AuthStatusDto = serde_json::from_slice(&body).unwrap();
    assert_eq!(s.user.as_deref(), Some("admin"));

    // Reset password lewat script mengeluarkan semua sesi.
    let hash = backend::auth::hash_password("rahasia-baru").unwrap();
    assert!(!backend::db::users::upsert_superuser(&pool, "admin", &hash).await.unwrap());
    assert_eq!(app.send(get("/api/watchlists", Some(&cookie))).await.0, StatusCode::UNAUTHORIZED);

    // Logout menghapus sesi.
    let resp = app.router().clone().oneshot(login("admin", "rahasia-baru")).await.unwrap();
    let cookie = resp.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();
    let logout = Request::builder().method(Method::POST).uri("/api/auth/logout").header(header::COOKIE, &cookie).body(Body::empty()).unwrap();
    assert_eq!(app.send(logout).await.0, StatusCode::OK);
    assert_eq!(app.send(get("/api/watchlists", Some(&cookie))).await.0, StatusCode::UNAUTHORIZED);

    // 5 kali gagal: terkunci, bahkan dengan password yang benar.
    for _ in 0..5 {
        app.send(login("admin", "tebakan-salah")).await;
    }
    assert_eq!(app.send(login("admin", "rahasia-baru")).await.0, StatusCode::TOO_MANY_REQUESTS);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn user_management_rules(pool: PgPool) {
    use backend::config::Config;
    use tower::ServiceExt;
    let mut config = Config::for_tests("");
    config.auth_enabled = true;
    let app = TestApp::new(backend::AppState::new(pool.clone(), std::sync::Arc::new(FakeSource::default()), config));
    let hash = backend::auth::hash_password("admin-pass").unwrap();
    backend::db::users::upsert_superuser(&pool, "admin", &hash).await.unwrap();

    let req = |method: Method, uri: &str, cookie: &str, body: Option<serde_json::Value>| {
        let b = Request::builder().method(method).uri(uri).header(header::COOKIE, cookie);
        match body {
            Some(j) => b.header(header::CONTENT_TYPE, "application/json").body(Body::from(j.to_string())).unwrap(),
            None => b.body(Body::empty()).unwrap(),
        }
    };
    let login = |user: &str, pass: &str| {
        let app = app.router().clone();
        let body = json!({"username": user, "password": pass}).to_string();
        async move {
            let r = Request::builder()
                .method(Method::POST)
                .uri("/api/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body))
                .unwrap();
            let resp = app.oneshot(r).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "login {}", resp.status());
            resp.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string()
        }
    };
    let admin = login("admin", "admin-pass").await;

    // Superuser menambah pengguna biasa; nama ganda ditolak.
    let (s, _) = app.send(req(Method::POST, "/api/users", &admin, Some(json!({"username": "budi", "password": "budi-pass"})))).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, _) = app.send(req(Method::POST, "/api/users", &admin, Some(json!({"username": "budi", "password": "lainnya123"})))).await;
    assert_eq!(s, StatusCode::CONFLICT);

    // Pengguna biasa hanya melihat dirinya dan tidak bisa mengelola pengguna.
    let budi = login("budi", "budi-pass").await;
    let (_, body) = app.send(req(Method::GET, "/api/users", &budi, None)).await;
    let list: Vec<UserDto> = serde_json::from_slice(&body).unwrap();
    assert_eq!(list.iter().map(|u| u.username.as_str()).collect::<Vec<_>>(), ["budi"]);
    let (s, _) = app.send(req(Method::POST, "/api/users", &budi, Some(json!({"username": "eve", "password": "eve-pass1"})))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Ganti password sendiri: password lama wajib benar; sesi yang dipakai tetap berlaku.
    let (s, _) = app.send(req(Method::POST, "/api/users/me/password", &budi, Some(json!({"current": "salah", "new": "budi-baru1"})))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = app.send(req(Method::POST, "/api/users/me/password", &budi, Some(json!({"current": "budi-pass", "new": "budi-baru1"})))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(app.send(req(Method::GET, "/api/users", &budi, None)).await.0, StatusCode::OK);

    // Superuser mereset password budi: sesi budi keluar.
    let (_, body) = app.send(req(Method::GET, "/api/users", &admin, None)).await;
    let list: Vec<UserDto> = serde_json::from_slice(&body).unwrap();
    let (budi_id, admin_id) = (list.iter().find(|u| u.username == "budi").unwrap().id, list.iter().find(|u| u.username == "admin").unwrap().id);
    let (s, _) = app.send(req(Method::PUT, &format!("/api/users/{budi_id}/password"), &admin, Some(json!({"password": "dari-admin1"})))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(app.send(req(Method::GET, "/api/users", &budi, None)).await.0, StatusCode::UNAUTHORIZED);

    // Tidak bisa menghapus diri sendiri; pengguna lain bisa.
    assert_eq!(app.send(req(Method::DELETE, &format!("/api/users/{admin_id}"), &admin, None)).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(app.send(req(Method::DELETE, &format!("/api/users/{budi_id}"), &admin, None)).await.0, StatusCode::NO_CONTENT);
    let (_, body) = app.send(req(Method::GET, "/api/auth/status", &admin, None)).await;
    let s: AuthStatusDto = serde_json::from_slice(&body).unwrap();
    assert!(s.is_superuser);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn ready_without_login_only_after_prices_are_loaded(pool: PgPool) {
    let mut config = backend::config::Config::for_tests("");
    config.auth_enabled = true;
    let app = TestApp::new(backend::AppState::new(pool.clone(), std::sync::Arc::new(FakeSource::default()), config));

    let (status, e): (_, ApiError) = app.json(Method::GET, "/api/ready", None).await;
    assert_eq!((status, e.error.as_str()), (StatusCode::SERVICE_UNAVAILABLE, "unavailable"));

    // Update sedang berjalan: kode berbeda, supaya prod.sh tahu masih perlu menunggu.
    let guard = app.state.ingest.try_begin().unwrap();
    let (status, e): (_, ApiError) = app.json(Method::GET, "/api/ready", None).await;
    assert_eq!((status, e.error.as_str()), (StatusCode::SERVICE_UNAVAILABLE, "loading"));
    assert!(e.message.contains("0/0"), "{}", e.message);
    drop(guard);

    seed_stock(&pool, "AAAA", "Alpha Tbk", &rising_bars(30, 100.0)).await;
    app.state.cache.reload(&pool, 300).await.unwrap();
    assert_eq!(app.request(Method::GET, "/api/ready", None).await.0, StatusCode::OK);
}

/// Menunggu `/api/ready`, lalu mengembalikan jumlah saham di cache saat itu.
async fn stocks_loaded_when_ready(app: &TestApp) -> usize {
    for _ in 0..200 {
        if app.request(Method::GET, "/api/ready", None).await.0 == StatusCode::OK {
            return app.state.cache.snapshot().unwrap().last.len();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("tidak pernah siap");
}

fn fetched(bars: Vec<backend::db::prices::PriceBar>) -> Vec<Result<backend::ingest::Fetched, backend::ingest::FetchError>> {
    vec![Ok(backend::ingest::Fetched { name: None, bars })]
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn first_start_is_ready_only_after_every_stock_is_loaded(pool: PgPool) {
    use std::time::Duration;
    seed_stock(&pool, "FAST", "Fast Tbk", &[]).await;
    seed_stock(&pool, "SLOW", "Slow Tbk", &[]).await;
    // Data fundamental tiba setelah FAST tersimpan, tapi sebelum SLOW selesai diunduh.
    let source = FakeSource::default()
        .with("FAST", fetched(rising_bars(30, 100.0)))
        .with("SLOW", fetched(rising_bars(30, 100.0)))
        .with_delay(FUNDAMENTALS, Duration::from_millis(500))
        .with_delay("SLOW", Duration::from_millis(1500));
    let app = TestApp::new(state(pool, source));
    backend::ingest::prepare(&app.state).await.unwrap();
    assert_eq!(stocks_loaded_when_ready(&app).await, 2, "siap sebelum semua saham dimuat");
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn interrupted_first_download_is_resumed_on_start(pool: PgPool) {
    // Server mati di tengah backfill: DONE sudah tersimpan, LEFT belum.
    seed_stock(&pool, "DONE", "Done Tbk", &rising_bars(30, 100.0)).await;
    seed_stock(&pool, "LEFT", "Left Tbk", &[]).await;
    backend::db::ingest_runs::start(&pool, "backfill").await.unwrap();

    let source = FakeSource::default().with("DONE", fetched(vec![])).with("LEFT", fetched(rising_bars(30, 200.0)));
    let app = TestApp::new(state(pool, source));
    backend::ingest::prepare(&app.state).await.unwrap();
    assert_eq!(stocks_loaded_when_ready(&app).await, 2, "unduhan yang terputus tidak dilanjutkan");
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn ingest_history_rows_can_be_deleted(pool: PgPool) {
    use backend::db::ingest_runs;
    let app = TestApp::new(state(pool.clone(), FakeSource::default()));
    let done = ingest_runs::start(&pool, "manual").await.unwrap();
    ingest_runs::finish(&pool, done, "success", 10, &[], None).await.unwrap();
    let running = ingest_runs::start(&pool, "schedule").await.unwrap();

    assert_eq!(app.request(Method::DELETE, &format!("/api/ingest/runs/{running}"), None).await.0, StatusCode::CONFLICT);
    assert_eq!(app.request(Method::DELETE, &format!("/api/ingest/runs/{done}"), None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(app.request(Method::DELETE, &format!("/api/ingest/runs/{done}"), None).await.0, StatusCode::NOT_FOUND);
    let ids: Vec<i64> = ingest_runs::recent(&pool, 10).await.unwrap().into_iter().map(|r| r.id).collect();
    assert_eq!(ids, [running]);
}

fn trade(ticker: &str, side: &str, on: u64, lots: i32, price: f64) -> Option<serde_json::Value> {
    Some(json!({"ticker": ticker, "side": side, "date": day(on).to_string(), "lots": lots, "price": price}))
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn portfolio_records_trades_and_follows_splits(pool: PgPool) {
    let app = app_with_data(pool.clone()).await;
    let (status, p): (_, PortfolioDto) = app.json(Method::GET, "/api/portfolio", None).await;
    assert_eq!((status, p), (StatusCode::OK, PortfolioDto::default()));

    let (status, p): (_, PortfolioDto) = app.json(Method::POST, "/api/portfolio/trades", trade("aaaa", "buy", 5, 10, 105.0)).await;
    assert_eq!(status, StatusCode::CREATED);
    let pos = &p.positions[0];
    assert_eq!((pos.ticker.as_str(), pos.name.as_str(), pos.shares, pos.avg_price, pos.close), ("AAAA", "Alpha Tbk", 1000.0, 105.0, 129.0));
    let buy = p.trades[0].id;

    // Penjualan melebihi yang dimiliki, dan pembelian yang sudah dipakai penjualan.
    let (status, err): (_, ApiError) = app.json(Method::POST, "/api/portfolio/trades", trade("AAAA", "sell", 10, 11, 110.0)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(err.message.contains("melebihi"), "{}", err.message);
    let (status, p): (_, PortfolioDto) = app.json(Method::POST, "/api/portfolio/trades", trade("AAAA", "sell", 10, 4, 110.0)).await;
    assert_eq!((status, p.positions[0].shares), (StatusCode::CREATED, 600.0));
    assert!(p.realized > 0.0);
    let sell = p.trades[0].id;
    let (status, _) = app.request(Method::DELETE, &format!("/api/portfolio/trades/{buy}"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Split 1:2: sumber data menyesuaikan seluruh harga lama.
    let halved = bars_from((0..30).map(|i| (100.0 + f64::from(i)) / 2.0));
    backend::db::prices::upsert_bars(&pool, "AAAA", &halved).await.unwrap();
    let (_, p): (_, PortfolioDto) = app.json(Method::GET, "/api/portfolio", None).await;
    let pos = &p.positions[0];
    assert_eq!((pos.shares, pos.avg_price, pos.close, pos.split_adjusted), (1200.0, 52.5, 64.5, true));

    let (status, p): (_, PortfolioDto) = app.json(Method::DELETE, &format!("/api/portfolio/trades/{sell}"), None).await;
    assert_eq!((status, p.positions[0].shares), (StatusCode::OK, 2000.0));
    let (status, _) = app.request(Method::DELETE, &format!("/api/portfolio/trades/{sell}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, plan): (_, TradePlanDto) = app.json(Method::GET, "/api/portfolio/plan/bbbb", None).await;
    assert_eq!((status, plan.ticker.as_str(), plan.name.as_str(), plan.price), (StatusCode::OK, "BBBB", "Beta Tbk", 229.0));
    assert!(plan.stop_distance.is_some() && plan.avg_value.is_some());
    assert_eq!(app.request(Method::GET, "/api/portfolio/plan/ZZZZ", None).await.0, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn portfolio_rejects_impossible_trades(pool: PgPool) {
    let app = app_with_data(pool.clone()).await;
    seed_stock(&pool, "KOSO", "Tanpa Harga Tbk", &[]).await;
    let post = async |body| app.json::<ApiError>(Method::POST, "/api/portfolio/trades", body).await;
    assert_eq!(post(trade("ZZZZ", "buy", 5, 1, 105.0)).await.0, StatusCode::NOT_FOUND);
    assert_eq!(post(trade("KOSO", "buy", 5, 1, 105.0)).await.0, StatusCode::BAD_REQUEST);
    for (lots, price) in [(0, 105.0), (-1, 105.0), (1, 0.0), (1, -5.0)] {
        assert_eq!(post(trade("AAAA", "buy", 5, lots, price)).await.0, StatusCode::BAD_REQUEST, "{lots} {price}");
    }
    // Harga sebelum split dimasukkan setelah split: jauh dari rentang hari itu.
    let (status, err) = post(trade("AAAA", "buy", 5, 1, 525.0)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(err.message.contains("104") && err.message.contains("split"), "{}", err.message);
    let body = |date: &str| Some(json!({"ticker": "AAAA", "side": "buy", "date": date, "lots": 1, "price": 105.0}));
    for date in ["2999-01-01", "kemarin", "1980-01-01"] {
        assert_eq!(post(body(date)).await.0, StatusCode::BAD_REQUEST, "{date}");
    }
    let (_, p): (_, PortfolioDto) = app.json(Method::GET, "/api/portfolio", None).await;
    assert!(p.trades.is_empty());
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn portfolio_is_private_to_each_user(pool: PgPool) {
    let hash = backend::auth::hash_password("rahasia-123").unwrap();
    seed_stock(&pool, "AAAA", "Alpha Tbk", &rising_bars(30, 100.0)).await;
    let mut config = backend::config::Config::for_tests("");
    config.auth_enabled = true;
    let app = TestApp::new(backend::AppState::new(pool.clone(), std::sync::Arc::new(FakeSource::default()), config));
    let mut sessions = vec![];
    for name in ["admin", "budi"] {
        backend::db::users::create_with_role(&pool, name, &hash, name == "admin").await.unwrap();
        let id: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = $1").bind(name).fetch_one(&pool).await.unwrap();
        let (token, token_hash) = backend::auth::new_token();
        backend::db::users::create_session(&pool, &token_hash, id, chrono::Utc::now() + chrono::Duration::days(1)).await.unwrap();
        sessions.push((id, format!("sid={token}")));
    }
    let send = async |method: Method, uri: &str, who: usize, body: Option<serde_json::Value>| {
        let req = Request::builder().method(method).uri(uri).header(header::COOKIE, &sessions[who].1).header(header::CONTENT_TYPE, "application/json");
        let (status, bytes) = app.send(req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap()).await;
        (status, serde_json::from_slice::<PortfolioDto>(&bytes).ok())
    };
    let (status, p) = send(Method::POST, "/api/portfolio/trades", 1, trade("AAAA", "buy", 5, 10, 105.0)).await;
    assert_eq!(status, StatusCode::CREATED);
    let id = p.unwrap().trades[0].id;

    // Superuser pun tidak bisa melihat atau menghapus transaksi orang lain.
    assert_eq!(send(Method::GET, "/api/portfolio", 0, None).await.1, Some(PortfolioDto::default()));
    assert_eq!(send(Method::DELETE, &format!("/api/portfolio/trades/{id}"), 0, None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(send(Method::GET, "/api/portfolio", 1, None).await.1.unwrap().trades.len(), 1);
    assert_eq!(app.request(Method::GET, "/api/portfolio", None).await.0, StatusCode::UNAUTHORIZED);

    // Menghapus pengguna ikut menghapus portofolionya.
    sqlx::query("DELETE FROM users WHERE id = $1").bind(sessions[1].0).execute(&pool).await.unwrap();
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM trades").fetch_one(&pool).await.unwrap(), 0);
}

fn close_above(level: f64) -> serde_json::Value {
    json!({"conditions": [{"left": {"source": {"indicator": {"kind": "close"}}},
                           "cmp": {"op": "gt"},
                           "right": {"source": {"constant": level}}}]})
}

/// Menjalankan update harian lewat jalur yang sama dengan jadwal, lalu menunggu sampai selesai.
async fn daily_update(state: &backend::AppState) {
    let before = state.ingest.version();
    backend::ingest::trigger(state, "manual").unwrap();
    for _ in 0..200 {
        if state.ingest.version() > before && state.ingest.progress().is_none() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("update tidak selesai");
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn alerts_report_new_scan_matches_after_daily_update(pool: PgPool) {
    seed_stock(&pool, "AAAA", "Alpha Tbk", &rising_bars(30, 100.0)).await;
    seed_stock(&pool, "BBBB", "Beta Tbk", &rising_bars(30, 200.0)).await;
    // Update berikutnya: AAAA melonjak ke atas 150, BBBB tetap di atasnya.
    let next = |close: f64| fetched(vec![bars_from((0..31).map(|i| if i == 30 { close } else { 0.0 }))[30].clone()]);
    let source = FakeSource::default().with("AAAA", next(160.0)).with("BBBB", next(231.0));
    let state = state(pool, source);
    state.cache.reload(&state.pool, 300).await.unwrap();
    let app = TestApp::new(state);

    let (_, scan): (_, SavedScanDto) =
        app.json(Method::POST, "/api/scans", Some(json!({"name": "Di atas 150", "rules": close_above(150.0)}))).await;
    assert_eq!(app.request(Method::PUT, &format!("/api/scans/{}/follow", scan.id), None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(app.request(Method::PUT, "/api/scans/9999/follow", None).await.0, StatusCode::NOT_FOUND);

    // Pemeriksaan pertama hanya mencatat hasil sekarang sebagai pembanding.
    backend::alerts::check(&app.state).await.unwrap();
    let (status, list): (_, AlertsDto) = app.json(Method::GET, "/api/alerts", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(list.alerts.is_empty(), "{:?}", list.alerts);
    assert_eq!(list.followed, [scan.id]);

    daily_update(&app.state).await;
    let (_, list): (_, AlertsDto) = app.json(Method::GET, "/api/alerts", None).await;
    assert_eq!(list.alerts.len(), 1, "{:?}", list.alerts);
    let a = &list.alerts[0];
    assert_eq!((a.kind, a.title.as_str(), a.tickers.clone(), a.read), (AlertKind::Scan, "Di atas 150", vec!["AAAA".to_string()], false));
    assert_eq!(a.date, day(30).to_string());
    assert_eq!(list.unread, 1);
    let (_, unread): (_, UnreadDto) = app.json(Method::GET, "/api/alerts/unread", None).await;
    assert_eq!(unread.unread, 1);

    // Data yang sama diperiksa lagi: tidak ada peringatan ganda.
    backend::alerts::check(&app.state).await.unwrap();
    assert_eq!(app.json::<AlertsDto>(Method::GET, "/api/alerts", None).await.1.alerts.len(), 1);

    // Aturan diubah: hasil barunya jadi pembanding, bukan saham baru.
    let (status, _) =
        app.request(Method::PUT, &format!("/api/scans/{}", scan.id), Some(json!({"name": "Semua", "rules": close_gt_zero()}))).await;
    assert_eq!(status, StatusCode::OK);
    backend::alerts::check(&app.state).await.unwrap();
    assert_eq!(app.json::<AlertsDto>(Method::GET, "/api/alerts", None).await.1.alerts.len(), 1);

    assert_eq!(app.request(Method::POST, "/api/alerts/read", None).await.0, StatusCode::NO_CONTENT);
    let (_, list): (_, AlertsDto) = app.json(Method::GET, "/api/alerts", None).await;
    assert_eq!((list.unread, list.alerts[0].read), (0, true));

    assert_eq!(app.request(Method::DELETE, &format!("/api/scans/{}/follow", scan.id), None).await.0, StatusCode::NO_CONTENT);
    assert!(app.json::<AlertsDto>(Method::GET, "/api/alerts", None).await.1.followed.is_empty());
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn alerts_warn_once_when_position_falls_below_stop(pool: PgPool) {
    let app = app_with_data(pool.clone()).await;
    let (status, _) = app.request(Method::POST, "/api/portfolio/trades", trade("AAAA", "buy", 5, 10, 105.0)).await;
    assert_eq!(status, StatusCode::CREATED);
    backend::alerts::check(&app.state).await.unwrap();
    assert!(app.json::<AlertsDto>(Method::GET, "/api/alerts", None).await.1.alerts.is_empty(), "posisi masih aman");

    // Harga jatuh jauh di bawah trailing stop.
    let crash = bars_from((0..31).map(|i| if i == 30 { 60.0 } else { 100.0 + f64::from(i) }));
    backend::db::prices::upsert_bars(&pool, "AAAA", &crash[30..]).await.unwrap();
    app.state.cache.reload(&pool, 300).await.unwrap();
    backend::alerts::check(&app.state).await.unwrap();
    backend::alerts::check(&app.state).await.unwrap();
    let (_, list): (_, AlertsDto) = app.json(Method::GET, "/api/alerts", None).await;
    assert_eq!(list.alerts.len(), 1, "{:?}", list.alerts);
    let a = &list.alerts[0];
    assert_eq!((a.kind, a.title.as_str(), a.tickers.clone()), (AlertKind::Exit, "AAAA", vec!["AAAA".to_string()]));
    assert!(a.message.contains("trailing stop"), "{}", a.message);
}

#[sqlx::test(migrator = "backend::MIGRATOR")]
async fn alerts_and_follows_are_private_to_each_user(pool: PgPool) {
    let hash = backend::auth::hash_password("rahasia-123").unwrap();
    seed_stock(&pool, "AAAA", "Alpha Tbk", &rising_bars(30, 100.0)).await;
    let mut config = backend::config::Config::for_tests("");
    config.auth_enabled = true;
    let state = backend::AppState::new(pool.clone(), std::sync::Arc::new(FakeSource::default()), config);
    state.cache.reload(&pool, 300).await.unwrap();
    let app = TestApp::new(state);
    let mut cookies = vec![];
    for name in ["admin", "budi"] {
        backend::db::users::create_with_role(&pool, name, &hash, name == "admin").await.unwrap();
        let id: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = $1").bind(name).fetch_one(&pool).await.unwrap();
        let (token, token_hash) = backend::auth::new_token();
        backend::db::users::create_session(&pool, &token_hash, id, chrono::Utc::now() + chrono::Duration::days(1)).await.unwrap();
        cookies.push(format!("sid={token}"));
    }
    let send = async |method: Method, uri: &str, who: usize, body: Option<serde_json::Value>| {
        let req = Request::builder().method(method).uri(uri).header(header::COOKIE, &cookies[who]).header(header::CONTENT_TYPE, "application/json");
        app.send(req.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap()).await
    };
    let (_, bytes) = send(Method::POST, "/api/scans", 0, Some(json!({"name": "Di atas 150", "rules": close_above(150.0)}))).await;
    let scan: SavedScanDto = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(send(Method::PUT, &format!("/api/scans/{}/follow", scan.id), 1, None).await.0, StatusCode::NO_CONTENT);
    backend::alerts::check(&app.state).await.unwrap();

    backend::db::prices::upsert_bars(&pool, "AAAA", &bars_from((0..31).map(|i| if i == 30 { 160.0 } else { 0.0 }))[30..]).await.unwrap();
    app.state.cache.reload(&pool, 300).await.unwrap();
    backend::alerts::check(&app.state).await.unwrap();

    let alerts = async |who: usize| serde_json::from_slice::<AlertsDto>(&send(Method::GET, "/api/alerts", who, None).await.1).unwrap();
    assert!(alerts(0).await.alerts.is_empty() && alerts(0).await.followed.is_empty(), "admin tidak mengikuti scan ini");
    assert_eq!(alerts(1).await.alerts.len(), 1);
    assert_eq!(send(Method::POST, "/api/alerts/read", 0, None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(alerts(1).await.unread, 1, "menandai dibaca hanya untuk akun sendiri");
    assert_eq!(app.request(Method::GET, "/api/alerts", None).await.0, StatusCode::UNAUTHORIZED);
}
