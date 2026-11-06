use leptos::prelude::*;
use shared::SignalLevel;

use crate::format;

/// Perubahan harga berwarna (`+1,23%`).
#[component]
pub fn Change(#[prop(into)] value: Signal<Option<f64>>) -> impl IntoView {
    view! { <span class=move || format!("num {}", format::tone(value.get()))>{move || format::pct(value.get())}</span> }
}

#[component]
pub fn ErrorNote(#[prop(into)] message: String) -> impl IntoView {
    view! {
        <div role="alert" class="rounded-lg border border-down/40 bg-down/10 px-4 py-3 text-sm text-paper">
            {message}
        </div>
    }
}

#[component]
pub fn Skeleton(#[prop(into, default = "h-24".to_string())] class: String) -> impl IntoView {
    view! { <div class=format!("skeleton rounded-lg {class}")></div> }
}

#[component]
pub fn PageHeader(
    #[prop(into)] eyebrow: Signal<String>,
    #[prop(into)] title: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <header class="mb-6 flex flex-wrap items-end justify-between gap-4">
            <div>
                <p class="eyebrow">{move || eyebrow.get()}</p>
                <h1 class="font-display text-3xl font-bold tracking-tight sm:text-4xl">{title}</h1>
            </div>
            {children.map(|c| view! { <div class="flex flex-wrap items-center gap-2">{c()}</div> })}
        </header>
    }
}

/// Tanda bahwa data belum ada, dengan arahan ke halaman Data.
#[component]
pub fn NoData() -> impl IntoView {
    view! {
        <div class="panel px-6 py-10 text-center">
            <p class="font-display text-xl font-semibold">Belum ada data harga</p>
            <p class="mt-2 text-sm text-muted">
                "Jalankan update data dulu. Backfill 5 tahun biasanya selesai dalam kurang dari satu menit."
            </p>
            <a href="/data" class="btn-primary mt-5">"Buka halaman Data"</a>
        </div>
    }
}

/// Kelas warna untuk setiap rating sinyal.
pub fn signal_class(level: SignalLevel) -> &'static str {
    match level {
        SignalLevel::BestBuy => "border-up bg-up text-ink",
        SignalLevel::Buy => "border-up/60 text-up",
        SignalLevel::Hold => "border-brass/60 text-brass",
        SignalLevel::Neutral => "border-line text-muted",
        SignalLevel::Sell => "border-down/60 text-down",
        SignalLevel::BestSell => "border-down bg-down text-ink",
    }
}

/// Label rating sinyal; `title` berisi alasan kalau ada.
#[component]
pub fn SignalBadge(
    level: SignalLevel,
    #[prop(optional)] title: Option<String>,
    #[prop(optional)] large: bool,
) -> impl IntoView {
    let size = if large { "px-3 py-1 text-sm" } else { "px-2 py-0.5 text-[11px]" };
    view! {
        <span
            title=title
            class=format!("inline-block whitespace-nowrap rounded-full border font-medium {size} {}", signal_class(level))
        >
            {level.label()}
        </span>
    }
}

/// Menjalankan `f` setiap `secs` detik selama komponen pemanggil masih tampil.
pub fn every(secs: u64, f: impl Fn() + 'static) {
    let handle = set_interval_with_handle(f, std::time::Duration::from_secs(secs));
    on_cleanup(move || {
        if let Ok(h) = handle {
            h.clear();
        }
    });
}

/// Keterangan data intraday, mis. `Intraday 10:35 WIB · tertunda ±15 menit`; `None` di luar jam bursa.
pub fn live_label(live: Option<&shared::LiveStatusDto>) -> Option<String> {
    let live = live.filter(|l| l.state != "closed")?;
    let at = live.last_update.as_deref()?;
    Some(format!("Intraday {at} WIB · tertunda ±15 menit"))
}

/// Memantau status update data (tiap 20 detik, ringan) dan memanggil `f` setiap kali data harga
/// berubah: putaran intraday selesai atau update harian selesai. Pemuatan awal tidak memicu `f`.
/// Status yang dipantau dikembalikan supaya bisa ikut ditampilkan.
pub fn on_data_change(f: impl Fn() + 'static) -> LocalResource<crate::api::Res<shared::IngestStatusDto>> {
    let status = LocalResource::new(crate::api::ingest_status);
    every(20, move || status.refetch());
    Effect::new(move |prev: Option<Option<String>>| {
        let current = match status.get() {
            Some(Ok(s)) => Some(format!(
                "{:?}|{:?}",
                s.live.and_then(|l| l.last_update),
                s.history.first().map(|r| (r.id, r.status.clone()))
            )),
            _ => None,
        };
        let last = prev.flatten();
        if let (Some(before), Some(now)) = (&last, &current)
            && before != now
        {
            f();
        }
        current.or(last)
    });
    status
}

/// Kelas warna untuk setiap tingkat kesehatan fundamental.
pub fn quality_class(level: shared::QualityLevel) -> &'static str {
    use shared::QualityLevel::*;
    match level {
        Healthy => "border-up/60 text-up",
        Fair => "border-brass/60 text-brass",
        Weak => "border-line text-muted",
        Poor => "border-down/60 text-down",
    }
}

/// Label kesehatan fundamental; `None` = data tidak lengkap.
#[component]
pub fn QualityBadge(level: Option<shared::QualityLevel>, #[prop(optional)] title: Option<String>) -> impl IntoView {
    let (class, label) = match level {
        Some(l) => (quality_class(l), l.label()),
        None => ("border-line text-muted", "Data kurang"),
    };
    view! {
        <span title=title class=format!("inline-block whitespace-nowrap rounded-full border px-2 py-0.5 text-[11px] font-medium {class}")>
            {label}
        </span>
    }
}

/// Isi satu dialog: konfirmasi, atau isian teks/password kalau `input` diisi.
#[derive(Clone)]
pub struct DialogSpec {
    pub title: String,
    pub message: String,
    pub confirm: String,
    /// Tombol konfirmasi merah (mis. menghapus).
    pub danger: bool,
    /// (label, `type` input, nilai awal)
    pub input: Option<(String, &'static str, String)>,
    /// Dipanggil saat dikonfirmasi; berisi nilai isian kalau ada.
    pub on_confirm: Callback<Option<String>>,
}

/// Dialog bertema aplikasi, pengganti `window.confirm`/`prompt`. Disediakan oleh `Shell`.
#[derive(Clone, Copy)]
pub struct Dialogs(RwSignal<Option<DialogSpec>>);

impl Dialogs {
    pub fn confirm(&self, title: impl Into<String>, message: impl Into<String>, confirm: impl Into<String>, danger: bool, f: impl Fn() + Send + Sync + 'static) {
        self.0.set(Some(DialogSpec {
            title: title.into(),
            message: message.into(),
            confirm: confirm.into(),
            danger,
            input: None,
            on_confirm: Callback::new(move |_| f()),
        }));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prompt(
        &self,
        title: impl Into<String>,
        message: impl Into<String>,
        label: impl Into<String>,
        kind: &'static str,
        initial: impl Into<String>,
        confirm: impl Into<String>,
        f: impl Fn(String) + Send + Sync + 'static,
    ) {
        self.0.set(Some(DialogSpec {
            title: title.into(),
            message: message.into(),
            confirm: confirm.into(),
            danger: false,
            input: Some((label.into(), kind, initial.into())),
            on_confirm: Callback::new(move |v: Option<String>| f(v.unwrap_or_default())),
        }));
    }
}

pub fn provide_dialogs() -> Dialogs {
    let d = Dialogs(RwSignal::new(None));
    provide_context(d);
    d
}

pub fn use_dialogs() -> Dialogs {
    expect_context::<Dialogs>()
}

/// Tempat dialog ditampilkan; dipasang sekali di `Shell`.
#[component]
pub fn DialogHost() -> impl IntoView {
    let dialogs = use_dialogs();
    move || {
        dialogs.0.get().map(|spec| {
            let value = RwSignal::new(spec.input.as_ref().map(|i| i.2.clone()).unwrap_or_default());
            let close = move || dialogs.0.set(None);
            let has_input = spec.input.is_some();
            let on_confirm = spec.on_confirm;
            let submit = move |ev: leptos::ev::SubmitEvent| {
                ev.prevent_default();
                let v = has_input.then(|| value.get_untracked());
                close();
                on_confirm.run(v);
            };
            // Fokus dipindah lewat kode: `autofocus` diabaikan browser untuk elemen yang muncul belakangan.
            let input_ref = NodeRef::<leptos::html::Input>::new();
            let button_ref = NodeRef::<leptos::html::Button>::new();
            Effect::new(move |_| {
                if let Some(el) = input_ref.get() {
                    let _ = el.focus();
                    el.select();
                } else if let Some(el) = button_ref.get() {
                    let _ = el.focus();
                }
            });
            let confirm_class = if spec.danger {
                "inline-flex items-center rounded-md bg-down px-4 py-2 text-sm font-medium text-ink transition hover:brightness-110"
            } else {
                "btn-primary px-4 py-2"
            };
            view! {
                <div
                    class="dialog-in fixed inset-0 z-50 flex items-center justify-center bg-ink/70 p-4 backdrop-blur-sm"
                    on:click=move |_| close()
                    on:keydown=move |ev| if ev.key() == "Escape" { close() }
                >
                    <form
                        class="w-full max-w-md rounded-xl border border-line bg-panel p-6 shadow-2xl"
                        role="dialog"
                        aria-modal="true"
                        aria-labelledby="dialog-title"
                        on:click=|ev| ev.stop_propagation()
                        on:submit=submit
                    >
                        <h2 id="dialog-title" class="font-display text-lg font-semibold">{spec.title.clone()}</h2>
                        {(!spec.message.is_empty()).then(|| view! {
                            <p class="mt-2 text-sm leading-relaxed text-muted">{spec.message.clone()}</p>
                        })}
                        {spec.input.clone().map(|(label, kind, _)| view! {
                            <label class="mt-4 flex flex-col gap-1.5 text-sm text-muted">
                                {label}
                                <input
                                    node_ref=input_ref
                                    type=kind
                                    required
                                    autocomplete=if kind == "password" { "new-password" } else { "off" }
                                    prop:value=value
                                    on:input=move |ev| value.set(event_target_value(&ev))
                                />
                            </label>
                        })}
                        <div class="mt-6 flex justify-end gap-2">
                            <button type="button" class="btn px-4 py-2" on:click=move |_| close()>"Batal"</button>
                            // Tanpa isian, tombol konfirmasi yang mendapat fokus supaya Enter/Esc langsung bekerja.
                            <button node_ref=button_ref type="submit" class=confirm_class>{spec.confirm.clone()}</button>
                        </div>
                    </form>
                </div>
            }
        })
    }
}
