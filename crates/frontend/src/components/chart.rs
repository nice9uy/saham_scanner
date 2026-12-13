//! Chart candlestick dan grafik garis lewat `public/chart.js` (TradingView Lightweight Charts).

use leptos::html::Div;
use leptos::prelude::*;
use shared::CandlesDto;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ScannerChart, js_name = render)]
    fn chart_render(el: &web_sys::HtmlElement, json: &str);
    #[wasm_bindgen(js_namespace = ScannerChart, js_name = destroy)]
    fn chart_destroy(el: &web_sys::HtmlElement);
    #[wasm_bindgen(js_namespace = ScannerChart, js_name = lines)]
    fn chart_lines(el: &web_sys::HtmlElement, json: &str);
}

#[derive(serde::Serialize)]
pub struct LinePoint {
    pub time: String,
    pub value: f64,
}

#[derive(serde::Serialize)]
pub struct LineSeries {
    pub name: String,
    /// Nama warna tema (`brass`, `muted`, `up`, `down`) atau warna CSS.
    pub color: String,
    pub points: Vec<LinePoint>,
}

/// Grafik garis nilai rupiah dari waktu ke waktu.
#[component]
pub fn LineChart(series: Vec<LineSeries>, height: u32) -> impl IntoView {
    let node = NodeRef::<Div>::new();
    let json = serde_json::json!({ "series": series }).to_string();
    Effect::new(move |_| {
        if let Some(el) = node.get() {
            chart_lines(&el, &json);
        }
    });
    on_cleanup(move || {
        if let Some(el) = node.get_untracked() {
            chart_destroy(&el);
        }
    });
    view! { <div node_ref=node class="w-full" style=format!("height: {height}px")></div> }
}

#[component]
pub fn PriceChart(#[prop(into)] data: Signal<Option<CandlesDto>>, #[prop(into)] height: Signal<u32>) -> impl IntoView {
    let node = NodeRef::<Div>::new();
    Effect::new(move |_| {
        if let (Some(el), Some(d)) = (node.get(), data.get())
            && let Ok(json) = serde_json::to_string(&d) {
                chart_render(&el, &json);
            }
    });
    on_cleanup(move || {
        if let Some(el) = node.get_untracked() {
            chart_destroy(&el);
        }
    });
    view! { <div node_ref=node class="w-full" style=move || format!("height: {}px", height.get())></div> }
}
