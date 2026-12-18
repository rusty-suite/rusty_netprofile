//! Mini-courbe du trafic (~60 s) : reçu et émis sur la même échelle, sans axe ni texte.

use crate::traffic::{Series, SPARK_LEN};
use rusty_ui::tokens as tk;

pub const SIZE: egui::Vec2 = egui::vec2(120.0, 26.0);
/// Échelle minimale (1 Ko/s) : un trafic quasi nul reste une ligne plate au lieu d'être
/// agrandi jusqu'à ressembler à un pic.
const MIN_SCALE: f64 = 1024.0;

/// Points d'une courbe alignée à droite (les échantillons les plus récents sont à droite).
/// Seule la dernière minute (`SPARK_LEN` échantillons) est montrée.
pub fn points(values: &std::collections::VecDeque<f64>, rect: egui::Rect, scale: f64) -> Vec<egui::Pos2> {
    points_n(values, rect, scale, SPARK_LEN)
}

/// Points des `len` derniers échantillons, alignés à droite dans `rect`.
pub fn points_n(values: &std::collections::VecDeque<f64>, rect: egui::Rect, scale: f64, len: usize) -> Vec<egui::Pos2> {
    let step = rect.width() / (len.max(2) - 1) as f32;
    let shown = values.len().min(len);
    let offset = len - shown;
    values
        .iter()
        .skip(values.len() - shown)
        .enumerate()
        .map(|(i, v)| {
            let x = rect.left() + (offset + i) as f32 * step;
            let y = rect.bottom() - (v / scale).clamp(0.0, 1.0) as f32 * rect.height();
            egui::pos2(x, y)
        })
        .collect()
}

/// Mini-courbe cliquable (ouvre la vue détaillée du trafic) ; renvoie sa réponse.
pub fn show(ui: &mut egui::Ui, s: &Series) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(SIZE, egui::Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 3.0, tk::BG_INPUT);
    let recent = |q: &std::collections::VecDeque<f64>| q.iter().rev().take(SPARK_LEN).copied().collect::<Vec<f64>>();
    let scale = recent(&s.rx).into_iter().chain(recent(&s.tx)).fold(MIN_SCALE, f64::max);
    let inner = rect.shrink(2.0);
    for (values, color) in [(&s.rx, tk::ACCENT_TEAL_TEXT), (&s.tx, tk::ACCENT_RUST)] {
        let pts = points(values, inner, scale);
        if pts.len() >= 2 {
            painter.add(egui::Shape::line(pts, egui::Stroke::new(1.5, color)));
        }
    }
    if resp.hovered() {
        painter.rect_stroke(rect, 3.0, egui::Stroke::new(1.0, tk::ACCENT_TEAL), egui::StrokeKind::Inside);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}
