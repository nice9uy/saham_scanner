//! Simulasi Modal: aturan Scanner dijalankan dengan modal dan jumlah posisi terbatas.

use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_navigate, use_query_map};
use shared::{DrawdownDto, ScanRequest, SimExit, SimTradeDto, SimulationDto, SimulationRequest};

use crate::api::{self, ApiFailure};
use crate::components::chart::{LineChart, LinePoint, LineSeries};
use crate::components::ui::{ErrorNote, PageHeader, Skeleton};
use crate::format;
use crate::scanner::form::{RuleForm, SavedScans, ScanState, rule_url};

const CAPITAL_KEY: &str = "simulasi.modal";
const POSITIONS_KEY: &str = "simulasi.posisi";
const EXIT_KEY: &str = "simulasi.jual";
/// Modal yang sudah diisi di Portofolio dipakai sebagai awal.
const PORTFOLIO_CAPITAL_KEY: &str = "portofolio.modal";
/// Transaksi yang langsung ditampilkan; sisanya lewat tombol.
const TRADES_SHOWN: usize = 50;

fn storage() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

fn stored(key: &str) -> Option<String> {
    storage().and_then(|s| s.get_item(key).ok().flatten()).filter(|v| !v.trim().is_empty())
}

/// Angka yang diketik pengguna, boleh dengan titik ribuan (`100.000.000`).
fn parse_amount(text: &str) -> Option<f64> {
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

/// Pilihan cara jual di form, sebagai teks untuk `<select>`.
fn exit_from(value: &str) -> SimExit {
    match value {
        "trailing" => SimExit::Trailing,
        v => SimExit::Hold { days: v.parse().unwrap_or(20) },
    }
}

#[component]
pub fn Simulation() -> impl IntoView {
    let state = ScanState::new();
    let capital = RwSignal::new(stored(CAPITAL_KEY).or_else(|| stored(PORTFOLIO_CAPITAL_KEY)).unwrap_or_else(|| "100000000".into()));
    let positions = RwSignal::new(stored(POSITIONS_KEY).unwrap_or_else(|| "5".into()));
    let exit = RwSignal::new(stored(EXIT_KEY).unwrap_or_else(|| "trailing".into()));
    let result = RwSignal::new(None::<Result<SimulationDto, ApiFailure>>);
    let running = RwSignal::new(false);
    let presets = LocalResource::new(api::presets);
    let navigate = use_navigate();

    let settings = move || -> Result<(f64, u32), String> {
        let money = parse_amount(&capital.get()).filter(|v| *v >= SimulationRequest::MIN_CAPITAL);
        let count = positions.get().trim().parse::<u32>().ok().filter(|n| (1..=SimulationRequest::MAX_POSITIONS).contains(n));
        match (money, count) {
            (None, _) => Err("Modal awal minimal Rp1.000.000".into()),
            (_, None) => Err(format!("Jumlah posisi harus 1 sampai {}", SimulationRequest::MAX_POSITIONS)),
            (Some(m), Some(n)) => Ok((m, n)),
        }
    };
    let run = Callback::new(move |()| {
        let Ok((capital_value, max_positions)) = settings() else {
            return;
        };
        if let Some(s) = storage() {
            let _ = s.set_item(CAPITAL_KEY, &capital.get_untracked());
            let _ = s.set_item(POSITIONS_KEY, &positions.get_untracked());
            let _ = s.set_item(EXIT_KEY, &exit.get_untracked());
        }
        let rules = state.request();
        navigate(&rule_url("/simulasi", &rules), NavigateOptions { replace: true, scroll: false, ..Default::default() });
        let req = SimulationRequest { rules, capital: capital_value, max_positions, exit: exit_from(&exit.get_untracked()) };
        running.set(true);
        spawn_local(async move {
            result.set(Some(api::simulation(&req).await));
            running.set(false);
        });
    });
    // Dibuka dari Uji Strategi atau bookmark: langsung jalankan aturannya.
    let query = use_query_map().get_untracked();
    if let Some(req) = query.get("q").and_then(|q| serde_json::from_str::<ScanRequest>(&q).ok()) {
        state.load(&req);
        run.run(());
    }

    let eyebrow = move || match result.get() {
        Some(Ok(d)) => format!("{} – {}", format::date(&d.from), format::date(&d.to)),
        _ => "Aturan Scanner dengan uang sungguhan".into(),
    };
    let to_strategy = use_navigate();
    view! {
        <PageHeader eyebrow=Signal::derive(eyebrow) title="Simulasi Modal">
            <button
                class="btn"
                title="Bandingkan sinyal aturan ini dengan saham lain di hari yang sama"
                disabled=move || !state.ready(true)
                on:click=move |_| to_strategy(&rule_url("/strategi", &state.request()), NavigateOptions::default())
            >"Uji Strategi"</button>
            <SavedScans state=state />
        </PageHeader>

        <div class="grid gap-6 xl:grid-cols-[minmax(0,26rem)_minmax(0,1fr)]">
            <div class="space-y-5">
                <section class="panel space-y-3 p-4" aria-label="Modal">
                    <h2 class="font-display text-lg font-semibold">"Modal"</h2>
                    <div class="grid grid-cols-2 gap-3">
                        <label class="col-span-2 flex flex-col gap-1 text-xs text-muted">
                            "Modal awal (Rp)"
                            <input
                                class="num w-full"
                                inputmode="numeric"
                                prop:value=move || capital.get()
                                on:input=move |ev| capital.set(event_target_value(&ev))
                            />
                        </label>
                        <label class="flex flex-col gap-1 text-xs text-muted">
                            "Posisi bersamaan"
                            <input
                                class="num w-full"
                                inputmode="numeric"
                                prop:value=move || positions.get()
                                on:input=move |ev| positions.set(event_target_value(&ev))
                            />
                        </label>
                        <label class="flex flex-col gap-1 text-xs text-muted">
                            "Cara jual"
                            <select
                                class="w-full"
                                prop:value=move || exit.get()
                                on:change=move |ev| exit.set(event_target_value(&ev))
                            >
                                <option value="trailing">"Trailing stop"</option>
                                {SimulationRequest::HOLD_DAYS.map(|d| view! { <option value=d.to_string()>{format!("Setelah {d} hari")}</option> }).collect_view()}
                            </select>
                        </label>
                    </div>
                    <p class="text-xs leading-relaxed text-muted">
                        {move || match settings() {
                            Err(e) => view! { <span class="text-down">{e}</span> }.into_any(),
                            Ok((m, n)) => format!("Tiap posisi sekitar {} (modal dibagi {n}).", format::money(m / f64::from(n))).into_any(),
                        }}
                    </p>
                </section>
                <RuleForm state=state presets=presets running=running action="Simulasikan" run=run historical=true />
            </div>

            <section aria-live="polite" class="min-w-0">
                {move || match result.get() {
                    _ if running.get() => view! {
                        <div class="space-y-4">
                            <p class="text-sm text-muted">"Menjalankan aturan di setiap hari dalam riwayat semua saham. Biasanya kurang dari setengah menit…"</p>
                            <Skeleton class="h-96" />
                        </div>
                    }.into_any(),
                    None => view! {
                        <div class="panel flex h-full min-h-64 flex-col items-center justify-center px-6 py-12 text-center">
                            <p class="font-display text-2xl font-semibold">"Seberapa dalam modalmu bisa turun?"</p>
                            <p class="mt-2 max-w-md text-sm text-muted">
                                "Rata-rata per sinyal bisa tampak bagus, tapi uangmu terbatas: sebagian sinyal terlewat karena modal sedang terpakai, dan rugi beruntun menggerus modal. Simulasi ini menjalankan aturanmu hari demi hari selama 5 tahun."
                            </p>
                        </div>
                    }.into_any(),
                    Some(Err(e)) => view! { <ErrorNote message=e.message /> }.into_any(),
                    Some(Ok(d)) => view! { <Report d=d /> }.into_any(),
                }}
            </section>
        </div>
    }
}

fn drawdown_text(d: &DrawdownDto) -> String {
    if d.pct >= 0.0 {
        return "Tidak pernah turun dari puncaknya.".into();
    }
    let recovery = match &d.recovered {
        Some(r) => format!("baru pulih {}", format::date(r)),
        None => "dan belum pulih sampai akhir simulasi".into(),
    };
    format!("Turun {}% dari puncak {} ke {}, {recovery}.", format::number(-d.pct, 2), format::date(&d.peak), format::date(&d.trough))
}

#[component]
fn Report(d: SimulationDto) -> impl IntoView {
    let wins = d.trades.iter().filter(|t| t.ret > 0.0).count();
    let closed = d.trades.len();
    let beat = d.ihsg_return.map(|i| d.total_return - i);
    let headline = format!("{} menjadi {}", format::money(d.capital), format::money(d.final_equity));
    let tone = format::tone(Some(d.total_return));
    let comparison = match beat {
        Some(b) if b > 0.0 => format!("Lebih baik {} dari membeli IHSG di hari pertama.", points(b)),
        Some(b) => format!("Lebih buruk {} dari membeli IHSG di hari pertama.", points(b)),
        None => "Data IHSG tidak tersedia untuk pembanding.".into(),
    };
    let skipped = d.skipped_full + d.skipped_cash;
    let skipped_note = (d.signals > 0 && skipped * 2 > d.signals).then(|| {
        format!(
            " {} dari {} sinyal terlewat karena modal sedang terpakai, jadi hasilnya sangat bergantung pada sinyal mana yang kebetulan datang lebih dulu.",
            format::number(skipped as f64, 0),
            format::number(d.signals as f64, 0)
        )
    });
    let items = [
        ("Hasil total", format::pct(Some(d.total_return)), format::tone(Some(d.total_return))),
        ("Per tahun", format::pct(Some(d.cagr)), format::tone(Some(d.cagr))),
        ("IHSG, periode sama", format::pct(d.ihsg_return), format::tone(d.ihsg_return)),
        ("Penurunan terdalam", format::pct(Some(d.drawdown.pct)), "text-down"),
        ("Penurunan terdalam IHSG", format::pct(d.ihsg_drawdown.as_ref().map(|x| x.pct)), "text-down"),
        (
            "Transaksi untung",
            if closed == 0 { "–".into() } else { format!("{}% dari {}", format::number(wins as f64 / closed as f64 * 100.0, 0), format::number(closed as f64, 0)) },
            "",
        ),
        ("Rata-rata modal terpakai", format!("{}%", format::number(d.exposure, 0)), ""),
        ("Sinyal terlewat", format!("{} dari {}", format::number(skipped as f64, 0), format::number(d.signals as f64, 0)), ""),
        ("Total biaya", format::money(d.costs), ""),
    ];
    let series = vec![
        LineSeries {
            name: "Simulasi".into(),
            color: "brass".into(),
            points: d.curve.iter().map(|p| LinePoint { time: p.date.clone(), value: p.equity }).collect(),
        },
        LineSeries {
            name: "IHSG".into(),
            color: "muted".into(),
            points: d.curve.iter().filter_map(|p| p.ihsg.map(|v| LinePoint { time: p.date.clone(), value: v })).collect(),
        },
    ];
    let trades = d.trades.clone();
    let spread = d.spread.clone().map(|x| {
        let beat = x.beat_ihsg.map(|b| format!(" Mengalahkan IHSG di {}% percobaan.", format::number(b, 0))).unwrap_or_default();
        view! {
            <div class="mt-5 rounded-lg border border-line p-4">
                <h3 class="font-display text-base font-semibold">"Seberapa besar faktor kebetulan?"</h3>
                <p class="mt-1 text-sm leading-relaxed text-muted">
                    {format!(
                        "Pada hari dengan lebih banyak sinyal daripada posisi kosong, angka di atas mendahulukan saham paling likuid. Kalau sinyal pada hari yang sama diambil acak ({} percobaan), hasil totalnya antara {} dan {} untuk 8 dari 10 percobaan, dengan nilai tengah {}. Penurunan terdalamnya umumnya {}, dan {} di 10% percobaan terburuk.{beat}",
                        x.runs,
                        format::pct(Some(x.return_p10)),
                        format::pct(Some(x.return_p90)),
                        format::pct(Some(x.return_median)),
                        format::pct(Some(x.drawdown_median)),
                        format::pct(Some(x.drawdown_p10)),
                    )}
                </p>
            </div>
        }
    });
    view! {
        <section class="panel mb-6 p-5">
            <h2 class=format!("num font-display text-2xl font-semibold {tone}")>{headline}</h2>
            <p class="mb-5 mt-1 max-w-2xl text-sm leading-relaxed text-muted">
                {format!("{comparison} {}", drawdown_text(&d.drawdown))}
                {skipped_note}
            </p>
            <dl class="grid grid-cols-2 gap-x-6 gap-y-4 md:grid-cols-3">
                {items.into_iter().map(|(label, value, tone)| view! {
                    <div>
                        <dt class="text-xs text-muted">{label}</dt>
                        <dd class=format!("num mt-0.5 text-lg {tone}")>{value}</dd>
                    </div>
                }).collect_view()}
            </dl>
            {spread}
        </section>

        <section class="panel mb-6 p-4">
            <h2 class="mb-3 font-display text-lg font-semibold">"Nilai modal dari waktu ke waktu"</h2>
            <LineChart series=series height=320 />
        </section>

        <Yearly d=&d />
        <Trades trades=trades />
        <HowToRead />
    }
}

fn points(v: f64) -> String {
    format!("{} poin persen", format::number(v.abs(), 2))
}

#[component]
fn Yearly<'a>(d: &'a SimulationDto) -> impl IntoView + use<> {
    let rows = d.yearly.clone();
    view! {
        <section class="panel mb-6 overflow-hidden">
            <h2 class="border-b border-line px-4 py-3 font-display text-lg font-semibold">"Per tahun"</h2>
            <div class="overflow-x-auto">
                <table class="w-full whitespace-nowrap text-sm">
                    <thead class="border-b border-line text-left">
                        <tr>
                            <th scope="col" class="px-3 py-2.5 font-normal"><span class="eyebrow">"Tahun"</span></th>
                            <th scope="col" class="px-3 py-2.5 text-right font-normal"><span class="eyebrow">"Simulasi"</span></th>
                            <th scope="col" class="px-3 py-2.5 text-right font-normal"><span class="eyebrow">"IHSG"</span></th>
                        </tr>
                    </thead>
                    <tbody>
                        {rows.into_iter().map(|y| view! {
                            <tr class="border-b border-line/50 last:border-0">
                                <th scope="row" class="num px-3 py-2.5 text-left font-normal">{y.year}</th>
                                <td class=format!("num px-3 py-2.5 text-right {}", format::tone(Some(y.ret)))>{format::pct(Some(y.ret))}</td>
                                <td class=format!("num px-3 py-2.5 text-right {}", format::tone(y.ihsg))>{format::pct(y.ihsg)}</td>
                            </tr>
                        }).collect_view()}
                    </tbody>
                </table>
            </div>
            <p class="border-t border-line px-4 py-3 text-xs leading-relaxed text-muted">
                "Tahun pertama dan terakhir tidak penuh: dihitung dari hari pertama dan sampai hari terakhir simulasi."
            </p>
        </section>
    }
}

#[component]
fn Trades(trades: Vec<SimTradeDto>) -> impl IntoView {
    let total = trades.len();
    let all = RwSignal::new(false);
    let trades = StoredValue::new(trades);
    let row = |t: SimTradeDto| {
        let exit = t.exit_date.as_deref().map_or_else(|| "masih dipegang".to_string(), format::date);
        view! {
            <tr class="border-b border-line/50 last:border-0">
                <th scope="row" class="px-3 py-2.5 text-left font-normal">
                    <a class="font-medium text-paper hover:text-brass" href=format!("/stock/{}", t.ticker)>{t.ticker.clone()}</a>
                </th>
                <td class=format!("num px-3 py-2.5 text-right {}", format::tone(Some(t.ret)))>{format::pct(Some(t.ret))}</td>
                <td class=format!("num px-3 py-2.5 text-right {}", format::tone(Some(t.profit)))>{format::money_change(t.profit)}</td>
                <td class="num px-3 py-2.5 text-right">{format!("{} · {}", format::date(&t.entry_date), format::price(t.entry_price))}</td>
                <td class="num px-3 py-2.5 text-right">{format!("{exit} · {}", format::price(t.exit_price))}</td>
                <td class="num px-3 py-2.5 text-right">{format::number(t.lots as f64, 0)}</td>
            </tr>
        }
    };
    view! {
        <section class="panel mb-6 overflow-hidden">
            <h2 class="border-b border-line px-4 py-3 font-display text-lg font-semibold">
                {format!("Transaksi ({})", format::number(total as f64, 0))}
            </h2>
            <div class="overflow-x-auto">
                <table class="w-full whitespace-nowrap text-sm">
                    <thead class="border-b border-line text-left">
                        <tr>
                            {["Saham", "Hasil", "Untung/rugi", "Beli", "Jual", "Lot"]
                                .into_iter()
                                .enumerate()
                                .map(|(i, h)| view! {
                                    <th scope="col" class=if i == 0 { "px-3 py-2.5 font-normal" } else { "px-3 py-2.5 text-right font-normal" }>
                                        <span class="eyebrow">{h}</span>
                                    </th>
                                })
                                .collect_view()}
                        </tr>
                    </thead>
                    <tbody>
                        {move || {
                            let n = if all.get() { total } else { TRADES_SHOWN };
                            trades.with_value(|t| t.iter().take(n).cloned().map(row).collect_view())
                        }}
                    </tbody>
                </table>
            </div>
            {(total > TRADES_SHOWN).then(|| view! {
                <div class="border-t border-line px-4 py-3">
                    <button class="btn !py-1 text-xs" on:click=move |_| all.update(|a| *a = !*a)>
                        {move || if all.get() { "Tampilkan lebih sedikit".to_string() } else { format!("Tampilkan semua {}", format::number(total as f64, 0)) }}
                    </button>
                </div>
            })}
        </section>
    }
}

#[component]
fn HowToRead() -> impl IntoView {
    view! {
        <section class="panel p-5 text-sm leading-relaxed text-muted">
            <h2 class="mb-2 font-display text-lg font-semibold text-paper">"Cara membaca"</h2>
            <ul class="list-disc space-y-1.5 pl-5">
                <li>"Sinyal dihitung pada hari sebuah saham baru memenuhi aturan, lalu dibeli di harga pembukaan hari berikutnya dalam lot penuh. Sinyal dilewati kalau sahamnya tidak bisa dibeli: tidak ada transaksi, atau terkunci di auto reject atas."</li>
                <li>"Modal dibagi rata: tiap posisi memakai nilai modal hari sebelumnya dibagi jumlah posisi. Kalau semua posisi terisi atau saham itu sedang dipegang, sinyal dilewati. Kalau ada lebih banyak sinyal daripada posisi kosong, saham dengan nilai transaksi terbesar didahulukan."</li>
                <li>"Trailing stop: dijual saat penutupan di bawah high tertinggi sejak beli dikurangi 3 × ATR 22, paling lama 60 hari bursa. Biaya beli 0,15% dan jual 0,25% sudah dihitung. Dividen tidak dihitung."</li>
                <li>"Penurunan terdalam adalah kerugian terbesar dari puncak nilai modal sebelumnya. Tanyakan pada diri sendiri: kalau ini terjadi pada uangmu, apakah kamu tetap menjalankan aturannya?"</li>
                <li>"Harga dianggap terisi penuh di pembukaan. Untuk saham yang sepi, membeli atau menjual dalam jumlah besar bisa menggeser harga. Hasil masa lalu tidak menjamin hasil ke depan."</li>
            </ul>
        </section>
    }
}
