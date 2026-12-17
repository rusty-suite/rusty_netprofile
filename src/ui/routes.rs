//! Page « Routes » : les cartes du PC en colonne, et les liens de routage entre elles.
//!
//! - Tirer d'une carte vers une autre crée un lien (routage activé sur les deux cartes,
//!   après confirmation) ;
//! - chaque lien est un arc de couleur, à gauche ou à droite de la colonne, placé pour ne
//!   croiser aucun autre arc du même côté (`routes::layout`) ;
//! - au survol, le lien s'éclaire ; un clic le sélectionne (effet néon) et affiche ses
//!   actions ; un lien dont le routage n'est pas (ou plus) actif est en pointillés.

use crate::app::{App, Confirm};
use crate::model::Adapter;
use crate::routes::{self, Link, Side};
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};

/// État de la page : lien sélectionné, carte d'où part un lien en cours de tracé.
#[derive(Default)]
pub struct RoutesState {
    pub selected: Option<Link>,
    drag_from: Option<String>,
}

const NODE_W: f32 = 280.0;
const NODE_H: f32 = 62.0;
const NODE_GAP: f32 = 26.0;
/// Écart minimal d'un arc et pas d'écart par rang d'emboîtement (points).
const ARC_BASE: f32 = 46.0;
const ARC_STEP: f32 = 30.0;
/// Distance du pointeur sous laquelle un lien est survolé (points).
const HIT: f32 = 7.0;

/// Couleurs des liens, dans l'ordre de création (contrastées sur le fond sombre).
const PALETTE: [Color32; 6] = [
    Color32::from_rgb(20, 184, 166),
    Color32::from_rgb(249, 115, 22),
    Color32::from_rgb(168, 85, 247),
    Color32::from_rgb(234, 179, 8),
    Color32::from_rgb(56, 189, 248),
    Color32::from_rgb(244, 114, 182),
];

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    super::admin_banner(app, ui);
    super::running_banner(app, ui);
    ui.label(Text::Body.rich(app.lang.t("routes.intro")).color(tk::TEXT_SECONDARY));
    ui.label(Text::Caption.rich(app.lang.t("routes.how")).color(tk::TEXT_MUTED));
    let nodes = app.visible_adapters();
    if nodes.len() < 2 {
        ui_kit::banner(ui, Tone::Info, &app.lang.t("routes.too_few"), None);
        return;
    }
    let links: Vec<Link> = app.settings.route_links.clone();
    // Liens dessinables (les deux cartes affichées) et leurs positions dans la colonne.
    let pos = |id: &str| nodes.iter().position(|n| n.id == id);
    let drawn: Vec<(usize, &Link, usize, usize)> = links.iter().enumerate().filter_map(|(k, l)| Some((k, l, pos(&l.a)?, pos(&l.b)?))).collect();
    let arcs = routes::layout(&drawn.iter().map(|d| (d.2, d.3)).collect::<Vec<_>>());
    let max_depth = arcs.iter().map(|a| a.depth).max().unwrap_or(0) as f32;
    let margin = ARC_BASE + ARC_STEP * (max_depth + 1.0) + 40.0;
    let height = nodes.len() as f32 * (NODE_H + NODE_GAP) + NODE_GAP;
    let can_act = app.elevated && !app.applying();

    egui::ScrollArea::both().auto_shrink([false, true]).show(ui, |ui| {
        let width = (NODE_W + 2.0 * margin).max(ui.available_width());
        let (area, bg) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
        let painter = ui.painter_at(area);
        let cx = area.center().x;
        let node_rect = |i: usize| Rect::from_min_size(Pos2::new(cx - NODE_W / 2.0, area.top() + NODE_GAP + i as f32 * (NODE_H + NODE_GAP)), Vec2::new(NODE_W, NODE_H));
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let time = ui.input(|i| i.time);

        // Courbes des liens.
        let curves: Vec<(usize, Vec<(f32, f32)>)> = drawn
            .iter()
            .zip(&arcs)
            .map(|(&(k, _, i, j), arc)| {
                let (ri, rj) = (node_rect(i), node_rect(j));
                let span = i.abs_diff(j) as f32;
                let bulge = ARC_BASE + ARC_STEP * arc.depth as f32 + 6.0 * span;
                let (x, dx) = match arc.side {
                    Side::Right => (ri.right(), bulge),
                    Side::Left => (ri.left(), -bulge),
                };
                let (y0, y1) = (ri.center().y, rj.center().y);
                (k, routes::bezier((x, y0), (x + dx, y0), (x + dx, y1), (x, y1), 40))
            })
            .collect();
        // Lien survolé (le plus proche sous le seuil), hors tracé d'un nouveau lien.
        let hovered = pointer.filter(|_| app.routes.drag_from.is_none()).and_then(|p| {
            curves.iter().map(|(k, c)| (*k, routes::distance_to_polyline((p.x, p.y), c))).filter(|(_, d)| *d <= HIT).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(k, _)| k)
        });

        for (k, curve) in &curves {
            let link = &links[*k];
            let color = PALETTE[*k % PALETTE.len()];
            let active = [&link.a, &link.b].iter().all(|id| nodes.iter().any(|n| &n.id == *id && n.forwarding == Some(true)));
            let pts: Vec<Pos2> = curve.iter().map(|(x, y)| Pos2::new(*x, *y)).collect();
            let selected = app.routes.selected.as_ref() == Some(link);
            if selected {
                // Néon : halos de plus en plus fins, qui respirent doucement.
                let pulse = 0.85 + 0.15 * (time * 3.0).sin() as f32;
                for (w, a) in [(20.0, 0.10), (13.0, 0.18), (8.0, 0.32)] {
                    painter.add(egui::Shape::line(pts.clone(), Stroke::new(w, color.gamma_multiply(a * pulse))));
                }
                painter.add(egui::Shape::line(pts.clone(), Stroke::new(3.5, lighten(color))));
                ui.ctx().request_repaint();
                continue;
            }
            if hovered == Some(*k) {
                painter.add(egui::Shape::line(pts.clone(), Stroke::new(9.0, color.gamma_multiply(0.22))));
            }
            let stroke = Stroke::new(if hovered == Some(*k) { 3.5 } else { 2.5 }, if active { color } else { color.gamma_multiply(0.6) });
            if active {
                painter.add(egui::Shape::line(pts, stroke));
            } else {
                painter.add(egui::Shape::dashed_line(&pts, stroke, 8.0, 6.0));
            }
        }

        // Cartes.
        let mut released_on: Option<usize> = None;
        for (i, n) in nodes.iter().enumerate() {
            let r = node_rect(i);
            let resp = ui.interact(r, ui.id().with(("route_node", &n.id)), Sense::click_and_drag());
            let target = app.routes.drag_from.as_deref().is_some_and(|f| f != n.id) && pointer.is_some_and(|p| r.contains(p));
            node(&painter, r, n, &app.lang, resp.hovered() || target);
            if resp.drag_started() && can_act {
                app.routes.drag_from = Some(n.id.clone());
                app.routes.selected = None;
            }
            if target && ui.input(|i| i.pointer.any_released()) {
                released_on = Some(i);
            }
        }
        // Lien en cours de tracé : trait pointillé jusqu'au pointeur.
        if let (Some(from), Some(p)) = (app.routes.drag_from.clone(), pointer) {
            if let Some(i) = pos(&from) {
                let r = node_rect(i);
                let start = if p.x >= r.center().x { r.right_center() } else { r.left_center() };
                painter.add(egui::Shape::dashed_line(&[start, p], Stroke::new(2.5, tk::ACCENT_TEAL_TEXT), 6.0, 5.0));
            }
        }
        if ui.input(|i| i.pointer.any_released()) {
            if let (Some(from), Some(i)) = (app.routes.drag_from.take(), released_on) {
                if let Some(link) = Link::new(&from, &nodes[i].id) {
                    if !links.contains(&link) {
                        let mut after = links.clone();
                        after.push(link.clone());
                        app.routes.selected = Some(link);
                        request(app, &nodes, after);
                    }
                }
            }
            app.routes.drag_from = None;
        }
        // Clic : sur un lien il le sélectionne, dans le vide il désélectionne.
        if bg.clicked() {
            app.routes.selected = hovered.map(|k| links[k].clone());
        }
        if hovered.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    });

    // Lien sélectionné : état et suppression.
    if let Some(sel) = app.routes.selected.clone().filter(|s| links.contains(s)) {
        ui_kit::card(ui, |ui| {
            let active = [&sel.a, &sel.b].iter().all(|id| nodes.iter().any(|n| &n.id == *id && n.forwarding == Some(true)));
            ui.label(Text::Heading.rich(format!("{}  ⇄  {}", sel.a, sel.b)).color(tk::TEXT_PRIMARY));
            let (key, color) = if active { ("routes.active", tk::SUCCESS) } else { ("routes.inactive", tk::WARNING) };
            ui.label(Text::Body.rich(app.lang.t(key)).color(color));
            ui.add_enabled_ui(can_act, |ui| {
                ui.horizontal(|ui| {
                    if !active && ui_kit::button_icon(ui, ui_kit::icons::CHECK, &app.lang.t("routes.reapply"), ButtonKind::Primary).clicked() {
                        // Lien gardé, routage relancé sur ses deux cartes.
                        let cards: Vec<Adapter> = nodes.iter().filter(|n| sel.touches(&n.id) && n.forwarding != Some(true)).cloned().collect();
                        app.confirm = Some(Confirm::Routes { links: links.clone(), enable: cards, disable: vec![] });
                    }
                    if ui_kit::button_icon(ui, ui_kit::icons::TRASH, &app.lang.t("routes.remove"), ButtonKind::Destructive).clicked() {
                        let after: Vec<Link> = links.iter().filter(|l| **l != sel).cloned().collect();
                        request(app, &nodes, after);
                    }
                });
            });
        });
    }
}

/// Demande le passage aux liens `after` : confirmation avec les cartes à activer ou à
/// couper. Sans changement de routage, les liens sont enregistrés tout de suite.
fn request(app: &mut App, nodes: &[Adapter], after: Vec<Link>) {
    let (on, off) = routes::changes(&app.settings.route_links, &after);
    let pick = |ids: &[String], want: bool| -> Vec<Adapter> { nodes.iter().filter(|n| ids.contains(&n.id) && n.forwarding != Some(want)).cloned().collect() };
    let (enable, disable) = (pick(&on, true), pick(&off, false));
    if enable.is_empty() && disable.is_empty() {
        app.settings.route_links = after;
        app.save_settings();
        return;
    }
    app.confirm = Some(Confirm::Routes { links: after, enable, disable });
}

/// Une carte de la colonne : icône, nom, adresse IPv4, état du routage.
fn node(painter: &egui::Painter, r: Rect, n: &Adapter, lang: &crate::lang::Lang, highlight: bool) {
    let stroke = Stroke::new(if highlight { 2.0 } else { 1.0 }, if highlight { tk::ACCENT_TEAL } else { tk::BORDER });
    painter.rect(r, ui_kit::theme::radius(tk::RADIUS_LG), tk::BG_RAISED, stroke, egui::StrokeKind::Inside);
    let font = |size: f32| egui::FontId::proportional(size);
    painter.text(r.left_center() + Vec2::new(14.0, 0.0), egui::Align2::LEFT_CENTER, n.kind.icon(), ui_kit::icons::font(20.0), tk::TEXT_SECONDARY);
    painter.text(r.left_top() + Vec2::new(46.0, 12.0), egui::Align2::LEFT_TOP, &n.id, font(15.0), tk::TEXT_PRIMARY);
    let ip = n.ipv4.first().map(|a| format!("{}/{}", a.ip, a.prefix)).unwrap_or_else(|| "-".into());
    painter.text(r.left_top() + Vec2::new(46.0, 34.0), egui::Align2::LEFT_TOP, ip, font(12.0), tk::TEXT_MUTED);
    let (key, color) = match n.forwarding {
        Some(true) => ("routes.on", tk::SUCCESS),
        Some(false) => ("routes.off", tk::TEXT_MUTED),
        None => ("routes.unknown", tk::TEXT_MUTED),
    };
    painter.text(r.right_center() - Vec2::new(12.0, 0.0), egui::Align2::RIGHT_CENTER, lang.t(key), font(12.0), color);
    // Points d'attache des liens, de chaque côté.
    for p in [r.left_center(), r.right_center()] {
        painter.circle(p, 4.0, tk::BG_PANEL, Stroke::new(1.5, tk::TEXT_MUTED));
    }
}

/// Couleur du cœur d'un lien néon : éclaircie vers le blanc.
fn lighten(c: Color32) -> Color32 {
    let mix = |v: u8| v + ((255 - v) as f32 * 0.55) as u8;
    Color32::from_rgb(mix(c.r()), mix(c.g()), mix(c.b()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neon_core_is_lighter_than_its_color() {
        let c = lighten(PALETTE[0]);
        assert!(c.r() > PALETTE[0].r() && c.g() >= PALETTE[0].g() && c.b() >= PALETTE[0].b());
    }
}
