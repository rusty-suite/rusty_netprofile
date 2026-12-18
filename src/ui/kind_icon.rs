//! Icône du type d'une carte, et sa couleur selon l'activité.
//!
//! Les cartes Ethernet physiques ont un port RJ45 dessiné au trait (même épaisseur et même
//! style que les icônes Phosphor du kit, qui n'en ont pas) ; les autres types gardent leur
//! icône du kit. La couleur dit si la carte sert : données qui passent (couleur vive),
//! connectée sans trafic, ou déconnectée (grisée).

use crate::kind::AdapterKind;
use crate::model::Adapter;
use crate::traffic::Monitor;
use egui::{Color32, Pos2, Rect, Stroke, Vec2};
use rusty_ui::{self as ui_kit, tokens as tk};

/// Débit (octets/s, reçu + émis) au-dessus duquel la carte est dite « active ».
const ACTIVE_BPS: f64 = 1024.0;

/// État d'activité d'une carte, pour la couleur de son icône.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    /// Des données passent en ce moment.
    Busy,
    /// Connectée, sans trafic notable.
    Idle,
    /// Câble débranché, Wi-Fi non associé, carte désactivée.
    Down,
}

impl Activity {
    pub fn of(a: &Adapter, monitor: &Monitor) -> Activity {
        if !a.is_connected() {
            return Activity::Down;
        }
        let rate = monitor.with(&a.id, |s| s.rx_now() + s.tx_now()).unwrap_or(0.0);
        if rate >= ACTIVE_BPS { Activity::Busy } else { Activity::Idle }
    }

    pub fn color(self) -> Color32 {
        match self {
            Activity::Busy => tk::ACCENT_TEAL_TEXT,
            Activity::Idle => tk::TEXT_SECONDARY,
            Activity::Down => tk::TEXT_MUTED,
        }
    }
}

/// Dessine l'icône du type `kind`, de côté `size`, centrée en `center`.
pub fn paint(painter: &egui::Painter, center: Pos2, size: f32, kind: AdapterKind, color: Color32) {
    if kind == AdapterKind::Ethernet {
        rj45(painter, Rect::from_center_size(center, Vec2::splat(size)), color);
    } else {
        painter.text(center, egui::Align2::CENTER_CENTER, kind.icon(), ui_kit::icons::font(size), color);
    }
}

/// Icône dans une interface : place réservée (largeur = hauteur = `size`), puis dessin.
pub fn show(ui: &mut egui::Ui, size: f32, kind: AdapterKind, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    paint(ui.painter(), rect.center(), size, kind, color);
    resp
}

/// Port RJ45 vu de face : corps arrondi avec l'encoche du loquet en bas, et les huit
/// contacts en haut. Trait de 1/16 de la taille, comme les icônes Phosphor « Regular ».
fn rj45(painter: &egui::Painter, r: Rect, color: Color32) {
    let s = r.width();
    let stroke = Stroke::new((s / 16.0).max(1.2), color);
    let (l, t, w, h) = (r.left() + s * 0.14, r.top() + s * 0.18, s * 0.72, s * 0.64);
    let x = |fx: f32| l + w * fx;
    let y = |fy: f32| t + h * fy;
    // Contour : rectangle, et en bas une encoche plus étroite (le loquet du connecteur).
    let outline = vec![
        Pos2::new(x(0.0), y(0.0)),
        Pos2::new(x(1.0), y(0.0)),
        Pos2::new(x(1.0), y(0.78)),
        Pos2::new(x(0.72), y(0.78)),
        Pos2::new(x(0.72), y(1.0)),
        Pos2::new(x(0.28), y(1.0)),
        Pos2::new(x(0.28), y(0.78)),
        Pos2::new(x(0.0), y(0.78)),
    ];
    painter.add(egui::Shape::closed_line(outline, stroke));
    // Contacts : quatre traits courts (lisibles à petite taille, la forme suffit).
    for k in 0..4 {
        let fx = 0.22 + 0.187 * k as f32;
        painter.line_segment([Pos2::new(x(fx), y(0.16)), Pos2::new(x(fx), y(0.38))], stroke);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_colors_are_distinct() {
        let c = [Activity::Busy, Activity::Idle, Activity::Down].map(Activity::color);
        assert!(c[0] != c[1] && c[1] != c[2] && c[0] != c[2]);
    }
}
