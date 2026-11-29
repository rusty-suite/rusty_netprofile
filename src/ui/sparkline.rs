//! Mini-courbe du trafic (~60 s) : reçu et émis sur la même échelle, sans axe ni texte.

use crate::traffic::{Series, HISTORY_LEN};
use rusty_ui::tokens as tk;

pub const SIZE: egui::Vec2 = egui::vec2(120.0, 26.0);
/// Échelle minimale (1 Ko/s) : un trafic quasi nul reste une ligne plate au lieu d'être
/// agrandi jusqu'à ressembler à un pic.
const MIN_SCALE: f64 = 1024.0;

/// Points d'une courbe alignée à droite (les échantillons les plus récents sont à droite).
fn points(values: &std::collections::VecDeque<f64>, rect: egui::Rect, scale: f64) -> Vec<egui::Pos2> {
    let step = rect.width() / (HISTORY_LEN - 1) as f32;
    let offset = HISTORY_LEN - values.len();
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = rect.left() + (offset + i) as f32 * step;
            let y = rect.bottom() - (v / scale).clamp(0.0, 1.0) as f32 * rect.height();
            egui::pos2(x, y)
        })
        .collect()
}

pub fn show(ui: &mut egui::Ui, s: &Series) {
    let (rect, _) = ui.allocate_exact_size(SIZE, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, tk::BG_INPUT);
    let scale = s.rx.iter().chain(s.tx.iter()).fold(MIN_SCALE, |m, v| m.max(*v));
    let inner = rect.shrink(2.0);
    for (values, color) in [(&s.rx, tk::ACCENT_TEAL_TEXT), (&s.tx, tk::ACCENT_RUST)] {
        let pts = points(values, inner, scale);
        if pts.len() >= 2 {
            painter.add(egui::Shape::line(pts, egui::Stroke::new(1.5, color)));
        }
    }
}
