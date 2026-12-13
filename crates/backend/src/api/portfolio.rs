//! Portofolio pribadi. Setiap pengguna hanya bisa melihat dan mengubah transaksinya sendiri.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::NaiveDate;
use scanner_core::portfolio::{self, Trade, check_holdings};
use shared::{NewTradeDto, PortfolioDto, TradePlanDto};

use crate::AppState;
use crate::auth::CurrentUser;
use crate::db::{index_prices, prices, stocks, trades};
use crate::error::{ApiResult, AppError};
use crate::frame::{days_since_epoch, prices_frame};

/// `None` hanya saat login dimatikan; selain itu middleware selalu menyisipkan penggunanya.
type User = Option<Extension<CurrentUser>>;

fn user_id(user: &User) -> Option<i64> {
    user.as_ref().map(|Extension(u)| u.id)
}

/// Harga yang lebih jauh dari ini dari rentang hari itu hampir pasti salah ketik atau belum
/// disesuaikan dengan split. Longgar supaya harga IPO dan pasar negosiasi tetap bisa dicatat.
const PRICE_TOLERANCE: f64 = 1.5;
/// Rentang harga hanya diperiksa kalau bar acuannya sedekat ini dengan tanggal transaksi.
const REF_MAX_DAYS: i64 = 7;
const MAX_LOTS: i32 = 10_000_000;

pub(crate) async fn load(state: &AppState, user: Option<i64>) -> Result<PortfolioDto, AppError> {
    let trades = trades::list(&mut *state.pool.acquire().await?, user).await?;
    if trades.is_empty() {
        return Ok(PortfolioDto::default());
    }
    let mut tickers: Vec<String> = trades.iter().map(|t| t.ticker.clone()).collect();
    tickers.sort();
    tickers.dedup();
    let rows = prices::history_many(&state.pool, &tickers).await?;
    let ihsg: Vec<(i32, f64)> =
        index_prices::closes(&state.pool, index_prices::IHSG).await?.into_iter().map(|(d, c)| (days_since_epoch(d), c)).collect();
    let names = stocks::meta_map(&state.pool).await?.into_iter().map(|(t, m)| (t, m.name)).collect();
    let cache = state.cache.snapshot();
    let signals = cache
        .iter()
        .flat_map(|c| tickers.iter().filter_map(|t| c.annotations.signals.get(t).map(|s| (t.clone(), s.level))))
        .collect();
    let dto = tokio::task::spawn_blocking(move || -> Result<PortfolioDto, AppError> {
        let df = prices_frame(&rows).map_err(|e| AppError::Internal(e.into()))?;
        Ok(portfolio::portfolio(&trades, &df, &ihsg, &names, &signals)?)
    })
    .await??;
    Ok(dto)
}

pub async fn get(State(state): State<AppState>, user: User) -> ApiResult<PortfolioDto> {
    Ok(Json(load(&state, user_id(&user)).await?))
}

fn parse_date(date: &str, today: NaiveDate) -> Result<NaiveDate, AppError> {
    let d: NaiveDate = date.trim().parse().map_err(|_| AppError::BadRequest("Tanggal harus berformat YYYY-MM-DD".into()))?;
    if d > today {
        return Err(AppError::BadRequest("Tanggal transaksi belum terjadi".into()));
    }
    if d < NaiveDate::from_ymd_opt(1990, 1, 1).expect("tanggal valid") {
        return Err(AppError::BadRequest("Tanggal transaksi terlalu lama".into()));
    }
    Ok(d)
}

pub async fn create(
    State(state): State<AppState>,
    user: User,
    Json(body): Json<NewTradeDto>,
) -> Result<(StatusCode, Json<PortfolioDto>), AppError> {
    let user = user_id(&user);
    if !(1..=MAX_LOTS).contains(&body.lots) {
        return Err(AppError::BadRequest("Jumlah lot minimal 1".into()));
    }
    if !(body.price.is_finite() && body.price > 0.0) {
        return Err(AppError::BadRequest("Harga harus lebih dari 0".into()));
    }
    let date = parse_date(&body.date, state.run_options().today)?;
    let stock = stocks::get(&state.pool, body.ticker.trim())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("Saham {} tidak ditemukan", body.ticker.trim().to_uppercase())))?;

    let mut tx = state.pool.begin().await?;
    trades::lock(&mut tx, user).await?;
    let reference = trades::ref_bar(&mut tx, &stock.ticker, date)
        .await?
        .ok_or_else(|| AppError::BadRequest(format!("Belum ada data harga untuk {}", stock.ticker)))?;
    let in_range = body.price >= reference.low / PRICE_TOLERANCE && body.price <= reference.high * PRICE_TOLERANCE;
    if (reference.date - date).num_days().abs() <= REF_MAX_DAYS && !in_range {
        return Err(AppError::BadRequest(format!(
            "Harga {} jauh dari harga {} pada {} (Rp{:.0}–Rp{:.0}). Kalau sahamnya pernah split setelah tanggal itu, \
             masukkan jumlah lot dan harga sesudah split.",
            body.price, stock.ticker, reference.date, reference.low, reference.high
        )));
    }
    let new = Trade {
        id: i64::MAX,
        ticker: stock.ticker,
        side: body.side,
        date: days_since_epoch(date),
        lots: body.lots,
        price: body.price,
        split: 1.0,
        dividend_factor: 1.0,
    };
    let mut all = trades::list(&mut tx, user).await?;
    all.push(new.clone());
    check_holdings(&all)?;
    trades::insert(&mut tx, user, &new, date, &reference).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(load(&state, user).await?)))
}

pub async fn delete(State(state): State<AppState>, user: User, Path(id): Path<i64>) -> ApiResult<PortfolioDto> {
    let user = user_id(&user);
    let mut tx = state.pool.begin().await?;
    trades::lock(&mut tx, user).await?;
    if !trades::delete(&mut tx, user, id).await? {
        return Err(AppError::NotFound("Transaksi tidak ditemukan".into()));
    }
    // Pembelian yang sahamnya sudah dijual tidak bisa dihapus sebelum penjualannya dihapus.
    check_holdings(&trades::list(&mut tx, user).await?).map_err(|_| {
        AppError::BadRequest("Pembelian ini sudah dipakai penjualan sesudahnya. Hapus penjualannya dulu".into())
    })?;
    tx.commit().await?;
    Ok(Json(load(&state, user).await?))
}

/// `GET /portfolio/plan/{ticker}`: harga dan jarak trailing stop untuk menghitung jumlah lot.
pub async fn plan(State(state): State<AppState>, Path(ticker): Path<String>) -> ApiResult<TradePlanDto> {
    let stock = stocks::get(&state.pool, ticker.trim())
        .await?
        .ok_or_else(|| AppError::NotFound(format!("Saham {} tidak ditemukan", ticker.trim().to_uppercase())))?;
    let rows = prices::history(&state.pool, &stock.ticker).await?;
    let missing = || AppError::BadRequest(format!("Belum ada data harga untuk {}", stock.ticker));
    let name = stock.name.clone();
    let plan = tokio::task::spawn_blocking(move || -> Result<Option<TradePlanDto>, AppError> {
        let df = prices_frame(&rows).map_err(|e| AppError::Internal(e.into()))?;
        Ok(portfolio::trade_plan(&df, &name)?)
    })
    .await??;
    plan.map(Json).ok_or_else(missing)
}
