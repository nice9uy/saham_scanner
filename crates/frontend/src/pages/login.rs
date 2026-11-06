use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api;

/// Halaman login. Akun dibuat lewat `scripts/create-superuser.sh`, tidak lewat web.
#[component]
pub fn Login() -> impl IntoView {
    let status = LocalResource::new(api::auth_status);
    let username = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    // Sudah login (atau login dimatikan): langsung ke halaman utama.
    Effect::new(move |_| {
        if let Some(Ok(s)) = status.get()
            && (s.user.is_some() || !s.auth_enabled)
        {
            let _ = window().location().set_href("/");
        }
    });

    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let (u, p) = (username.get_untracked(), password.get_untracked());
        spawn_local(async move {
            match api::login(&u, &p).await {
                // Muat ulang penuh supaya semua halaman memakai sesi baru.
                Ok(_) => {
                    let _ = window().location().set_href("/");
                }
                Err(e) => {
                    error.set(Some(e.message));
                    password.set(String::new());
                    busy.set(false);
                }
            }
        });
    };

    view! {
        <main class="relative flex min-h-screen items-center justify-center overflow-hidden px-4 py-10">
            <Backdrop />
            <div class="relative z-10 w-full max-w-sm">
                <p class="mb-8 text-center">
                    <span class="font-display text-3xl font-bold tracking-tight">"Scanner"</span>
                    <span class="ml-1.5 rounded bg-brass px-1.5 py-0.5 align-middle font-mono text-[11px] font-medium text-ink">"IDX"</span>
                </p>
                {move || match status.get() {
                    Some(Ok(s)) if !s.has_users => view! {
                        <section class="panel bg-panel/80 p-6 shadow-2xl backdrop-blur-md">
                            <h1 class="mb-2 font-display text-xl font-semibold">"Belum ada akun"</h1>
                            <p class="text-sm leading-relaxed text-muted">
                                "Buat akun superuser dari terminal server, di folder proyek:"
                            </p>
                            <pre class="mt-3 overflow-x-auto rounded-md border border-line bg-ink px-3 py-2 font-mono text-sm">"scripts/create-superuser.sh"</pre>
                            <p class="mt-3 text-sm leading-relaxed text-muted">"Lalu muat ulang halaman ini."</p>
                        </section>
                    }.into_any(),
                    Some(Err(e)) if e.status == 0 => view! {
                        <p class="panel p-6 text-sm text-down">{e.message}</p>
                    }.into_any(),
                    _ => view! {
                        <form class="panel space-y-4 bg-panel/80 p-6 shadow-2xl backdrop-blur-md" on:submit=submit>
                            <h1 class="font-display text-xl font-semibold">"Masuk"</h1>
                            <label class="flex flex-col gap-1.5 text-sm text-muted">
                                "Nama pengguna"
                                <input
                                    type="text"
                                    name="username"
                                    autocomplete="username"
                                    required
                                    autofocus
                                    prop:value=username
                                    on:input=move |ev| username.set(event_target_value(&ev))
                                />
                            </label>
                            <label class="flex flex-col gap-1.5 text-sm text-muted">
                                "Password"
                                <input
                                    type="password"
                                    name="password"
                                    autocomplete="current-password"
                                    required
                                    prop:value=password
                                    on:input=move |ev| password.set(event_target_value(&ev))
                                />
                            </label>
                            {move || error.get().map(|m| view! { <p class="text-sm text-down" role="alert">{m}</p> })}
                            <button type="submit" class="btn-primary w-full justify-center" disabled=move || busy.get()>
                                {move || if busy.get() { "Memeriksa…" } else { "Masuk" }}
                            </button>
                        </form>
                    }.into_any(),
                }}
                <p class="mt-6 text-center font-mono text-[10px] text-muted">"Data harian Yahoo Finance. Bukan rekomendasi jual/beli."</p>
            </div>
        </main>
    }
}

/// Satu candle sintetis (koordinat SVG).
struct Candle {
    x: f64,
    open: f64,
    close: f64,
    high: f64,
    low: f64,
    volume: f64,
}

const W: f64 = 1600.0;
const H: f64 = 900.0;
const N: usize = 90;

/// Pergerakan harga buatan yang deterministik (tren naik dengan gelombang), supaya latar
/// selalu sama dan tidak butuh angka acak.
fn candles() -> Vec<Candle> {
    let price = |i: f64| 100.0 + i * 0.9 + (i * 0.17).sin() * 22.0 + (i * 0.51).sin() * 8.0 + (i * 1.3).sin() * 3.0;
    let (lo, hi) = (70.0, 215.0);
    // Harga → y: harga tinggi di atas, sisakan ruang volume di bawah.
    let y = |p: f64| 80.0 + (hi - p) / (hi - lo) * (H - 260.0);
    let step = W * 1.1 / N as f64;
    (0..N)
        .map(|i| {
            let f = i as f64;
            let (o, c) = (price(f - 1.0), price(f));
            let wick = 2.0 + (f * 1.7).sin().abs() * 5.0;
            Candle {
                x: f * step + step / 2.0,
                open: y(o),
                close: y(c),
                high: y(o.max(c) + wick),
                low: y(o.min(c) - wick),
                volume: 20.0 + (f * 0.9).sin().abs() * 60.0 + (c - o).abs() * 6.0,
            }
        })
        .collect()
}

/// Latar bertema grafik saham: grid, candlestick, moving average, dan volume. Bagian tengah
/// memudar supaya form tetap mudah dibaca. Hanya hiasan, jadi disembunyikan dari pembaca layar.
#[component]
fn Backdrop() -> impl IntoView {
    let cs = candles();
    let step = W * 1.1 / N as f64;
    let body_w = step * 0.55;
    // Moving average 10 candle dari penutupan.
    let ma: Vec<String> = (9..cs.len())
        .map(|i| {
            let avg = cs[i - 9..=i].iter().map(|c| c.close).sum::<f64>() / 10.0;
            format!("{:.1},{avg:.1}", cs[i].x)
        })
        .collect();
    view! {
        <div class="pointer-events-none absolute inset-0" aria-hidden="true">
            <svg class="h-full w-full" viewBox=format!("0 0 {W} {H}") preserveAspectRatio="xMidYMid slice">
                <g class="stroke-line" stroke-width="1" opacity="0.5">
                    {(1..15).map(|i| { let y = f64::from(i) * 60.0; view! { <line x1="0" x2=W.to_string() y1=y.to_string() y2=y.to_string() /> } }).collect_view()}
                    {(1..16).map(|i| { let x = f64::from(i) * 100.0; view! { <line y1="0" y2=H.to_string() x1=x.to_string() x2=x.to_string() /> } }).collect_view()}
                </g>
                <g class="login-drift">
                    <g opacity="0.22">
                        {cs.iter().map(|c| {
                            let up = c.close <= c.open;
                            view! {
                                <rect
                                    class=if up { "fill-up" } else { "fill-down" }
                                    x=format!("{:.1}", c.x - body_w / 2.0) width=format!("{body_w:.1}")
                                    y=format!("{:.1}", H - c.volume) height=format!("{:.1}", c.volume)
                                />
                            }
                        }).collect_view()}
                    </g>
                    <g opacity="0.55">
                        {cs.iter().map(|c| {
                            let up = c.close <= c.open;
                            let (top, bottom) = (c.open.min(c.close), c.open.max(c.close));
                            // Nama kelas ditulis lengkap supaya Tailwind membuatnya.
                            let (stroke, fill) = if up { ("stroke-up", "fill-up") } else { ("stroke-down", "fill-down") };
                            view! {
                                <g>
                                    <line class=stroke stroke-width="1.5"
                                        x1=format!("{:.1}", c.x) x2=format!("{:.1}", c.x) y1=format!("{:.1}", c.high) y2=format!("{:.1}", c.low) />
                                    <rect class=fill rx="1"
                                        x=format!("{:.1}", c.x - body_w / 2.0) width=format!("{body_w:.1}")
                                        y=format!("{top:.1}") height=format!("{:.1}", (bottom - top).max(1.5)) />
                                </g>
                            }
                        }).collect_view()}
                    </g>
                    <polyline class="stroke-brass" fill="none" stroke-width="2.5" opacity="0.7" points=ma.join(" ") />
                </g>
            </svg>
            <div
                class="absolute inset-0"
                style="background: radial-gradient(ellipse 60% 55% at 50% 50%, var(--color-ink) 25%, color-mix(in srgb, var(--color-ink) 55%, transparent) 60%, transparent 100%)"
            ></div>
            <div class="absolute inset-x-0 bottom-0 h-40 bg-gradient-to-t from-ink to-transparent"></div>
        </div>
    }
}
