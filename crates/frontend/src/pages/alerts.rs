use leptos::prelude::*;
use leptos::task::spawn_local;
use shared::{AlertDto, AlertKind, SavedScanDto};

use crate::api;
use crate::components::layout::UnreadAlerts;
use crate::components::ui::{ErrorNote, PageHeader, Skeleton, on_data_change};
use crate::format;

#[component]
pub fn Alerts() -> impl IntoView {
    let alerts = LocalResource::new(api::alerts);
    let scans = LocalResource::new(api::saved_scans);
    let badge = use_context::<UnreadAlerts>();
    // Peringatan baru dibuat setelah update harian selesai.
    on_data_change(move || alerts.refetch());
    let (error, set_error) = signal(None::<String>);

    let mark_read = move |_| {
        spawn_local(async move {
            match api::mark_alerts_read().await {
                Ok(()) => {
                    alerts.refetch();
                    if let Some(b) = badge {
                        b.0.refetch();
                    }
                }
                Err(e) => set_error.set(Some(e.message)),
            }
        });
    };
    let unread = move || matches!(alerts.get(), Some(Ok(a)) if a.unread > 0);

    view! {
        <PageHeader eyebrow="Setelah update harian" title="Peringatan">
            <button class="btn" disabled=move || !unread() on:click=mark_read>"Tandai semua dibaca"</button>
        </PageHeader>
        {move || error.get().map(|m| view! { <div class="mb-4"><ErrorNote message=m /></div> })}
        <div class="grid gap-6 xl:grid-cols-[minmax(0,1fr)_20rem]">
            <section aria-label="Daftar peringatan">
                {move || match alerts.get() {
                    None => view! { <Skeleton class="h-64" /> }.into_any(),
                    Some(Err(e)) => view! { <ErrorNote message=e.message /> }.into_any(),
                    Some(Ok(a)) if a.alerts.is_empty() => view! {
                        <div class="panel px-6 py-12 text-center">
                            <p class="font-display text-xl font-semibold">"Belum ada peringatan"</p>
                            <p class="mx-auto mt-2 max-w-md text-sm text-muted">
                                "Peringatan muncul setelah update data harian: saat scan yang kamu ikuti mendapat saham baru, "
                                "atau saat posisi di Portofolio jatuh di bawah trailing stop atau mendapat rating Sell."
                            </p>
                        </div>
                    }
                        .into_any(),
                    Some(Ok(a)) => view! { <AlertList alerts=a.alerts /> }.into_any(),
                }}
            </section>
            <Follows alerts scans set_error />
        </div>
    }
}

/// Daftar peringatan, dikelompokkan per tanggal data.
#[component]
fn AlertList(alerts: Vec<AlertDto>) -> impl IntoView {
    let mut groups: Vec<(String, Vec<AlertDto>)> = vec![];
    for a in alerts {
        match groups.last_mut() {
            Some((date, list)) if *date == a.date => list.push(a),
            _ => groups.push((a.date.clone(), vec![a])),
        }
    }
    view! {
        <div class="space-y-6">
            {groups
                .into_iter()
                .map(|(date, list)| view! {
                    <div>
                        <h2 class="eyebrow mb-2">{format::date(&date)}</h2>
                        <ul class="panel divide-y divide-line">{list.into_iter().map(|a| view! { <AlertItem alert=a /> }).collect_view()}</ul>
                    </div>
                })
                .collect_view()}
        </div>
    }
}

#[component]
fn AlertItem(alert: AlertDto) -> impl IntoView {
    let (label, tone, href) = match alert.kind {
        AlertKind::Scan => ("Scan", "text-up", "/scanner".to_string()),
        AlertKind::Exit => ("Keluar", "text-down", "/portofolio".to_string()),
        AlertKind::Warn => ("Waspada", "text-brass", "/portofolio".to_string()),
    };
    view! {
        <li class="flex gap-3 px-4 py-3" class:opacity-70=alert.read>
            <span
                class=format!("mt-1.5 h-2 w-2 shrink-0 rounded-full {}", if alert.read { "bg-line" } else { "bg-brass" })
                title=if alert.read { "Sudah dibaca" } else { "Belum dibaca" }
            ></span>
            <div class="min-w-0 flex-1">
                <p class="text-sm">
                    <span class=format!("mr-2 font-mono text-xs uppercase {tone}")>{label}</span>
                    <a href=href class="font-medium text-paper hover:text-brass">{alert.title.clone()}</a>
                    {(!alert.read).then(|| view! { <span class="sr-only">" (belum dibaca)"</span> })}
                </p>
                <p class="mt-0.5 text-sm text-muted">{alert.message.clone()}</p>
                {(alert.kind == AlertKind::Scan).then(|| view! {
                    <p class="mt-1.5 flex flex-wrap gap-1.5">
                        {alert
                            .tickers
                            .iter()
                            .map(|t| view! {
                                <a href=format!("/stock/{t}") class="num rounded border border-line px-1.5 py-0.5 text-xs text-brass hover:border-brass">
                                    {t.clone()}
                                </a>
                            })
                            .collect_view()}
                    </p>
                })}
            </div>
        </li>
    }
}

/// Scan tersimpan yang bisa diikuti. Scan dipakai bersama, tapi pilihan ikut milik akun masing-masing.
#[component]
fn Follows(
    alerts: LocalResource<api::Res<shared::AlertsDto>>,
    scans: LocalResource<api::Res<Vec<SavedScanDto>>>,
    set_error: WriteSignal<Option<String>>,
) -> impl IntoView {
    let followed = move || match alerts.get() {
        Some(Ok(a)) => a.followed,
        _ => vec![],
    };
    let toggle = move |id: i64, follow: bool| {
        spawn_local(async move {
            match api::follow_scan(id, follow).await {
                Ok(()) => alerts.refetch(),
                Err(e) => set_error.set(Some(e.message)),
            }
        });
    };
    view! {
        <aside class="panel h-fit p-4" aria-labelledby="judul-ikuti">
            <h2 id="judul-ikuti" class="font-display text-lg font-semibold">"Scan yang diikuti"</h2>
            <p class="mt-1 text-xs text-muted">
                "Setelah update harian, saham yang baru masuk hasil scan ini menjadi peringatan. "
                "Posisi Portofolio selalu dipantau."
            </p>
            {move || match scans.get() {
                None => view! { <Skeleton class="mt-3 h-24" /> }.into_any(),
                Some(Err(e)) => view! { <div class="mt-3"><ErrorNote message=e.message /></div> }.into_any(),
                Some(Ok(list)) if list.is_empty() => view! {
                    <p class="mt-3 text-sm text-muted">
                        "Belum ada scan tersimpan. Simpan scan di halaman "
                        <a href="/scanner" class="text-brass hover:underline">"Scanner"</a>
                        " dulu."
                    </p>
                }
                    .into_any(),
                Some(Ok(list)) => {
                    let on = followed();
                    view! {
                        <ul class="mt-3 space-y-1">
                            {list
                                .into_iter()
                                .map(|s| {
                                    let checked = on.contains(&s.id);
                                    let id = s.id;
                                    view! {
                                        <li>
                                            <label class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-sm hover:bg-raised">
                                                <input
                                                    type="checkbox"
                                                    prop:checked=checked
                                                    on:change=move |ev| toggle(id, event_target_checked(&ev))
                                                />
                                                <span class="truncate">{s.name.clone()}</span>
                                            </label>
                                        </li>
                                    }
                                })
                                .collect_view()}
                        </ul>
                    }
                        .into_any()
                }
            }}
        </aside>
    }
}
