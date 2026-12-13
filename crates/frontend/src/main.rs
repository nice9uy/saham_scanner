mod api;
mod components;
mod format;
mod pages;
mod scanner;

use leptos::prelude::*;
use leptos_router::components::{ParentRoute, Redirect, Route, Router, Routes};
use leptos_router::path;

use components::layout::Shell;
use pages::{
    alerts::Alerts,
    backtest::Backtest, dashboard::Dashboard, data::Data, login::Login, news::News, scanner::Scanner, settings::Settings,
    simulation::Simulation,
    stock::Stock, strategy::StrategyTest, portfolio::Portfolio, watchlist::Watchlist,
};

#[component]
fn NotFound() -> impl IntoView {
    view! {
        <div class="py-20 text-center">
            <p class="eyebrow">"404"</p>
            <h1 class="font-display text-3xl font-bold">"Halaman tidak ditemukan"</h1>
            <a href="/" class="btn-primary mt-6">"Kembali ke Pasar"</a>
        </div>
    }
}

#[component]
fn App() -> impl IntoView {
    view! {
        <Router>
            <Routes fallback=NotFound>
                // Halaman login tanpa sidebar; halaman lain di dalam Shell.
                <Route path=path!("/login") view=Login />
                <ParentRoute path=path!("") view=Shell>
                    <Route path=path!("/") view=Dashboard />
                    <Route path=path!("/scanner") view=Scanner />
                    <Route path=path!("/stock/:ticker") view=Stock />
                    <Route path=path!("/portofolio") view=Portfolio />
                    <Route path=path!("/watchlist") view=Watchlist />
                    <Route path=path!("/backtest") view=Backtest />
                    <Route path=path!("/strategi") view=StrategyTest />
                    <Route path=path!("/simulasi") view=Simulation />
                    <Route path=path!("/peringatan") view=Alerts />
                    <Route path=path!("/data") view=Data />
                    <Route path=path!("/berita") view=News />
                    <Route path=path!("/settings") view=Settings />
                    // Alamat lama halaman Server.
                    <Route path=path!("/server") view=|| view! { <Redirect path="/settings?tab=server" /> } />
                </ParentRoute>
            </Routes>
        </Router>
    }
}

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(App);
}
