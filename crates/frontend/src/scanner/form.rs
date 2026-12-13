//! Penyusun aturan, dipakai bersama oleh halaman Scanner dan Uji Strategi.

use std::collections::BTreeSet;

use leptos::prelude::*;
use leptos::task::spawn_local;
use shared::{Logic, PresetDto, QualityLevel, SaveScanDto, SavedScanDto, ScanRequest, SignalLevel, Universe, WinRateDto};

use super::builder::{ConditionRow, Row, default_condition};
use crate::api;
use crate::components::ui::{quality_class, signal_class};
use crate::format;

const DEFAULT_LIMIT: u32 = 200;

#[derive(Clone, Copy)]
pub struct ScanState {
    pub rows: RwSignal<Vec<Row>>,
    next_id: RwSignal<u32>,
    pub logic: RwSignal<Logic>,
    pub universe: RwSignal<Universe>,
    pub preset: RwSignal<Option<String>>,
    pub saved: RwSignal<Option<SavedScanDto>>,
}

impl ScanState {
    pub fn new() -> Self {
        Self {
            rows: RwSignal::new(vec![Row { id: 0, cond: default_condition() }]),
            next_id: RwSignal::new(1),
            logic: RwSignal::new(Logic::All),
            universe: RwSignal::new(Universe { min_avg_value_20d: Some(1e9), ..Universe::default() }),
            preset: RwSignal::new(None),
            saved: RwSignal::new(None),
        }
    }

    pub fn request(&self) -> ScanRequest {
        let mut req = ScanRequest::new(self.rows.get_untracked().into_iter().map(|r| r.cond).collect());
        req.logic = self.logic.get_untracked();
        req.universe = self.universe.get_untracked();
        req.limit = DEFAULT_LIMIT;
        req
    }

    pub fn load(&self, req: &ScanRequest) {
        let start = self.next_id.get_untracked();
        let rows: Vec<Row> = req
            .conditions
            .iter()
            .enumerate()
            .map(|(i, c)| Row { id: start + i as u32, cond: c.clone() })
            .collect();
        self.next_id.set(start + rows.len() as u32);
        self.rows.set(rows);
        self.logic.set(req.logic);
        self.universe.set(req.universe.clone());
    }

    fn add(&self) {
        let id = self.next_id.get_untracked();
        self.next_id.set(id + 1);
        self.rows.update(|v| v.push(Row { id, cond: default_condition() }));
    }

    /// Aturannya cukup untuk dijalankan. `historical`: tanpa filter yang tidak punya data masa lalu.
    pub fn ready(&self, historical: bool) -> bool {
        self.rows.with(|v| !v.is_empty())
            || self.universe.with(|u| {
                !u.signals.is_empty() || (!historical && (!u.quality.is_empty() || u.min_win_rate.is_some()))
            })
    }
}

/// Filter fundamental dan win rate hanya punya angka terkini, jadi tidak bisa diuji ke belakang.
fn lacks_history(u: &Universe) -> bool {
    !u.quality.is_empty() || u.min_win_rate.is_some()
}

/// Alamat halaman `path` yang langsung berisi dan menjalankan `req`.
pub fn rule_url(path: &str, req: &ScanRequest) -> String {
    let json = serde_json::to_string(req).unwrap_or_default();
    format!("{path}?q={}", String::from(js_sys::encode_uri_component(&json)))
}

/// Preset, kondisi, dan filter saham. `historical`: hanya yang bisa diuji ke belakang.
#[component]
pub fn RuleForm(
    state: ScanState,
    presets: LocalResource<api::Res<Vec<PresetDto>>>,
    running: RwSignal<bool>,
    action: &'static str,
    #[prop(into)] run: Callback<()>,
    #[prop(optional)] historical: bool,
) -> impl IntoView {
    view! {
        <div class="space-y-5 xl:sticky xl:top-28 xl:self-start">
            <section aria-label="Preset strategi">
                <p class="eyebrow mb-2">"Mulai dari preset"</p>
                <div class="flex flex-wrap gap-2">
                    {move || match presets.get() {
                        Some(Ok(list)) => list
                            .into_iter()
                            .filter(|p| !historical || !lacks_history(&p.request.universe))
                            .map(|p: PresetDto| {
                                let id = p.id.clone();
                                let active = move || state.preset.get().as_deref() == Some(id.as_str());
                                let req = p.request.clone();
                                let pid = p.id.clone();
                                view! {
                                    <button
                                        title=p.description.clone()
                                        class=move || if active() { "chip chip-active" } else { "chip" }
                                        on:click=move |_| {
                                            state.load(&req);
                                            state.preset.set(Some(pid.clone()));
                                            state.saved.set(None);
                                            run.run(());
                                        }
                                    >
                                        {p.name.clone()}
                                    </button>
                                }
                            })
                            .collect_view()
                            .into_any(),
                        _ => ().into_any(),
                    }}
                </div>
            </section>

            <section class="panel p-4" aria-label="Kondisi">
                <div class="mb-3 flex items-center justify-between gap-3">
                    <h2 class="font-display text-lg font-semibold">"Kondisi"</h2>
                    <div class="flex rounded-md border border-line p-0.5 text-xs" role="group" aria-label="Gabungkan kondisi">
                        <LogicButton state=state logic=Logic::All label="Semua terpenuhi" />
                        <LogicButton state=state logic=Logic::Any label="Salah satu" />
                    </div>
                </div>
                <ul class="space-y-2.5">
                    <For
                        each=move || state.rows.get()
                        key=|r| r.id
                        children=move |r| {
                            let id = r.id;
                            let index = Signal::derive(move || {
                                state.rows.with(|v| v.iter().position(|x| x.id == id).unwrap_or(0))
                            });
                            view! { <ConditionRow id=id index=index rows=state.rows /> }
                        }
                    />
                </ul>
                <Show when=move || state.rows.with(Vec::is_empty)>
                    <p class="rounded-lg border border-dashed border-line px-3 py-4 text-center text-sm text-muted">
                        "Tambahkan minimal satu kondisi, atau pilih filter sinyal di bawah"
                    </p>
                </Show>
                <div class="mt-3 flex items-center justify-between">
                    <button
                        class="btn"
                        disabled=move || state.rows.with(|v| v.len() >= 10)
                        on:click=move |_| state.add()
                    >
                        "+ Tambah kondisi"
                    </button>
                    <button
                        class="btn-primary"
                        disabled=move || running.get() || !state.ready(historical)
                        on:click=move |_| {
                            state.preset.set(None);
                            run.run(());
                        }
                    >
                        {move || if running.get() { "Menjalankan…" } else { action }}
                    </button>
                </div>
            </section>

            <UniverseFilters state=state historical=historical />
        </div>
    }
}

#[component]
fn LogicButton(state: ScanState, logic: Logic, label: &'static str) -> impl IntoView {
    view! {
        <button
            class=move || {
                if state.logic.get() == logic {
                    "rounded bg-raised px-2.5 py-1 text-paper"
                } else {
                    "rounded px-2.5 py-1 text-muted hover:text-paper"
                }
            }
            aria-pressed=move || (state.logic.get() == logic).to_string()
            on:click=move |_| state.logic.set(logic)
        >
            {label}
        </button>
    }
}

fn parse_opt(s: &str) -> Option<f64> {
    let s = s.trim().replace('.', "").replace(',', ".");
    if s.is_empty() { None } else { s.parse().ok() }
}

#[component]
fn UniverseFilters(state: ScanState, historical: bool) -> impl IntoView {
    let stocks = LocalResource::new(|| api::stocks("", 1000));
    let watchlists = LocalResource::new(api::watchlists);
    let sectors = move || -> Vec<String> {
        match stocks.get() {
            Some(Ok(list)) => list.into_iter().filter_map(|s| s.sector).collect::<BTreeSet<_>>().into_iter().collect(),
            _ => vec![],
        }
    };
    let u = state.universe;
    view! {
        <section class="panel p-4" aria-label="Filter saham">
            <h2 class="mb-3 font-display text-lg font-semibold">{if historical { "Saham yang diuji" } else { "Saham yang dipindai" }}</h2>
            <div class="grid grid-cols-3 gap-2">
                <NumInput u=u label="Harga min" get=|u| u.min_price set=|u, v| u.min_price = v scale=1.0 />
                <NumInput u=u label="Harga maks" get=|u| u.max_price set=|u, v| u.max_price = v scale=1.0 />
                <NumInput u=u label="Nilai/hari min (Rp M)" get=|u| u.min_avg_value_20d set=|u, v| u.min_avg_value_20d = v scale=1e9 />
            </div>
            <label class="mt-3 flex flex-col gap-1 text-xs text-muted">
                "Batasi ke watchlist"
                <select
                    prop:value=move || u.with(|u| u.watchlist_id.map(|i| i.to_string()).unwrap_or_default())
                    on:change=move |ev| {
                        let id = event_target_value(&ev).parse::<i64>().ok();
                        u.update(|u| u.watchlist_id = id);
                    }
                >
                    <option value="">"Semua saham"</option>
                    {move || match watchlists.get() {
                        Some(Ok(list)) => list
                            .into_iter()
                            .map(|w| view! { <option value=w.id.to_string()>{w.name}</option> })
                            .collect_view()
                            .into_any(),
                        _ => ().into_any(),
                    }}
                </select>
            </label>
            <p class="mt-3 mb-1.5 text-xs text-muted">"Sinyal"</p>
            <div class="flex flex-wrap gap-1.5">
                {SignalLevel::ALL
                    .into_iter()
                    .map(|level| {
                        let on = Signal::derive(move || u.with(|u| u.signals.contains(&level)));
                        view! {
                            <button
                                class=move || if on.get() { format!("chip chip-active {}", signal_class(level)) } else { "chip".to_string() }
                                aria-pressed=move || on.get().to_string()
                                on:click=move |_| {
                                    u.update(|u| {
                                        if let Some(i) = u.signals.iter().position(|x| *x == level) {
                                            u.signals.remove(i);
                                        } else {
                                            u.signals.push(level);
                                        }
                                    })
                                }
                            >
                                {level.label()}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            {if historical {
                view! { <NoHistoryNote u=u /> }.into_any()
            } else {
                view! { <CurrentFilters u=u /> }.into_any()
            }}
            <p class="mt-3 mb-1.5 text-xs text-muted">"Sektor"</p>
            <div class="flex flex-wrap gap-1.5">
                {move || {
                    sectors()
                        .into_iter()
                        .map(|s| {
                            let name = s.clone();
                            let on = {
                                let s = s.clone();
                                Signal::derive(move || u.with(|u| u.sectors.contains(&s)))
                            };
                            view! {
                                <button
                                    class=move || if on.get() { "chip chip-active" } else { "chip" }
                                    aria-pressed=move || on.get().to_string()
                                    on:click=move |_| {
                                        u.update(|u| {
                                            if let Some(i) = u.sectors.iter().position(|x| *x == name) {
                                                u.sectors.remove(i);
                                            } else {
                                                u.sectors.push(name.clone());
                                            }
                                        })
                                    }
                                >
                                    {s}
                                </button>
                            }
                        })
                        .collect_view()
                }}
            </div>
        </section>
    }
}

#[component]
pub fn SavedScans(state: ScanState) -> impl IntoView {
    let list = LocalResource::new(api::saved_scans);
    let (naming, set_naming) = signal(false);
    let (name, set_name) = signal(String::new());
    let (message, set_message) = signal(None::<(bool, String)>);

    let save = move || {
        let body = SaveScanDto { name: name.get_untracked(), rules: state.request() };
        let existing = state.saved.get_untracked().filter(|s| s.name == body.name);
        spawn_local(async move {
            let r = match existing {
                Some(s) => api::update_scan(s.id, &body).await,
                None => api::save_scan(&body).await,
            };
            match r {
                Ok(s) => {
                    set_message.set(Some((true, format!("Tersimpan sebagai “{}”", s.name))));
                    state.saved.set(Some(s));
                    set_naming.set(false);
                    list.refetch();
                }
                Err(e) => set_message.set(Some((false, e.message))),
            }
        });
    };
    let remove = move || {
        if let Some(s) = state.saved.get_untracked() {
            spawn_local(async move {
                if api::delete_scan(s.id).await.is_ok() {
                    state.saved.set(None);
                    set_message.set(Some((true, format!("“{}” dihapus", s.name))));
                    list.refetch();
                }
            });
        }
    };

    view! {
        <select
            aria-label="Scan tersimpan"
            class="min-w-44"
            prop:value=move || state.saved.get().map(|s| s.id.to_string()).unwrap_or_default()
            on:change=move |ev| {
                let id = event_target_value(&ev).parse::<i64>().ok();
                if let Some(Ok(all)) = list.get_untracked()
                    && let Some(s) = all.into_iter().find(|s| Some(s.id) == id) {
                        state.load(&s.rules);
                        state.preset.set(None);
                        set_name.set(s.name.clone());
                        state.saved.set(Some(s));
                    }
            }
        >
            <option value="">"Scan tersimpan…"</option>
            {move || match list.get() {
                Some(Ok(all)) => all
                    .into_iter()
                    .map(|s| view! { <option value=s.id.to_string()>{s.name}</option> })
                    .collect_view()
                    .into_any(),
                _ => ().into_any(),
            }}
        </select>
        <Show
            when=move || naming.get()
            fallback=move || {
                view! {
                    <button class="btn" on:click=move |_| {
                        set_message.set(None);
                        set_naming.set(true);
                    }>"Simpan scan"</button>
                    <Show when=move || state.saved.get().is_some()>
                        <button class="btn hover:!border-down hover:!text-down" on:click=move |_| remove()>"Hapus"</button>
                    </Show>
                }
            }
        >
            <form
                class="flex items-center gap-2"
                on:submit=move |ev| {
                    ev.prevent_default();
                    save();
                }
            >
                <input
                    type="text"
                    placeholder="Nama scan"
                    aria-label="Nama scan"
                    required
                    prop:value=name
                    on:input=move |ev| set_name.set(event_target_value(&ev))
                />
                <button type="submit" class="btn-primary">"Simpan"</button>
                <button type="button" class="btn" on:click=move |_| set_naming.set(false)>"Batal"</button>
            </form>
        </Show>
        {move || message.get().map(|(ok, m)| view! {
            <span class=if ok { "text-xs text-up" } else { "text-xs text-down" }>{m}</span>
        })}
    }
}

#[component]
fn NumInput(
    u: RwSignal<Universe>,
    label: &'static str,
    get: fn(&Universe) -> Option<f64>,
    set: fn(&mut Universe, Option<f64>),
    scale: f64,
) -> impl IntoView {
    view! {
        <label class="flex flex-col gap-1 text-xs text-muted">
            {label}
            <input
                type="text"
                inputmode="decimal"
                placeholder="bebas"
                class="num"
                prop:value=move || u.with(|u| get(u).map(|v| format::number(v / scale, 0)).unwrap_or_default())
                on:change=move |ev| {
                    let v = parse_opt(&event_target_value(&ev)).map(|v| v * scale);
                    u.update(|u| set(u, v));
                }
            />
        </label>
    }
}

/// Filter dari angka terkini (fundamental dan win rate); hanya untuk Scanner.
#[component]
fn CurrentFilters(u: RwSignal<Universe>) -> impl IntoView {
    view! {
            <p class="mt-3 mb-1.5 text-xs text-muted">"Fundamental"</p>
            <div class="flex flex-wrap gap-1.5">
                {QualityLevel::ALL
                    .into_iter()
                    .map(|level| {
                        let on = Signal::derive(move || u.with(|u| u.quality.contains(&level)));
                        view! {
                            <button
                                class=move || if on.get() { format!("chip chip-active {}", quality_class(level)) } else { "chip".to_string() }
                                aria-pressed=move || on.get().to_string()
                                on:click=move |_| {
                                    u.update(|u| {
                                        if let Some(i) = u.quality.iter().position(|x| *x == level) {
                                            u.quality.remove(i);
                                        } else {
                                            u.quality.push(level);
                                        }
                                    })
                                }
                            >
                                {level.label()}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
            <div class="mt-3 grid grid-cols-2 gap-2">
                <NumInput u=u label="Win rate min (%)" get=|u| u.min_win_rate set=|u, v| u.min_win_rate = v scale=1.0 />
                <label class="flex flex-col gap-1 text-xs text-muted">
                    "Minimal sinyal"
                    <input
                        type="text"
                        inputmode="numeric"
                        class="num"
                        placeholder=WinRateDto::MIN_SIGNALS.to_string()
                        prop:value=move || u.with(|u| u.min_win_signals.map(|v| v.to_string()).unwrap_or_default())
                        on:change=move |ev| {
                            let v = event_target_value(&ev).trim().parse::<u32>().ok();
                            u.update(|u| u.min_win_signals = v);
                        }
                    />
                </label>
            </div>
            <p class="mt-1 text-[11px] leading-snug text-muted">
                "Win rate: bagian sinyal beli (Buy/Best Buy) di saham itu yang untung setelah 20 hari. Hasil uji: win rate masa lalu tidak memprediksi hasil berikutnya, jadi pakai sebagai informasi, bukan jaminan."
            </p>
    }
}

/// Aturan yang dibuka dari Scanner bisa membawa filter yang tidak bisa diuji; jangan dihapus diam-diam.
#[component]
fn NoHistoryNote(u: RwSignal<Universe>) -> impl IntoView {
    view! {
        <Show when=move || u.with(lacks_history)>
            <div class="mt-3 rounded-lg border border-down/40 px-3 py-2.5 text-xs leading-relaxed text-muted">
                "Aturan ini memakai filter fundamental atau win rate. Keduanya tidak bisa diuji ke belakang karena yang tersedia hanya angka terkini."
                <button
                    class="btn mt-2"
                    on:click=move |_| u.update(|u| {
                        u.quality.clear();
                        u.min_win_rate = None;
                        u.min_win_signals = None;
                    })
                >"Lepas filter itu"</button>
            </div>
        </Show>
    }
}
