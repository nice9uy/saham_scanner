use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::hooks::{use_navigate, use_query_map};
use leptos_router::NavigateOptions;
use shared::UserDto;

use crate::api;
use crate::components::ui::{ErrorNote, PageHeader, Skeleton, use_dialogs};
use crate::format;
use crate::pages::server::ServerPanel;

const TABS: &[(&str, &str)] = &[("server", "Server"), ("user", "User")];

/// Settings: tab Server (kondisi server) dan User (password dan pengguna). Tab aktif ada di `?tab=`.
#[component]
pub fn Settings() -> impl IntoView {
    let query = use_query_map();
    let navigate = use_navigate();
    let tab = move || query.with(|q| q.get("tab")).filter(|t| TABS.iter().any(|(id, _)| id == t)).unwrap_or_else(|| "server".into());
    view! {
        <PageHeader eyebrow="Pengaturan aplikasi" title="Settings" />
        <div class="mb-6 flex gap-1 border-b border-line" role="tablist">
            {TABS.iter().map(|(id, label)| {
                let navigate = navigate.clone();
                let active = move || tab() == *id;
                view! {
                    <button
                        role="tab"
                        aria-selected=move || active().to_string()
                        class=move || if active() {
                            "-mb-px border-b-2 border-brass px-4 py-2 text-sm font-medium text-paper"
                        } else {
                            "-mb-px border-b-2 border-transparent px-4 py-2 text-sm text-muted hover:text-paper"
                        }
                        on:click=move |_| navigate(&format!("/settings?tab={id}"), NavigateOptions { replace: true, scroll: false, ..Default::default() })
                    >
                        {*label}
                    </button>
                }
            }).collect_view()}
        </div>
        {move || if tab() == "user" { view! { <UserPanel /> }.into_any() } else { view! { <ServerPanel /> }.into_any() }}
    }
}

/// Isian teks atau password dengan label.
fn field(label: &'static str, kind: &'static str, autocomplete: &'static str, value: RwSignal<String>) -> impl IntoView {
    view! {
        <label class="flex flex-col gap-1.5 text-sm text-muted">
            {label}
            <input
                type=kind
                autocomplete=autocomplete
                required
                prop:value=value
                on:input=move |ev| value.set(event_target_value(&ev))
            />
        </label>
    }
}

fn note(msg: RwSignal<Option<(bool, String)>>) -> impl IntoView {
    move || msg.get().map(|(ok, m)| view! { <p class=if ok { "text-sm text-up" } else { "text-sm text-down" } role="status">{m}</p> })
}

#[component]
fn UserPanel() -> impl IntoView {
    let status = LocalResource::new(api::auth_status);
    let users = LocalResource::new(api::users);
    let is_super = move || matches!(status.get(), Some(Ok(ref s)) if s.is_superuser);
    view! {
        <div class="grid gap-6 xl:grid-cols-[22rem_minmax(0,1fr)]">
            <div class="space-y-6">
                <ChangePassword />
                <Show when=is_super>
                    <AddUser users=users />
                </Show>
            </div>
            <section class="panel overflow-hidden">
                <h2 class="border-b border-line px-5 py-3 font-display text-lg font-semibold">
                    {move || if is_super() { "Semua pengguna" } else { "Akun saya" }}
                </h2>
                {move || match users.get() {
                    None => view! { <div class="p-5"><Skeleton class="h-32" /></div> }.into_any(),
                    Some(Err(e)) => view! { <div class="p-5"><ErrorNote message=e.message /></div> }.into_any(),
                    Some(Ok(list)) => {
                        let me = match status.get() { Some(Ok(s)) => s.user, _ => None };
                        view! { <UserTable list=list me=me manage=is_super() users=users /> }.into_any()
                    }
                }}
            </section>
        </div>
    }
}

#[component]
fn ChangePassword() -> impl IntoView {
    let (current, new, confirm) = (RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(String::new()));
    let msg = RwSignal::new(None::<(bool, String)>);
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if new.get_untracked() != confirm.get_untracked() {
            msg.set(Some((false, "Password baru dan ulangannya tidak sama".into())));
            return;
        }
        let (c, n) = (current.get_untracked(), new.get_untracked());
        spawn_local(async move {
            match api::change_password(&c, &n).await {
                Ok(()) => {
                    for s in [current, new, confirm] {
                        s.set(String::new());
                    }
                    msg.set(Some((true, "Password diganti. Sesi di perangkat lain sudah dikeluarkan.".into())));
                }
                Err(e) => msg.set(Some((false, e.message))),
            }
        });
    };
    view! {
        <form class="panel space-y-4 p-5" on:submit=submit>
            <h2 class="font-display text-lg font-semibold">"Ganti password"</h2>
            {field("Password lama", "password", "current-password", current)}
            {field("Password baru (minimal 8 karakter)", "password", "new-password", new)}
            {field("Ulangi password baru", "password", "new-password", confirm)}
            {note(msg)}
            <button type="submit" class="btn-primary">"Simpan password"</button>
        </form>
    }
}

#[component]
fn AddUser(users: LocalResource<api::Res<Vec<UserDto>>>) -> impl IntoView {
    let (name, pass) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let superuser = RwSignal::new(false);
    let msg = RwSignal::new(None::<(bool, String)>);
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let (n, p, s) = (name.get_untracked().trim().to_string(), pass.get_untracked(), superuser.get_untracked());
        spawn_local(async move {
            match api::create_user(&n, &p, s).await {
                Ok(_) => {
                    name.set(String::new());
                    pass.set(String::new());
                    superuser.set(false);
                    msg.set(Some((true, format!("Pengguna {n} dibuat"))));
                    users.refetch();
                }
                Err(e) => msg.set(Some((false, e.message))),
            }
        });
    };
    view! {
        <form class="panel space-y-4 p-5" on:submit=submit>
            <h2 class="font-display text-lg font-semibold">"Tambah pengguna"</h2>
            {field("Nama pengguna", "text", "off", name)}
            {field("Password (minimal 8 karakter)", "password", "new-password", pass)}
            <label class="flex items-center gap-2 text-sm">
                <input type="checkbox" prop:checked=superuser on:change=move |ev| superuser.set(event_target_checked(&ev)) />
                "Superuser (bisa mengelola pengguna)"
            </label>
            {note(msg)}
            <button type="submit" class="btn-primary">"Tambah"</button>
        </form>
    }
}

#[component]
fn UserTable(list: Vec<UserDto>, me: Option<String>, manage: bool, users: LocalResource<api::Res<Vec<UserDto>>>) -> impl IntoView {
    let msg = RwSignal::new(None::<(bool, String)>);
    let dialogs = use_dialogs();
    let reset = move |id: i64, name: String| {
        let who = name.clone();
        dialogs.prompt(
            format!("Reset password {name}"),
            "Semua sesi pengguna ini akan dikeluarkan.",
            "Password baru (minimal 8 karakter)",
            "password",
            "",
            "Reset password",
            move |p| {
                let who = who.clone();
                spawn_local(async move {
                    match api::reset_password(id, &p).await {
                        Ok(()) => msg.set(Some((true, format!("Password {who} direset; sesinya sudah dikeluarkan")))),
                        Err(e) => msg.set(Some((false, e.message))),
                    }
                    users.refetch();
                });
            },
        );
    };
    let remove = move |id: i64, name: String| {
        let who = name.clone();
        dialogs.confirm(
            format!("Hapus pengguna {name}?"),
            "Akun dan semua sesinya dihapus. Tindakan ini tidak bisa dibatalkan.",
            "Hapus",
            true,
            move || {
                let who = who.clone();
                spawn_local(async move {
                    match api::delete_user(id).await {
                        Ok(()) => msg.set(Some((true, format!("Pengguna {who} dihapus")))),
                        Err(e) => msg.set(Some((false, e.message))),
                    }
                    users.refetch();
                });
            },
        );
    };
    view! {
        <div class="overflow-x-auto">
            <table class="w-full whitespace-nowrap text-sm">
                <thead class="border-b border-line text-left">
                    <tr>
                        <th scope="col" class="px-5 py-2.5 font-normal"><span class="eyebrow">"Nama"</span></th>
                        <th scope="col" class="px-5 py-2.5 font-normal"><span class="eyebrow">"Peran"</span></th>
                        <th scope="col" class="px-5 py-2.5 font-normal"><span class="eyebrow">"Dibuat"</span></th>
                        <th scope="col" class="px-5 py-2.5 text-right font-normal"><span class="eyebrow">"Sesi aktif"</span></th>
                        {manage.then(|| view! { <th scope="col" class="px-5 py-2.5"><span class="sr-only">"Aksi"</span></th> })}
                    </tr>
                </thead>
                <tbody>
                    {list.into_iter().map(|u| {
                        let mine = me.as_deref() == Some(u.username.as_str());
                        let (id, n1, n2) = (u.id, u.username.clone(), u.username.clone());
                        view! {
                            <tr class="border-b border-line/50 last:border-0">
                                <td class="px-5 py-2.5 font-medium">
                                    {u.username.clone()}
                                    {mine.then(|| view! { <span class="ml-2 text-xs text-muted">"(kamu)"</span> })}
                                </td>
                                <td class="px-5 py-2.5">
                                    <span class=if u.is_superuser {
                                        "rounded-full border border-brass/60 px-2 py-0.5 text-[11px] text-brass"
                                    } else {
                                        "rounded-full border border-line px-2 py-0.5 text-[11px] text-muted"
                                    }>
                                        {if u.is_superuser { "Superuser" } else { "Pengguna" }}
                                    </span>
                                </td>
                                <td class="num px-5 py-2.5 text-muted">{format::datetime(&u.created_at)}</td>
                                <td class="num px-5 py-2.5 text-right">{u.sessions}</td>
                                {manage.then(|| view! {
                                    <td class="px-5 py-2.5 text-right">
                                        <button class="text-xs text-muted hover:text-paper" on:click=move |_| reset(id, n1.clone())>"Reset password"</button>
                                        {(!mine).then(|| view! {
                                            <button class="ml-4 text-xs text-muted hover:text-down" on:click=move |_| remove(id, n2.clone())>"Hapus"</button>
                                        })}
                                    </td>
                                })}
                            </tr>
                        }
                    }).collect_view()}
                </tbody>
            </table>
        </div>
        <div class="px-5 py-3">{note(msg)}</div>
        <p class="border-t border-line px-5 py-3 text-xs leading-relaxed text-muted">
            "Lupa password superuser? Jalankan scripts/create-superuser.sh di server untuk mengatur ulang."
        </p>
    }
}
