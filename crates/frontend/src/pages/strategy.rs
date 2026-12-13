use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_navigate, use_query_map};
use shared::{ScanRequest, StrategyDto, StrategyStatsDto, StrategyVerdict};

use crate::api::{self, ApiFailure};
use crate::components::ui::{ErrorNote, PageHeader, Skeleton};
use crate::format;
use crate::scanner::form::{RuleForm, SavedScans, ScanState, rule_url};

/// Judul dan warna kesimpulan.
fn verdict_title(v: StrategyVerdict) -> (&'static str, &'static str) {
    match v {
        StrategyVerdict::Works => ("Terbukti memilih saham yang lebih baik", "text-up"),
        StrategyVerdict::Unproven => ("Belum terbukti, bisa jadi kebetulan", "text-brass"),
        StrategyVerdict::NoEdge => ("Tidak lebih baik daripada saham lain", "text-down"),
        StrategyVerdict::Avoid => ("Tanda untuk menghindar", "text-down"),
        StrategyVerdict::TooFew => ("Sinyal terlalu sedikit", "text-muted"),
    }
}

fn points(v: f64) -> String {
    format!("{} poin", format::number(v.abs(), 2))
}

fn verdict_text(v: StrategyVerdict, s: &StrategyStatsDto, cost: f64) -> String {
    let edge = points(s.edge.unwrap_or_default());
    let margin = points(s.margin.unwrap_or_default());
    // Rata-rata positif dengan median negatif: hasilnya ditopang segelintir saham.
    let few = if s.stats.avg.is_some_and(|a| a > cost) && s.stats.median.is_some_and(|m| m < 0.0) {
        " Tapi lebih dari separuh sinyal berakhir turun: rata-ratanya ditopang segelintir saham yang melonjak, jadi batasi kerugian dan jangan bertaruh besar di satu saham."
    } else {
        ""
    };
    match v {
        StrategyVerdict::Works => {
            let net = s.stats.avg.unwrap_or_default() - cost;
            let tail = if net > 0.0 {
                format!("Rata-rata setelah biaya {}.", format::pct(Some(net)))
            } else {
                format!("Tapi rata-rata setelah biaya masih {}, jadi belum menguntungkan kalau dibeli begitu saja.", format::pct(Some(net)))
            };
            format!("Unggul {edge} dari saham lain di hari yang sama, di periode awal maupun akhir, melebihi batas kebetulan {margin}. {tail}{few}")
        }
        StrategyVerdict::Unproven => format!(
            "Unggul {edge}, tapi tidak bertahan di kedua periode atau masih di dalam batas kebetulan ({margin}). Jangan dijadikan dasar membeli."
        ),
        StrategyVerdict::NoEdge => "Saham yang dipilih aturan ini tidak mengungguli saham lain yang dibeli di hari yang sama.".into(),
        StrategyVerdict::Avoid => format!(
            "Setelah aturan ini terpenuhi, saham rata-rata {edge} lebih lemah daripada saham lain, di kedua periode. Berguna untuk menyaring saham yang sebaiknya tidak dibeli."
        ),
        StrategyVerdict::TooFew => {
            "Butuh minimal 30 sinyal di periode awal dan 30 di periode akhir. Longgarkan kondisi atau filter sahamnya.".into()
        }
    }
}

#[component]
pub fn StrategyTest() -> impl IntoView {
    let state = ScanState::new();
    let result = RwSignal::new(None::<Result<StrategyDto, ApiFailure>>);
    let running = RwSignal::new(false);
    let horizon = RwSignal::new(2usize);
    let presets = LocalResource::new(api::presets);
    let navigate = use_navigate();

    let run = Callback::new(move |()| {
        let req = state.request();
        running.set(true);
        navigate(&rule_url("/strategi", &req), NavigateOptions { replace: true, scroll: false, ..Default::default() });
        spawn_local(async move {
            result.set(Some(api::strategy(&req).await));
            running.set(false);
        });
    });
    // Dibuka dari Scanner atau bookmark: langsung jalankan aturannya.
    let query = use_query_map().get_untracked();
    if let Some(req) = query.get("q").and_then(|q| serde_json::from_str::<ScanRequest>(&q).ok()) {
        state.load(&req);
        run.run(());
    }

    let eyebrow = move || match result.get() {
        Some(Ok(d)) => format!("Uji historis · {} – {} · {} saham", format::date(&d.from), format::date(&d.to), d.tickers),
        _ => "Uji historis aturan buatan sendiri".into(),
    };
    let to_scanner = use_navigate();
    let to_simulation = use_navigate();
    view! {
        <PageHeader eyebrow=Signal::derive(eyebrow) title="Uji Strategi">
            <button
                class="btn"
                title="Cari saham yang cocok hari ini"
                disabled=move || !state.ready(true)
                on:click=move |_| to_scanner(&rule_url("/scanner", &state.request()), NavigateOptions::default())
            >"Pindai hari ini"</button>
            <button
                class="btn"
                title="Jalankan aturan ini dengan modal dan jumlah posisi terbatas"
                disabled=move || !state.ready(true)
                on:click=move |_| to_simulation(&rule_url("/simulasi", &state.request()), NavigateOptions::default())
            >"Simulasikan modal"</button>
            <SavedScans state=state />
        </PageHeader>

        <div class="grid gap-6 xl:grid-cols-[minmax(0,26rem)_minmax(0,1fr)]">
            <RuleForm state=state presets=presets running=running action="Uji strategi" run=run historical=true />

            <section aria-live="polite" class="min-w-0">
                {move || match result.get() {
                    _ if running.get() => view! {
                        <div class="space-y-4">
                            <p class="text-sm text-muted">"Menguji aturan di setiap hari dalam riwayat semua saham. Biasanya kurang dari setengah menit…"</p>
                            <Skeleton class="h-96" />
                        </div>
                    }.into_any(),
                    None => view! {
                        <div class="panel flex h-full min-h-64 flex-col items-center justify-center px-6 py-12 text-center">
                            <p class="font-display text-2xl font-semibold">"Apakah aturanmu benar-benar bekerja?"</p>
                            <p class="mt-2 max-w-md text-sm text-muted">
                                "Susun kondisi atau pilih preset, lalu uji. Hasilnya dibandingkan dengan saham lain di hari yang sama, sehingga pasar yang sedang naik tidak membuat aturan tampak bagus."
                            </p>
                        </div>
                    }.into_any(),
                    Some(Err(e)) => view! { <ErrorNote message=e.message /> }.into_any(),
                    Some(Ok(d)) => view! { <Report d=d horizon=horizon /> }.into_any(),
                }}
            </section>
        </div>
    }
}

#[component]
fn Report(d: StrategyDto, horizon: RwSignal<usize>) -> impl IntoView {
    let horizons = d.horizons.clone();
    let d = StoredValue::new(d);
    view! {
        <div class="mb-5 flex flex-wrap items-center gap-2">
            <span class="eyebrow mr-1">"Dipegang"</span>
            {horizons.into_iter().enumerate().map(|(k, h)| view! {
                <button
                    class=move || if horizon.get() == k { "btn-primary" } else { "btn" }
                    aria-pressed=move || (horizon.get() == k).to_string()
                    on:click=move |_| horizon.set(k)
                >{format!("{h} hari")}</button>
            }).collect_view()}
        </div>
        {move || d.with_value(|d| view! { <Summary d=d k=horizon.get() /> })}
        {move || d.with_value(|d| view! { <Periods d=d k=horizon.get() /> })}
        <HowToRead />
    }
}

#[component]
fn Summary<'a>(d: &'a StrategyDto, k: usize) -> impl IntoView + use<> {
    let s = d.all[k].clone();
    let (title, tone) = verdict_title(d.verdicts[k]);
    let text = verdict_text(d.verdicts[k], &s, d.cost_pct);
    let none = || "–".to_string();
    let edge = match (s.edge, s.margin) {
        (Some(_), Some(m)) => format!("{} ± {}", format::pct(s.edge), format::number(m, 2)),
        _ => format::pct(s.edge),
    };
    let items = [
        ("Rata-rata setelah sinyal", format::pct(s.stats.avg), format::tone(s.stats.avg)),
        ("Saham lain, hari yang sama", format::pct(s.same_day), format::tone(s.same_day)),
        ("Selisih ± batas kebetulan", edge, format::tone(s.edge)),
        ("Untung setelah biaya", s.stats.hit_rate.map_or_else(none, |v| format!("{}%", format::number(v, 1))), ""),
        ("Median", format::pct(s.stats.median), format::tone(s.stats.median)),
        ("5% terburuk", format::pct(s.stats.p5), "text-down"),
    ];
    view! {
        <section class="panel mb-6 p-5">
            <div class="mb-1 flex flex-wrap items-baseline justify-between gap-3">
                <h2 class=format!("font-display text-2xl font-semibold {tone}")>{title}</h2>
                <span class="num text-sm text-muted">{format!("{} sinyal", format::number(s.stats.count as f64, 0))}</span>
            </div>
            <p class="mb-5 max-w-2xl text-sm leading-relaxed text-muted">{text}</p>
            <dl class="grid grid-cols-2 gap-x-6 gap-y-4 md:grid-cols-3">
                {items.into_iter().map(|(label, value, tone)| view! {
                    <div>
                        <dt class="text-xs text-muted">{label}</dt>
                        <dd class=format!("num mt-0.5 text-lg {tone}")>{value}</dd>
                    </div>
                }).collect_view()}
            </dl>
        </section>
    }
}

#[component]
fn Periods<'a>(d: &'a StrategyDto, k: usize) -> impl IntoView + use<> {
    let row = |label: String, s: &StrategyStatsDto, strong: bool| {
        let s = s.clone();
        let class = if strong { "border-b border-line bg-raised/40" } else { "border-b border-line/50 last:border-0" };
        view! {
            <tr class=class>
                <th scope="row" class="px-3 py-2.5 text-left font-normal">{label}</th>
                <td class=format!("num px-3 py-2.5 text-right {}", format::tone(s.edge))>{format::pct(s.edge)}</td>
                <td class="num px-3 py-2.5 text-right">{format::number(s.stats.count as f64, 0)}</td>
                <td class=format!("num px-3 py-2.5 text-right {}", format::tone(s.stats.avg))>{format::pct(s.stats.avg)}</td>
                <td class=format!("num px-3 py-2.5 text-right {}", format::tone(s.same_day))>{format::pct(s.same_day)}</td>
                <td class=format!("num px-3 py-2.5 text-right {}", format::tone(s.stats.median))>{format::pct(s.stats.median)}</td>
            </tr>
        }
    };
    let split = format::date(&d.split);
    view! {
        <section class="panel mb-6 overflow-hidden">
            <h2 class="border-b border-line px-4 py-3 font-display text-lg font-semibold">"Apakah konsisten?"</h2>
            <div class="overflow-x-auto">
                <table class="w-full whitespace-nowrap text-sm">
                    <thead class="border-b border-line text-left">
                        <tr>
                            {["Periode", "Selisih", "Sinyal", "Rata-rata", "Saham lain", "Median"]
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
                        {row(format!("Awal, sebelum {split}"), &d.early[k], true)}
                        {row(format!("Akhir, mulai {split}"), &d.late[k], true)}
                        {d.yearly.iter().map(|y| row(y.year.to_string(), &y.stats[k], false)).collect_view()}
                    </tbody>
                </table>
            </div>
            <p class="border-t border-line px-4 py-3 text-xs leading-relaxed text-muted">
                "Aturan yang benar-benar bekerja unggul di kedua periode dan di sebagian besar tahun, bukan hanya di satu tahun yang bagus."
            </p>
        </section>
    }
}

#[component]
fn HowToRead() -> impl IntoView {
    view! {
        <section class="panel p-5 text-sm leading-relaxed text-muted">
            <h2 class="mb-2 font-display text-lg font-semibold text-paper">"Cara membaca"</h2>
            <ul class="list-disc space-y-1.5 pl-5">
                <li>"Sinyal dihitung pada hari sebuah saham baru memenuhi aturan. Posisi dianggap dibeli di harga pembukaan hari berikutnya, lalu dijual di penutupan hari ke-5, 10, atau 20 setelah sinyal."</li>
                <li>"Saham lain adalah rata-rata semua saham yang lolos filter harga, nilai transaksi, sektor, papan, dan watchlist pada hari yang sama. Selisihnya menunjukkan kemampuan memilih saham, terlepas dari arah pasar."</li>
                <li>"Sinyal dilewati kalau sahamnya tidak bisa dibeli keesokan harinya: tidak ada transaksi (misalnya disuspensi), atau terkunci di batas auto reject atas sepanjang hari."</li>
                <li>"Batas kebetulan: selisih yang lebih kecil dari angka ini bisa muncul tanpa aturannya benar-benar bekerja."</li>
                <li>"Jangan mengubah-ubah aturan sampai hasilnya bagus. Kalau puluhan aturan acak dicoba, beberapa akan tampak terbukti hanya karena kebetulan. Mulailah dari alasan yang masuk akal, lalu uji."</li>
                <li>"Harga masa lalu sudah disesuaikan dengan split dan dividen, jadi filter harga minimum bisa sedikit berbeda dari harga saat itu. Saham yang delisting sebelum aplikasi ini dipasang tidak ada di data."</li>
                <li>"Hasil masa lalu tidak menjamin hasil ke depan."</li>
            </ul>
        </section>
    }
}
