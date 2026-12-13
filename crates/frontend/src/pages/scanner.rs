use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_navigate, use_query_map};
use shared::{QualityLevel, ScanRequest, ScanResultDto, ScanRowDto, WinRateDto};

use crate::api::{self, ApiFailure};
use crate::components::ui::{Change, ErrorNote, NoData, PageHeader, QualityBadge, SignalBadge, Skeleton, on_data_change};
use crate::format;
use crate::scanner::form::{RuleForm, SavedScans, ScanState, rule_url};

#[component]
pub fn Scanner() -> impl IntoView {
    let state = ScanState::new();
    let result = RwSignal::new(None::<Result<ScanResultDto, ApiFailure>>);
    let running = RwSignal::new(false);
    let presets = LocalResource::new(api::presets);
    let navigate = use_navigate();

    // Urutan tabel hasil disimpan di sini supaya tetap saat hasil diperbarui otomatis.
    let sort = RwSignal::new(None::<(SortKey, bool)>);
    // Scan terakhir yang dijalankan; diulang otomatis setiap ada data harga baru.
    let last_req = RwSignal::new(None::<ScanRequest>);
    on_data_change(move || {
        if let Some(req) = last_req.get_untracked() {
            spawn_local(async move {
                let r = api::scan(&req).await;
                // Pertahankan hasil lama kalau server sedang bermasalah sesaat.
                if r.is_ok() {
                    result.set(Some(r));
                }
            });
        }
    });

    let run = move || {
        let req = state.request();
        last_req.set(Some(req.clone()));
        sort.set(None);
        running.set(true);
        navigate(&rule_url("/scanner", &req), NavigateOptions { replace: true, scroll: false, ..Default::default() });
        spawn_local(async move {
            let r = api::scan(&req).await;
            result.set(Some(r));
            running.set(false);
        });
    };

    // Isi awal dari URL: ?q=<json> (bookmark), ?preset=<id>, atau ?watchlist=<id>.
    let query = use_query_map().get_untracked();
    let initial_q = query.get("q").and_then(|q| serde_json::from_str::<ScanRequest>(&q).ok());
    let initial_preset = query.get("preset");
    let initial_watchlist = query.get("watchlist").and_then(|w| w.parse::<i64>().ok());
    if let Some(req) = &initial_q {
        state.load(req);
        run();
    } else if let Some(id) = initial_watchlist {
        state.universe.update(|u| {
            u.watchlist_id = Some(id);
            u.min_avg_value_20d = None;
        });
    }
    if let Some(id) = initial_preset {
        let run = run.clone();
        Effect::new(move |done: Option<bool>| {
            if done == Some(true) {
                return true;
            }
            match presets.get() {
                Some(Ok(list)) => {
                    if let Some(p) = list.iter().find(|p| p.id == id) {
                        state.load(&p.request);
                        state.preset.set(Some(p.id.clone()));
                        run();
                    }
                    true
                }
                _ => false,
            }
        });
    }

    let run = Callback::new(move |()| run());
    let test_rules = use_navigate();
    view! {
        <PageHeader eyebrow="Penyaringan teknikal" title="Scanner">
            <button
                class="btn"
                title="Uji aturan ini di riwayat harga"
                disabled=move || !state.ready(true)
                on:click=move |_| test_rules(&rule_url("/strategi", &state.request()), NavigateOptions::default())
            >"Uji di riwayat"</button>
            <SavedScans state=state />
        </PageHeader>

        <div class="grid gap-6 xl:grid-cols-[minmax(0,26rem)_minmax(0,1fr)]">
            <RuleForm state=state presets=presets running=running action="Jalankan scan" run=run />

            <section aria-live="polite" class="min-w-0">
                {move || match result.get() {
                    None if running.get() => view! { <Skeleton class="h-96" /> }.into_any(),
                    None => view! {
                        <div class="panel flex h-full min-h-64 flex-col items-center justify-center px-6 py-12 text-center">
                            <p class="font-display text-2xl font-semibold">"Susun kondisi, lalu jalankan scan"</p>
                            <p class="mt-2 max-w-md text-sm text-muted">
                                "Atau pilih preset di kiri. Hasil dihitung dari 300 hari bursa terakhir semua saham yang tersimpan."
                            </p>
                        </div>
                    }
                        .into_any(),
                    Some(Err(e)) if e.status == 503 => view! { <NoData /> }.into_any(),
                    Some(Err(e)) => view! { <ErrorNote message=e.message /> }.into_any(),
                    Some(Ok(r)) => view! { <Results result=r dim=running sort=sort /> }.into_any(),
                }}
            </section>
        </div>
    }
}

#[derive(Clone, PartialEq)]
enum SortKey {
    Ticker,
    Close,
    Change,
    Volume,
    Value,
    Column(String),
    Signal,
    Quality,
    WinRate,
}

fn sort_value(row: &ScanRowDto, key: &SortKey) -> Option<f64> {
    match key {
        SortKey::Ticker => None,
        SortKey::Close => Some(row.close),
        SortKey::Change => row.change_pct,
        SortKey::Volume => Some(row.volume),
        SortKey::Value => row.avg_value_20,
        SortKey::Column(k) => row.values.get(k).copied().flatten(),
        SortKey::Signal => row.signal.as_ref().map(|s| f64::from(s.score)),
        // Sehat paling atas saat diurutkan menurun.
        SortKey::WinRate => row.win_rate.filter(|w| w.signals >= WinRateDto::MIN_SIGNALS).map(|w| w.rate()),
        SortKey::Quality => row.quality.map(|q| 3.0 - QualityLevel::ALL.iter().position(|x| *x == q).unwrap_or(3) as f64),
    }
}

#[component]
fn Results(result: ScanResultDto, dim: RwSignal<bool>, sort: RwSignal<Option<(SortKey, bool)>>) -> impl IntoView {
    let columns = result.columns.clone();
    let rows = result.rows.clone();
    let sorted = move || {
        let mut rows = rows.clone();
        if let Some((key, desc)) = sort.get() {
            rows.sort_by(|a, b| {
                let o = if key == SortKey::Ticker {
                    a.ticker.cmp(&b.ticker)
                } else {
                    match (sort_value(a, &key), sort_value(b, &key)) {
                        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
                        (Some(_), None) => std::cmp::Ordering::Greater,
                        (None, Some(_)) => std::cmp::Ordering::Less,
                        (None, None) => std::cmp::Ordering::Equal,
                    }
                };
                if desc { o.reverse() } else { o }
            });
        }
        rows
    };
    let header = move |label: String, key: SortKey, align: &'static str| {
        let k = key.clone();
        let indicator = move || match sort.get() {
            Some((s, desc)) if s == k => if desc { " ↓" } else { " ↑" },
            _ => "",
        };
        view! {
            <th scope="col" class=format!("px-3 py-2.5 font-normal {align}")>
                <button
                    class="eyebrow whitespace-nowrap hover:text-paper"
                    on:click=move |_| {
                        let desc = match sort.get_untracked() {
                            Some((s, d)) if s == key => !d,
                            _ => key != SortKey::Ticker,
                        };
                        sort.set(Some((key.clone(), desc)));
                    }
                >
                    {label}
                    {indicator}
                </button>
            </th>
        }
    };

    let total = result.total_matched;
    let shown = result.rows.len();
    view! {
        <div class=move || if dim.get() { "opacity-50 transition-opacity" } else { "transition-opacity" }>
            <div class="mb-3 flex flex-wrap items-baseline justify-between gap-2">
                <p>
                    <span class="num font-display text-3xl font-bold text-brass">{total}</span>
                    <span class="ml-2 text-muted">"saham cocok"</span>
                </p>
                <p class="text-xs text-muted">
                    {format!("Per penutupan {}", format::date(&result.as_of))}
                    {(total > shown).then(|| format!(" · menampilkan {shown} teratas"))}
                </p>
            </div>
            {if total == 0 {
                view! {
                    <div class="panel px-6 py-12 text-center">
                        <p class="font-display text-xl font-semibold">"Tidak ada saham yang memenuhi semua kondisi"</p>
                        <p class="mt-2 text-sm text-muted">
                            "Longgarkan salah satu kondisi, perpanjang “dalam N hari”, atau turunkan filter nilai transaksi."
                        </p>
                    </div>
                }
                    .into_any()
            } else {
                view! {
                    <div class="panel overflow-x-auto">
                        <table class="w-full whitespace-nowrap text-sm">
                            <thead class="border-b border-line text-left">
                                <tr>
                                    {header("Kode".into(), SortKey::Ticker, "text-left")}
                                    <th scope="col" class="px-3 py-2.5 font-normal"><span class="eyebrow">"Nama"</span></th>
                                    {header("Harga".into(), SortKey::Close, "text-right")}
                                    {header("1H".into(), SortKey::Change, "text-right")}
                                    {header("Volume".into(), SortKey::Volume, "text-right")}
                                    {header("Nilai 20H".into(), SortKey::Value, "text-right")}
                                    {header("Sinyal".into(), SortKey::Signal, "text-left")}
                                    {header("Fundamental".into(), SortKey::Quality, "text-left")}
                                    {header("Win rate".into(), SortKey::WinRate, "text-right")}
                                    <th scope="col" class="px-3 py-2.5 text-left font-normal"><span class="eyebrow">"Risiko"</span></th>
                                    {columns
                                        .iter()
                                        .map(|c| header(c.label.clone(), SortKey::Column(c.key.clone()), "text-right"))
                                        .collect_view()}
                                </tr>
                            </thead>
                            <tbody>
                                {move || {
                                    let cols = columns.clone();
                                    sorted()
                                        .into_iter()
                                        .map(|r| {
                                            let href = format!("/stock/{}", r.ticker);
                                            view! {
                                                <tr class="border-b border-line/50 last:border-0 hover:bg-raised">
                                                    <td class="px-3 py-2">
                                                        <a href=href class="num font-medium text-brass hover:underline">{r.ticker.clone()}</a>
                                                    </td>
                                                    <td class="max-w-56 truncate px-3 py-2 text-muted" title=r.name.clone()>{format::short_name(&r.name)}</td>
                                                    <td class="num px-3 py-2 text-right">{format::price(r.close)}</td>
                                                    <td class="px-3 py-2 text-right"><Change value=r.change_pct /></td>
                                                    <td class="num px-3 py-2 text-right text-muted">{format::compact(r.volume)}</td>
                                                    <td class="num px-3 py-2 text-right text-muted">
                                                        {r.avg_value_20.map(format::rupiah).unwrap_or_else(|| "–".into())}
                                                    </td>
                                                    <td class="px-3 py-2">
                                                        {r.signal.clone().map(|s| view! { <SignalBadge level=s.level title=format!("Skor {}: {}", s.score, s.reasons.join("; ")) /> })}
                                                    </td>
                                                    <td class="px-3 py-2">
                                                        {r.quality.map(|q| view! { <QualityBadge level=Some(q) /> })}
                                                    </td>
                                                    <td class="px-3 py-2 text-right">{win_rate_cell(r.win_rate)}</td>
                                                    <td class="px-3 py-2"><RiskBadges flags=r.risk.clone() /></td>
                                                    {cols
                                                        .iter()
                                                        .map(|c| {
                                                            let v = r.values.get(&c.key).copied().flatten();
                                                            view! { <td class="num px-3 py-2 text-right">{format::value(v)}</td> }
                                                        })
                                                        .collect_view()}
                                                </tr>
                                            }
                                        })
                                        .collect_view()
                                }}
                            </tbody>
                        </table>
                    </div>
                }
                    .into_any()
            }}
        </div>
    }
}

/// Label risiko ringkas di tabel; detail lengkap ada di tooltip dan halaman saham.
#[component]
fn RiskBadges(flags: Vec<shared::RiskFlagDto>) -> impl IntoView {
    if flags.is_empty() {
        return view! { <span class="text-xs text-muted">"–"</span> }.into_any();
    }
    let extra = flags.len().saturating_sub(2);
    view! {
        <span class="flex items-center gap-1">
            {flags
                .into_iter()
                .take(2)
                .map(|f| {
                    let (tone, _) = crate::pages::stock::risk_style(f.level);
                    let tooltip = format!("{}: {}", f.title, f.detail);
                    view! {
                        <span title=tooltip class=format!("rounded border px-1.5 py-0.5 text-[11px] {tone}")>
                            {f.title}
                        </span>
                    }
                })
                .collect_view()}
            {(extra > 0).then(|| view! { <span class="text-[11px] text-muted">{format!("+{extra}")}</span> })}
        </span>
    }
        .into_any()
}

/// `58% (7/12)`; redup kalau sinyalnya kurang dari minimal (angkanya belum bermakna).
fn win_rate_cell(w: Option<WinRateDto>) -> impl IntoView {
    w.map(|w| {
        let enough = w.signals >= WinRateDto::MIN_SIGNALS;
        let class = if !enough { "num text-muted" } else if w.rate() >= 50.0 { "num text-up" } else { "num" };
        view! {
            <span class=class title=format!("{} dari {} sinyal beli untung setelah 20 hari; rata-rata {}", w.wins, w.signals, format::pct(Some(w.avg_return)))>
                {format!("{:.0}%", w.rate())}
                <span class="ml-1 text-[11px] text-muted">{format!("({}/{})", w.wins, w.signals)}</span>
            </span>
        }
    })
}
