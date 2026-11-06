//! Perintah baris: `backend create-superuser [nama]`. Dipanggil lewat `scripts/create-superuser.sh`.

use std::io::{BufRead, IsTerminal, Write};

use anyhow::{Context, Result, bail};
use sqlx::postgres::PgPoolOptions;

use crate::config::Config;
use crate::error::AppError;
use crate::{MIGRATOR, auth, db};

/// Pesan validasi tanpa format internal (`BadRequest("...")`).
fn plain(e: AppError) -> anyhow::Error {
    match e {
        AppError::BadRequest(m) => anyhow::anyhow!(m),
        other => anyhow::anyhow!("{other:?}"),
    }
}

fn prompt(label: &str) -> Result<String> {
    print!("{label}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Password dari `SUPERUSER_PASSWORD` (tanpa terminal), atau diketik dua kali tanpa tampil di layar.
fn read_password() -> Result<String> {
    if let Ok(p) = std::env::var("SUPERUSER_PASSWORD").map(|p| p.trim().to_string())
        && !p.is_empty()
    {
        return Ok(p);
    }
    if !std::io::stdin().is_terminal() {
        bail!("Tidak ada terminal untuk mengetik password. Jalankan dengan `podman exec -it`, atau isi SUPERUSER_PASSWORD.");
    }
    let first = rpassword::prompt_password("Password (minimal 8 karakter): ")?;
    let second = rpassword::prompt_password("Ulangi password: ")?;
    if first != second {
        bail!("Password tidak sama");
    }
    Ok(first)
}

pub async fn create_superuser(config: Config, username: Option<String>) -> Result<()> {
    let username = match username {
        Some(u) => u.trim().to_string(),
        None => prompt("Nama pengguna: ")?,
    };
    auth::validate_username(&username).map_err(plain)?;
    let password = read_password()?;
    auth::validate_password(&password).map_err(plain)?;

    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&config.database_url)
        .await
        .context("tidak bisa terhubung ke database")?;
    MIGRATOR.run(&pool).await.context("migrasi database gagal")?;
    let hash = tokio::task::spawn_blocking(move || auth::hash_password(&password)).await?.map_err(plain)?;
    if db::users::upsert_superuser(&pool, &username, &hash).await? {
        println!("Superuser {username} dibuat. Silakan login.");
    } else {
        println!("Password {username} diganti dan semua sesinya dikeluarkan. Silakan login lagi.");
    }
    Ok(())
}
