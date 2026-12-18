//! Vue détaillée du trafic d'une carte (clic sur sa mini-courbe) : grande courbe des
//! 5 dernières minutes avec graduations et lecture au survol, débits actuel / moyen / pic,
//! volumes depuis l'ouverture du programme, et communications de la carte (programmes,
//! adresses distantes, états), relues toutes les deux secondes.

use crate::app::App;
use crate::connections::{self, Conn};
use crate::model::Adapter;
use crate::traffic::{human_rate, Series, HISTORY_LEN};
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text};
use std::net::IpAddr;
use std::sync::mpsc::{self, Receiver};

/// Intervalle de relecture des communications (secondes).
const REFRESH: f64 = 2.0;
/// Échelle minimale de la courbe (1 Ko/s) : un trafic nul reste une ligne plate.
const MIN_SCALE: f64 = 1024.0;

pub struct TrafficView {
    pub adapter: Adapter,
    conns: Vec<Conn>,
    rx: Option<Receiver<Vec<Conn>>>,
    last: f64,
}

impl TrafficView {
    pub fn new(adapter: Adapter) -> TrafficView {
        TrafficView { adapter, conns: vec![], rx: None, last: f64::NEG_INFINITY }
    }
}

/// Adresses de la carte (communications à garder).
fn ips(a: &Adapter) -> Vec<IpAddr> {
    a.ipv4.iter().map(|x| IpAddr::V4(x.ip)).chain(a.ipv6.iter().map(|x| IpAddr::V6(x.ip))).collect()
}

/// Relecture des communications en arrière-plan, toutes les `REFRESH` secondes.
fn refresh(v: &mut TrafficView, now: f64) {
    if let Some(list) = v.rx.as_ref().and_then(|r| r.try_recv().ok()) {
        v.conns = list;
        v.rx = None;
    }
    if v.rx.is_none() && now - v.last >= REFRESH {
        v.last = now;
        let ips = ips(&v.adapter);
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(connections::list(&ips));
        });
        v.rx = Some(rx);
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let Some(view) = app.traffic_view.as_mut() else { return };
    refresh(view, now);
    ctx.request_repaint_after(std::time::Duration::from_millis(500));
    let a = view.adapter.clone();
    let conns = view.conns.clone();
    let series = app.traffic.with(&a.id, Clone::clone);
    let lang = app.lang.clone();
    let name = app.display_name(&a);
    let (mut open, mut close) = (true, false);
    ui_kit::dialog(
        ctx,
        "traffic_view",
        ui_kit::icons::phosphor::CHART_LINE,
        &lang.tf("trafficview.title", &[("adapter", &name)]),
        &mut open,
        |ui| {
            ui.set_min_width(660.0);
            match &series {
                Some(s) if !s.rx.is_empty() => {
                    chart(ui, &lang, s);
                    ui.add_space(tk::SPACE_2);
                    stats(ui, &lang, s);
                }
                _ => {
                    ui.label(Text::Body.rich(lang.t("trafficview.no_data")).color(tk::TEXT_MUTED));
                }
            }
            ui.add_space(tk::SPACE_3);
            let established = conns.iter().filter(|c| c.state == "ESTABLISHED").count();
            ui.label(Text::Heading.rich(lang.tf("trafficview.connections", &[("count", &conns.len().to_string()), ("established", &established.to_string())])).color(tk::TEXT_PRIMARY));
            if conns.is_empty() {
                ui.label(Text::Caption.rich(lang.t("trafficview.no_connections")).color(tk::TEXT_MUTED));
            } else {
                connection_table(ui, &lang, &conns);
            }
        },
        |ui| {
            if ui_kit::button(ui, &lang.t("details.close"), ButtonKind::Secondary).clicked() {
                close = true;
            }
        },
    );
    if !open || close {
        app.traffic_view = None;
    }
}

/// Grande courbe : reçu (aire et trait) et émis, graduations, lecture au survol.
fn chart(ui: &mut egui::Ui, lang: &crate::lang::Lang, s: &Series) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(600.0), 210.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, tk::BG_INPUT);
    let plot = Rect::from_min_max(rect.min + Vec2::new(70.0, 10.0), rect.max - Vec2::new(10.0, 24.0));
    let scale = nice_scale(s.rx.iter().chain(s.tx.iter()).fold(MIN_SCALE, |m, v| m.max(*v)));
    let small = egui::FontId::proportional(11.0);
    // Graduations : 4 paliers de débit, temps de -5 min à maintenant.
    for k in 0..=4 {
        let y = plot.bottom() - plot.height() * k as f32 / 4.0;
        painter.line_segment([Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)], Stroke::new(1.0, tk::BORDER));
        painter.text(Pos2::new(plot.left() - 8.0, y), egui::Align2::RIGHT_CENTER, human_rate(scale * k as f64 / 4.0), small.clone(), tk::TEXT_MUTED);
    }
    for (k, label) in [(0usize, "-5 min"), (1, "-4 min"), (2, "-3 min"), (3, "-2 min"), (4, "-1 min")] {
        let x = plot.left() + plot.width() * k as f32 / 5.0;
        painter.text(Pos2::new(x, plot.bottom() + 6.0), egui::Align2::CENTER_TOP, label, small.clone(), tk::TEXT_MUTED);
    }
    painter.text(Pos2::new(plot.right(), plot.bottom() + 6.0), egui::Align2::RIGHT_TOP, lang.t("trafficview.now"), small.clone(), tk::TEXT_MUTED);
    let rx = super::sparkline::points_n(&s.rx, plot, scale, HISTORY_LEN);
    let tx = super::sparkline::points_n(&s.tx, plot, scale, HISTORY_LEN);
    if rx.len() >= 2 {
        // Aire sous la courbe du reçu (bandes verticales : pas de polygone concave à remplir).
        for w in rx.windows(2) {
            let quad = vec![w[0], w[1], Pos2::new(w[1].x, plot.bottom()), Pos2::new(w[0].x, plot.bottom())];
            painter.add(egui::Shape::convex_polygon(quad, tk::ACCENT_TEAL.gamma_multiply(0.15), Stroke::NONE));
        }
        painter.add(egui::Shape::line(rx.clone(), Stroke::new(2.0, tk::ACCENT_TEAL_TEXT)));
    }
    if tx.len() >= 2 {
        painter.add(egui::Shape::line(tx.clone(), Stroke::new(2.0, tk::ACCENT_RUST)));
    }
    // Lecture au survol : ligne verticale et valeurs de l'instant pointé.
    if let Some(p) = resp.hover_pos().filter(|p| plot.contains(*p)) {
        let step = plot.width() / (HISTORY_LEN - 1) as f32;
        let slot = ((p.x - plot.left()) / step).round() as usize;
        let ago = HISTORY_LEN - 1 - slot.min(HISTORY_LEN - 1);
        let at = |q: &std::collections::VecDeque<f64>| q.len().checked_sub(1 + ago).and_then(|i| q.get(i)).copied();
        if let (Some(r), Some(t)) = (at(&s.rx), at(&s.tx)) {
            let x = plot.left() + slot as f32 * step;
            painter.line_segment([Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())], Stroke::new(1.0, tk::TEXT_MUTED));
            // Mots plutôt que flèches : la police de texte n'a pas tous les symboles.
            let text = format!("{} · {} {} · {} {}", lang.tf("trafficview.ago", &[("secs", &ago.to_string())]), lang.t("adapters.traffic_rx"), human_rate(r), lang.t("adapters.traffic_tx"), human_rate(t));
            resp.on_hover_text_at_pointer(text);
        }
    }
    // Légende.
    ui.horizontal(|ui| {
        legend(ui, tk::ACCENT_TEAL_TEXT, &lang.t("adapters.traffic_rx"));
        legend(ui, tk::ACCENT_RUST, &lang.t("adapters.traffic_tx"));
    });
}

fn legend(ui: &mut egui::Ui, color: Color32, text: &str) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(18.0, 10.0), Sense::hover());
    ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(2.5, color));
    ui.label(Text::Caption.rich(text).color(tk::TEXT_SECONDARY));
}

/// Échelle arrondie au-dessus du maximum (1, 2 ou 5 fois une puissance de 1024 ou de 10).
fn nice_scale(max: f64) -> f64 {
    let mut unit = 1.0;
    while max > unit * 1024.0 {
        unit *= 1024.0;
    }
    let v = max / unit;
    let step = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1024.0].into_iter().find(|s| *s >= v).unwrap_or(1024.0);
    step * unit
}

/// Débits actuel, moyen et de pointe, volumes depuis l'ouverture.
fn stats(ui: &mut egui::Ui, lang: &crate::lang::Lang, s: &Series) {
    let avg = |q: &std::collections::VecDeque<f64>| if q.is_empty() { 0.0 } else { q.iter().sum::<f64>() / q.len() as f64 };
    let peak = |q: &std::collections::VecDeque<f64>| q.iter().copied().fold(0.0, f64::max);
    egui::Grid::new("traffic_stats").num_columns(5).spacing([tk::SPACE_4, tk::SPACE_1]).show(ui, |ui| {
        for key in ["", "trafficview.now", "trafficview.average", "trafficview.peak", "trafficview.total"] {
            ui.label(Text::Label.rich(if key.is_empty() { String::new() } else { lang.t(key) }).color(tk::TEXT_SECONDARY));
        }
        ui.end_row();
        for (label, q, total, color) in [("adapters.traffic_rx", &s.rx, s.total_rx, tk::ACCENT_TEAL_TEXT), ("adapters.traffic_tx", &s.tx, s.total_tx, tk::ACCENT_RUST)] {
            ui.label(Text::Label.rich(lang.t(label)).color(color));
            for v in [q.back().copied().unwrap_or(0.0), avg(q), peak(q)] {
                ui.label(Text::Body.rich(human_rate(v)).color(tk::TEXT_PRIMARY));
            }
            ui.label(Text::Body.rich(human_size(total)).color(tk::TEXT_PRIMARY));
            ui.end_row();
        }
    });
}

/// Volume lisible : « 532 B », « 1.5 KB », « 12.3 MB ».
fn human_size(bytes: f64) -> String {
    human_rate(bytes).trim_end_matches("/s").to_owned()
}

/// Tableau des communications (programme, protocole, adresses, état).
fn connection_table(ui: &mut egui::Ui, lang: &crate::lang::Lang, conns: &[Conn]) {
    egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new("traffic_conns").num_columns(5).striped(true).spacing([tk::SPACE_4, tk::SPACE_1]).show(ui, |ui| {
            for key in ["trafficview.process", "trafficview.proto", "trafficview.local", "trafficview.remote", "trafficview.state"] {
                ui.label(Text::Label.rich(lang.t(key)).color(tk::TEXT_SECONDARY));
            }
            ui.end_row();
            for c in conns {
                let color = if c.state == "ESTABLISHED" { tk::TEXT_PRIMARY } else { tk::TEXT_MUTED };
                ui.label(Text::Body.rich(&c.process).color(color)).on_hover_text(format!("PID {}", c.pid));
                ui.label(Text::Caption.rich(c.proto).color(tk::TEXT_SECONDARY));
                ui.label(Text::Mono.rich(c.local.to_string()).color(tk::TEXT_SECONDARY));
                ui.label(Text::Mono.rich(c.remote.map(|r| r.to_string()).unwrap_or_else(|| "-".into())).color(color));
                ui.label(Text::Caption.rich(c.state).color(if c.state == "ESTABLISHED" { tk::SUCCESS } else { tk::TEXT_MUTED }));
                ui.end_row();
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_is_rounded_up() {
        assert_eq!(nice_scale(1000.0), 1024.0);
        assert_eq!(nice_scale(3.0 * 1024.0), 5.0 * 1024.0);
        assert_eq!(nice_scale(150.0 * 1024.0 * 1024.0), 200.0 * 1024.0 * 1024.0);
    }

    #[test]
    fn sizes_drop_the_per_second() {
        assert_eq!(human_size(1536.0), "1.5 KB");
    }
}
