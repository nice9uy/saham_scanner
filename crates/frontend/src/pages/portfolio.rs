use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::hooks::use_query_map;
use shared::{LOT, LotPlan, NewTradeDto, PortfolioDto, PositionDto, PositionStatus, TradeDto, TradePlanDto, TradeSide, lots_for_risk};

use crate::api::{self, Res};
use crate::components::ui::{ErrorNote, PageHeader, SignalBadge, Skeleton, on_data_change, use_dialogs};
use crate::format;

/// Pembelian di atas bagian ini dari rata-rata transaksi harian sulit dijual tanpa menekan harga.
const MAX_SHARE_OF_VOLUME: f64 = 0.05;
/// Di ponsel form berada di bawah tabel, jadi tombol "Jual" menggulir ke sini.
const FORM_ID: &str = "catat-transaksi";
const TRADE_LIST_ID: &str = "daftar-transaksi";
const CAPITAL_KEY: &str = "portofolio.modal";
const RISK_KEY: &str = "portofolio.risiko";

fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

fn stored(key: &str, default: &str) -> String {
    storage().and_then(|s| s.get_item(key).ok().flatten()).unwrap_or_else(|| default.into())
}

/// Tanggal hari ini menurut jam perangkat (`YYYY-MM-DD`).
fn today() -> String {
    let now = js_sys::Date::new_0();
    format!("{:04}-{:02}-{:02}", now.get_full_year(), now.get_month() + 1, now.get_date())
}

fn show_form() {
    if let Some(e) = document().get_element_by_id(FORM_ID) {
        e.scroll_into_view();
    }
}

/// Isian form transaksi; disimpan di sini supaya tombol "Jual" di tabel bisa mengisinya.
#[derive(Clone, Copy)]
struct Form {
    side: RwSignal<TradeSide>,
    ticker: RwSignal<String>,
    /// Kode yang selesai diketik; mengubahnya memuat harga dan trailing stop.
    chosen: RwSignal<String>,
    date: RwSignal<String>,
    price: RwSignal<String>,
    lots: RwSignal<String>,
}

impl Form {
    fn new(ticker: String) -> Self {
        Self {
            side: RwSignal::new(TradeSide::Buy),
            ticker: RwSignal::new(ticker.clone()),
            chosen: RwSignal::new(ticker),
            date: RwSignal::new(today()),
            price: RwSignal::new(String::new()),
            lots: RwSignal::new(String::new()),
        }
    }

    fn choose(&self, ticker: &str) {
        let t = ticker.trim().to_uppercase();
        if t != self.chosen.get_untracked() {
            self.price.set(String::new());
            self.chosen.set(t.clone());
        }
        self.ticker.set(t);
    }

    fn sell(&self, p: &PositionDto) {
        self.side.set(TradeSide::Sell);
        self.choose(&p.ticker);
        self.date.set(today());
        self.price.set(p.close.to_string());
        self.lots.set(((p.shares / LOT).floor() as i64).to_string());
        show_form();
    }
}

#[component]
pub fn Portfolio() -> impl IntoView {
    let data = LocalResource::new(api::portfolio);
    // Harga, trailing stop, dan untung/rugi ikut diperbarui setiap ada data harga baru.
    on_data_change(move || data.refetch());
    let form = Form::new(use_query_map().get_untracked().get("ticker").unwrap_or_default().trim().to_uppercase());
    // Daftar transaksi beli atau jual yang sedang dibuka dari tombol di header.
    let shown = RwSignal::new(None::<TradeSide>);
    let count = move |side: TradeSide| match data.get() {
        Some(Ok(d)) => d.trades.iter().filter(|t| t.side == side).count(),
        _ => 0,
    };
    let list_button = move |side: TradeSide, label: &'static str| {
        view! {
            <button
                class="btn aria-pressed:border-brass aria-pressed:text-brass"
                aria-pressed=move || (shown.get() == Some(side)).to_string()
                aria-controls=TRADE_LIST_ID
                on:click=move |_| shown.update(|s| *s = if *s == Some(side) { None } else { Some(side) })
            >
                {label} " " <span class="num text-muted">{move || format!("({})", count(side))}</span>
            </button>
        }
    };

    view! {
        <PageHeader eyebrow="Hanya terlihat oleh akun ini" title="Portofolio">
            <button class="btn-primary xl:hidden" on:click=move |_| show_form()>"Catat transaksi"</button>
            {list_button(TradeSide::Buy, "Sudah dibeli")}
            {list_button(TradeSide::Sell, "Sudah dijual")}
            <a href="/backtest" class="btn">"Hasil uji trailing stop"</a>
        </PageHeader>
        <div class="grid gap-6 xl:grid-cols-[minmax(0,1fr)_22rem]">
            <div class="min-w-0 space-y-6">
                <div id=TRADE_LIST_ID>
                    {move || {
                        let side = shown.get()?;
                        let Some(Ok(d)) = data.get() else { return None };
                        let trades: Vec<TradeDto> = d.trades.into_iter().filter(|t| t.side == side).collect();
                        let (title, empty) = match side {
                            TradeSide::Buy => ("Saham yang sudah dibeli", "Belum ada pembelian yang dicatat."),
                            TradeSide::Sell => ("Saham yang sudah dijual", "Belum ada penjualan yang dicatat."),
                        };
                        Some(view! {
                            <Trades trades=trades data=data title=title empty=empty on_close=Callback::new(move |()| shown.set(None)) />
                        })
                    }}
                </div>
                {move || match data.get() {
                    None => view! { <Skeleton class="h-96" /> }.into_any(),
                    Some(Err(e)) => view! { <ErrorNote message=e.message /> }.into_any(),
                    Some(Ok(d)) if d.trades.is_empty() => view! {
                        <div class="panel px-6 py-12 text-center">
                            <p class="font-display text-xl font-semibold">"Belum ada transaksi"</p>
                            <p class="mx-auto mt-2 max-w-md text-sm text-muted">
                                "Catat saham yang sedang Anda pegang. Setelah itu halaman ini memberi tahu kapan trailing stop-nya tembus dan apakah hasil Anda mengalahkan IHSG."
                            </p>
                        </div>
                    }.into_any(),
                    Some(Ok(d)) => view! { <Report d=d form=form data=data /> }.into_any(),
                }}
            </div>
            <aside id=FORM_ID class="scroll-mt-28">
                <TradeForm form=form data=data />
            </aside>
        </div>
    }
}

#[component]
fn Report(d: PortfolioDto, form: Form, data: LocalResource<Res<PortfolioDto>>) -> impl IntoView {
    let exits: Vec<String> = d.positions.iter().filter(|p| p.status == PositionStatus::Exit).map(|p| p.ticker.clone()).collect();
    view! {
        {(!exits.is_empty()).then(|| view! {
            <div role="alert" class="rounded-xl border border-down/60 bg-down/10 px-5 py-4">
                <p class="font-display text-lg font-semibold text-down">{format!("Trailing stop tembus: {}", exits.join(", "))}</p>
                <p class="mt-1 text-sm text-muted">
                    "Penutupan terakhir sudah di bawah batas keluar. Pada uji historis saham likuid, keluar di titik ini memperkecil rugi terbesar dibanding menunggu 20 hari."
                </p>
            </div>
        })}
        <Totals d=d.clone() />
        {if d.positions.is_empty() {
            view! { <p class="panel px-5 py-8 text-center text-sm text-muted">"Tidak ada saham yang sedang dipegang."</p> }.into_any()
        } else {
            view! { <Positions positions=d.positions form=form /> }.into_any()
        }}
        <Trades trades=d.trades data=data title="Riwayat transaksi" empty="Belum ada transaksi." />
        <HowToRead />
    }
}

#[component]
fn Totals(d: PortfolioDto) -> impl IntoView {
    let total = d.open_pnl + d.realized;
    let open_pct = (d.invested > 0.0).then(|| d.open_pnl / d.invested * 100.0);
    let tone = |v: f64| format::tone(Some(v));
    let versus = d.ihsg_pnl.map(|i| total - i);
    view! {
        <section class="panel grid grid-cols-2 gap-x-6 gap-y-5 p-5 lg:grid-cols-4">
            <div>
                <p class="text-xs text-muted">"Nilai sekarang"</p>
                <p class="num mt-1 text-xl">{format::money(d.value)}</p>
                <p class="num mt-0.5 text-xs text-muted">{format!("modal {}", format::money(d.invested))}</p>
            </div>
            <div>
                <p class="text-xs text-muted">"Untung/rugi berjalan"</p>
                <p class=format!("num mt-1 text-xl {}", tone(d.open_pnl))>{format::money_change(d.open_pnl)}</p>
                <p class="num mt-0.5 text-xs text-muted">{format::pct(open_pct)}</p>
            </div>
            <div>
                <p class="text-xs text-muted">"Sudah terealisasi"</p>
                <p class=format!("num mt-1 text-xl {}", tone(d.realized))>{format::money_change(d.realized)}</p>
                <p class="mt-0.5 text-xs text-muted">"dari saham yang sudah dijual"</p>
            </div>
            <div>
                <p class="text-xs text-muted">"Dibanding IHSG"</p>
                {match (versus, d.ihsg_pnl) {
                    (Some(v), Some(i)) => view! {
                        <p class=format!("num mt-1 text-xl {}", tone(v))>{format::money_change(v)}</p>
                        <p class="num mt-0.5 text-xs text-muted">{format!("IHSG {}", format::money_change(i))}</p>
                    }.into_any(),
                    _ => view! {
                        <p class="num mt-1 text-xl text-muted">"–"</p>
                        <p class="mt-0.5 text-xs text-muted">"data IHSG belum mencakup tanggal beli"</p>
                    }.into_any(),
                }}
            </div>
        </section>
    }
}

fn status_note(p: &PositionDto) -> (&'static str, String) {
    match p.status {
        PositionStatus::Exit => ("text-down", "Di bawah stop".into()),
        PositionStatus::Warn => match &p.stop_hit {
            Some(d) => ("text-brass", format!("Pernah tembus {}", format::date(d))),
            None => ("text-brass", "Rating jual".into()),
        },
        PositionStatus::Hold => ("text-muted", p.stop.map(|s| format::pct(Some((s / p.close - 1.0) * 100.0))).unwrap_or_default()),
    }
}

#[component]
fn Positions(positions: Vec<PositionDto>, form: Form) -> impl IntoView {
    let th = |label: &'static str, right: bool| view! {
        <th scope="col" class=if right { "px-3 py-2.5 text-right font-normal" } else { "px-3 py-2.5 text-left font-normal" }>
            <span class="eyebrow">{label}</span>
        </th>
    };
    view! {
        <section class="panel overflow-hidden">
            <h2 class="border-b border-line px-4 py-3 font-display text-lg font-semibold">"Sedang dipegang"</h2>
            <div class="overflow-x-auto">
                <table class="w-full whitespace-nowrap text-sm">
                    <thead class="border-b border-line">
                        <tr>
                            {th("Saham", false)} {th("Untung/rugi", true)} {th("Trailing stop", true)} {th("Harga", true)}
                            {th("IHSG", true)} {th("Sinyal", false)}
                            <th scope="col" class="px-3 py-2.5" aria-label="Aksi"></th>
                        </tr>
                    </thead>
                    <tbody>
                        {positions.into_iter().map(|p| {
                            let (note_tone, note) = status_note(&p);
                            let lots = format::number(p.shares / LOT, if (p.shares / LOT).fract().abs() < 1e-6 { 0 } else { 2 });
                            let sell = p.clone();
                            view! {
                                <tr class=if p.status == PositionStatus::Exit { "border-b border-line/50 bg-down/5 last:border-0" } else { "border-b border-line/50 last:border-0 hover:bg-raised" }>
                                    <td class="px-3 py-2.5">
                                        <a href=format!("/stock/{}", p.ticker) class="num font-medium text-brass hover:underline" title=p.name.clone()>{p.ticker.clone()}</a>
                                        <p class="text-xs text-muted">
                                            {format!("{lots} lot · sejak {}", format::date(&p.opened))}
                                            {p.split_adjusted.then_some(" · disesuaikan split")}
                                        </p>
                                    </td>
                                    <td class=format!("num px-3 py-2.5 text-right {}", format::tone(Some(p.pnl)))>
                                        {format::pct(Some(p.pnl_pct))}
                                        <p class="text-xs">{format::money_change(p.pnl)}</p>
                                    </td>
                                    <td class="num px-3 py-2.5 text-right">
                                        {p.stop.map(format::price).unwrap_or_else(|| "–".into())}
                                        <p class=format!("text-xs {note_tone}")>{note}</p>
                                    </td>
                                    <td class="num px-3 py-2.5 text-right">
                                        {format::price(p.close)}
                                        <p class="text-xs text-muted">{format!("beli {}", format::price(p.avg_price))}</p>
                                    </td>
                                    <td class=format!("num px-3 py-2.5 text-right {}", format::tone(p.ihsg_pct))>{format::pct(p.ihsg_pct)}</td>
                                    <td class="px-3 py-2.5">{p.signal.map(|level| view! { <SignalBadge level=level /> })}</td>
                                    <td class="px-3 py-2.5 text-right">
                                        <button class="btn !py-1 text-xs" aria-label=format!("Catat penjualan {}", p.ticker) on:click=move |_| form.sell(&sell)>"Jual"</button>
                                    </td>
                                </tr>
                            }
                        }).collect_view()}
                    </tbody>
                </table>
            </div>
        </section>
    }
}

/// Tabel transaksi dengan tombol hapus. `on_close` menampilkan tombol Tutup di judul.
#[component]
fn Trades(
    trades: Vec<TradeDto>,
    data: LocalResource<Res<PortfolioDto>>,
    title: &'static str,
    empty: &'static str,
    #[prop(optional)] on_close: Option<Callback<()>>,
) -> impl IntoView {
    let dialogs = use_dialogs();
    let error = RwSignal::new(None::<String>);
    let is_empty = trades.is_empty();
    view! {
        <section class="panel overflow-hidden" aria-label=title>
            <div class="flex items-center justify-between gap-3 border-b border-line px-4 py-3">
                <h2 class="font-display text-lg font-semibold">{title}</h2>
                {on_close.map(|close| view! {
                    <button class="text-sm text-muted hover:text-paper" on:click=move |_| close.run(())>"Tutup"</button>
                })}
            </div>
            {move || error.get().map(|m| view! { <p role="alert" class="px-4 pt-3 text-sm text-down">{m}</p> })}
            {is_empty.then(|| view! { <p class="px-4 py-6 text-center text-sm text-muted">{empty}</p> })}
            <div class="overflow-x-auto" class:hidden=is_empty>
                <table class="w-full whitespace-nowrap text-sm">
                    <thead class="border-b border-line text-left">
                        <tr>
                            {["Tanggal", "Transaksi", "Lot", "Harga", "Untung/rugi", ""].into_iter().enumerate().map(|(i, h)| view! {
                                <th scope="col" class=if i < 2 { "px-3 py-2.5 font-normal" } else { "px-3 py-2.5 text-right font-normal" }>
                                    <span class="eyebrow">{h}</span>
                                </th>
                            }).collect_view()}
                        </tr>
                    </thead>
                    <tbody>
                        {trades.into_iter().map(|t| {
                            let verb = if t.side == TradeSide::Buy { "Beli" } else { "Jual" };
                            let what = format!("{verb} {} {} lot pada {}", t.ticker, t.lots, format::date(&t.date));
                            let (id, label) = (t.id, what.clone());
                            view! {
                                <tr class="border-b border-line/50 last:border-0">
                                    <td class="num px-3 py-2.5 text-muted">{format::date(&t.date)}</td>
                                    <td class="px-3 py-2.5">
                                        {verb} " " <a href=format!("/stock/{}", t.ticker) class="num font-medium text-brass hover:underline">{t.ticker.clone()}</a>
                                    </td>
                                    <td class="num px-3 py-2.5 text-right">{format::number(f64::from(t.lots), 0)}</td>
                                    <td class="num px-3 py-2.5 text-right">{format::price(t.price)}</td>
                                    <td class=format!("num px-3 py-2.5 text-right {}", format::tone(t.pnl))>
                                        {t.pnl.map(|v| format!("{} ({})", format::money_change(v), format::pct(t.pnl_pct)))}
                                    </td>
                                    <td class="px-3 py-2.5 text-right">
                                        <button
                                            class="text-xs text-muted hover:text-down"
                                            aria-label=format!("Hapus {what}")
                                            on:click=move |_| dialogs.confirm(
                                                "Hapus transaksi?",
                                                format!("{label} akan dihapus dari catatan."),
                                                "Hapus",
                                                true,
                                                move || spawn_local(async move {
                                                    match api::delete_trade(id).await {
                                                        Ok(_) => { error.set(None); data.refetch(); }
                                                        Err(e) => error.set(Some(e.message)),
                                                    }
                                                }),
                                            )
                                        >"Hapus"</button>
                                    </td>
                                </tr>
                            }
                        }).collect_view()}
                    </tbody>
                </table>
            </div>
        </section>
    }
}

fn parse(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.0)
}

#[component]
fn Field(label: &'static str, value: RwSignal<String>, kind: &'static str, #[prop(optional)] on_done: Option<Callback<()>>) -> impl IntoView {
    view! {
        <label class="block text-xs text-muted">
            {label}
            <input
                type=kind
                min=(kind == "number").then_some("0")
                step=(kind == "number").then_some("any")
                class=if kind == "text" { "num mt-1 w-full uppercase" } else { "num mt-1 w-full" }
                autocomplete="off"
                prop:value=value
                on:input=move |ev| value.set(event_target_value(&ev))
                on:change=move |_| { if let Some(f) = on_done { f.run(()) } }
            />
        </label>
    }
}

#[component]
fn TradeForm(form: Form, data: LocalResource<Res<PortfolioDto>>) -> impl IntoView {
    let error = RwSignal::new(None::<String>);
    let done = RwSignal::new(None::<String>);
    let saving = RwSignal::new(false);
    let plan = LocalResource::new(move || {
        let t = form.chosen.get();
        async move { if t.is_empty() { None } else { Some(api::trade_plan(&t).await) } }
    });
    // Harga terakhir menjadi isian awal; harga yang sudah diketik tidak ditimpa.
    Effect::new(move || {
        if let Some(Some(Ok(p))) = plan.get()
            && p.ticker == form.chosen.get_untracked()
            && form.price.get_untracked().is_empty()
        {
            form.price.set(p.price.to_string());
        }
    });
    let side_button = move |side: TradeSide, label: &'static str| view! {
        <button
            type="button"
            class=move || if form.side.get() == side { "btn-primary flex-1 justify-center" } else { "btn flex-1 justify-center" }
            aria-pressed=move || (form.side.get() == side).to_string()
            on:click=move |_| form.side.set(side)
        >{label}</button>
    };
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        form.choose(&form.ticker.get_untracked());
        let Some(price) = parse(&form.price.get_untracked()) else { return error.set(Some("Isi harga per saham".into())) };
        let Ok(lots) = form.lots.get_untracked().trim().parse::<i32>() else { return error.set(Some("Isi jumlah lot dengan angka bulat".into())) };
        let body = NewTradeDto { ticker: form.chosen.get_untracked(), side: form.side.get_untracked(), date: form.date.get_untracked(), lots, price };
        saving.set(true);
        done.set(None);
        spawn_local(async move {
            match api::add_trade(&body).await {
                Ok(_) => {
                    error.set(None);
                    let verb = if body.side == TradeSide::Buy { "Pembelian" } else { "Penjualan" };
                    done.set(Some(format!("{verb} {} {} lot tercatat", body.ticker, body.lots)));
                    form.lots.set(String::new());
                    data.refetch();
                }
                Err(e) => error.set(Some(e.message)),
            }
            saving.set(false);
        });
    };
    view! {
        <form class="panel space-y-4 p-5 xl:sticky xl:top-28" on:submit=submit>
            <h2 class="font-display text-lg font-semibold">"Catat transaksi"</h2>
            <div class="flex gap-2">{side_button(TradeSide::Buy, "Beli")} {side_button(TradeSide::Sell, "Jual")}</div>
            <div class="grid grid-cols-2 gap-3">
                <Field label="Kode saham" value=form.ticker kind="text" on_done=Callback::new(move |()| form.choose(&form.ticker.get_untracked())) />
                <Field label="Tanggal" value=form.date kind="date" />
                <Field label="Harga per saham" value=form.price kind="number" />
                <Field label="Jumlah lot" value=form.lots kind="number" />
            </div>
            {move || match plan.get().flatten() {
                Some(Ok(p)) if form.side.get() == TradeSide::Buy => view! { <Sizing plan=p form=form /> }.into_any(),
                Some(Err(e)) => view! { <p class="text-sm text-down">{e.message}</p> }.into_any(),
                _ => ().into_any(),
            }}
            {move || error.get().map(|m| view! { <p role="alert" class="text-sm text-down">{m}</p> })}
            {move || done.get().map(|m| view! { <p role="status" class="text-sm text-up">{m}</p> })}
            <button
                type="submit"
                class="btn-primary w-full justify-center"
                disabled=move || saving.get() || form.ticker.with(|t| t.trim().is_empty())
            >
                {move || match (saving.get(), form.side.get()) {
                    (true, _) => "Menyimpan…",
                    (_, TradeSide::Buy) => "Simpan pembelian",
                    (_, TradeSide::Sell) => "Simpan penjualan",
                }}
            </button>
        </form>
    }
}

/// Jumlah lot yang ruginya terbatas kalau harga jatuh ke trailing stop.
#[component]
fn Sizing(plan: TradePlanDto, form: Form) -> impl IntoView {
    let capital = RwSignal::new(stored(CAPITAL_KEY, ""));
    let risk = RwSignal::new(stored(RISK_KEY, "1"));
    let save = Callback::new(move |()| {
        if let Some(s) = storage() {
            let _ = s.set_item(CAPITAL_KEY, &capital.get_untracked());
            let _ = s.set_item(RISK_KEY, &risk.get_untracked());
        }
    });
    let Some(distance) = plan.stop_distance else {
        return view! { <p class="text-xs text-muted">"Riwayat harga saham ini terlalu pendek untuk menghitung trailing stop dan jumlah lot."</p> }.into_any();
    };
    let result = move || -> Option<(f64, LotPlan)> {
        let price = parse(&form.price.get())?;
        let lots = lots_for_risk(parse(&capital.get())?, parse(&risk.get())?, price, price - distance)?;
        Some((price - distance, lots))
    };
    let avg_value = plan.avg_value;
    view! {
        <fieldset class="space-y-3 rounded-lg border border-line p-3">
            <legend class="px-1 text-xs text-muted">"Hitung jumlah lot"</legend>
            <div class="grid grid-cols-2 gap-3">
                <Field label="Total modal (Rp)" value=capital kind="number" on_done=save />
                <Field label="Batas rugi (% modal)" value=risk kind="number" on_done=save />
            </div>
            {move || match result() {
                None => view! { <p class="text-xs text-muted">"Isi total modal untuk menghitung berapa lot yang aman dibeli."</p> }.into_any(),
                Some((stop, l)) if l.lots == 0 => view! {
                    <p class="text-sm text-brass">
                        {format!("Satu lot pun melebihi {}. Trailing stop saham ini ada di {}.", if l.capped { "modal Anda" } else { "batas rugi Anda" }, format::price(stop.max(0.0)))}
                    </p>
                }.into_any(),
                Some((stop, l)) => view! {
                    <div class="space-y-1.5 text-sm">
                        <p>
                            <span class="num text-lg font-medium text-paper">{format!("{} lot", format::number(l.lots as f64, 0))}</span>
                            <span class="num text-muted">{format!(" · {}", format::money(l.cost))}</span>
                        </p>
                        <p class="text-xs text-muted">
                            {format!("Kalau harga jatuh ke trailing stop awal ({}), ruginya sekitar {}.", format::price(stop.max(0.0)), format::money(l.loss))}
                            {l.capped.then_some(" Jumlahnya dibatasi modal, bukan batas rugi.")}
                        </p>
                        {avg_value.filter(|v| l.cost > v * MAX_SHARE_OF_VOLUME).map(|v| view! {
                            <p class="text-xs text-brass">
                                {format!("Lebih dari 5% transaksi hariannya (rata-rata {}). Bisa sulit dijual saat stop tembus.", format::rupiah(v))}
                            </p>
                        })}
                        <button type="button" class="btn !py-1 text-xs" on:click=move |_| form.lots.set(l.lots.to_string())>"Pakai jumlah ini"</button>
                    </div>
                }.into_any(),
            }}
        </fieldset>
    }
    .into_any()
}

#[component]
fn HowToRead() -> impl IntoView {
    view! {
        <section class="panel p-5 text-sm leading-relaxed text-muted">
            <h2 class="mb-2 font-display text-lg font-semibold text-paper">"Cara membaca"</h2>
            <ul class="list-disc space-y-1.5 pl-5">
                <li>"Trailing stop dihitung sejak Anda membeli: harga tertinggi sejak beli dikurangi 3 × ATR 22. Batasnya ikut naik saat harga naik. Keluar kalau harga penutupan berada di bawahnya."</li>
                <li>"Aturan ini yang diuji di halaman Uji Sinyal. Pada saham likuid, transaksi untungnya lebih jarang, tapi rugi terbesar lebih kecil dan kenaikan besar dibiarkan berjalan."</li>
                <li>"Untung/rugi sudah dikurangi perkiraan biaya beli 0,15% dan jual 0,25%. Dividen belum dihitung."</li>
                <li>"Kolom IHSG: perubahan IHSG kalau uang yang sama dibelikan indeks di tanggal yang sama. Kalau dalam jangka panjang hasil Anda terus di bawah IHSG, pertimbangkan apakah memilih saham sendiri sepadan."</li>
                <li>"Jumlah lot dan harga beli disesuaikan otomatis kalau sahamnya split setelah dicatat."</li>
                <li>"Total modal dan batas rugi hanya disimpan di browser ini, tidak dikirim ke server."</li>
                <li>"Batas rugi bukan jaminan. Saat harga dibuka jauh di bawah stop atau terkunci di auto reject bawah, ruginya bisa lebih besar."</li>
            </ul>
        </section>
    }
}
