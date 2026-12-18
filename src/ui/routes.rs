//! Page « Routes » : les cartes du PC et les liens de routage entre elles.
//!
//! Deux vues au choix (gardée dans les réglages) :
//! - **colonne** : cartes l'une sous l'autre, liens en arcs à gauche ou à droite, placés pour
//!   ne croiser aucun autre arc du même côté (`routes::layout`) ;
//! - **cercle** : schéma où les cartes entourent un cercle et les liens le traversent en
//!   courbes douces vers le centre, chaque ligne bien visible.
//!
//! Tirer d'une carte vers une autre crée un lien (routage activé sur les deux cartes, après
//! confirmation). Au survol d'un lien, une petite case montre le trafic de ses deux cartes ;
//! un clic le sélectionne (effet néon) ; la touche Suppr le supprime (après confirmation).
//! Un lien dont le routage n'est pas (ou plus) actif est en pointillés.

use super::kind_icon::{self, Activity};
use crate::app::{App, Confirm, RouteView};
use crate::model::Adapter;
use crate::routes::{self, Link, Side};
use crate::traffic::human_rate;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};

/// État de la page : lien sélectionné, carte d'où part un lien en cours de tracé.
#[derive(Default)]
pub struct RoutesState {
    pub selected: Option<Link>,
    drag_from: Option<String>,
}

const NODE_W: f32 = 300.0;
const NODE_H: f32 = 62.0;
const NODE_GAP: f32 = 26.0;
/// Cartes de la vue en cercle (plus étroites : elles sont nombreuses autour du cercle).
const RING_W: f32 = 210.0;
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

/// Disposition d'une vue : place de chaque carte et courbe de chaque lien dessinable.
struct Scene {
    size: Vec2,
    nodes: Vec<Rect>,
    /// (index du lien dans les réglages, points de la courbe relatifs à la zone).
    curves: Vec<(usize, Vec<(f32, f32)>)>,
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    super::admin_banner(app, ui);
    super::running_banner(app, ui);
    ui.label(Text::Body.rich(app.lang.t("routes.intro")).color(tk::TEXT_SECONDARY));
    ui.label(Text::Caption.rich(app.lang.t("routes.how")).color(tk::TEXT_MUTED));
    // Choix de la vue, gardé dans les réglages.
    let views = [RouteView::Column, RouteView::Circle];
    let labels: Vec<String> = views.iter().map(|v| app.lang.t(v.key())).collect();
    let mut idx = views.iter().position(|v| *v == app.settings.route_view).unwrap_or(0);
    ui.horizontal(|ui| {
        ui.label(Text::Label.rich(app.lang.t("routes.view")).color(tk::TEXT_SECONDARY));
        ui_kit::select(ui, "route_view", &mut idx, &labels);
    });
    if views[idx] != app.settings.route_view {
        app.settings.route_view = views[idx];
        app.save_settings();
    }

    let nodes = app.visible_adapters();
    if nodes.len() < 2 {
        ui_kit::banner(ui, Tone::Info, &app.lang.t("routes.too_few"), None);
        return;
    }
    let links: Vec<Link> = app.settings.route_links.clone();
    let can_act = app.elevated && !app.applying();
    if !app.elevated {
        ui.label(Text::Caption.rich(app.lang.t("routes.admin_needed")).color(tk::WARNING));
    }

    let scene = match app.settings.route_view {
        RouteView::Column => column(&nodes, &links),
        RouteView::Circle => circle(&nodes, &links),
    };
    let active_link = |l: &Link| [&l.a, &l.b].iter().all(|id| nodes.iter().any(|n| &n.id == *id && n.forwarding == Some(true)));

    egui::ScrollArea::both().auto_shrink([false, true]).show(ui, |ui| {
        let width = scene.size.x.max(ui.available_width());
        let (area, bg) = ui.allocate_exact_size(Vec2::new(width, scene.size.y), Sense::click());
        let offset = Vec2::new(area.left() + (width - scene.size.x) / 2.0, area.top());
        let painter = ui.painter_at(area);
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let time = ui.input(|i| i.time);
        let node_rect = |i: usize| scene.nodes[i].translate(offset);
        let curves: Vec<(usize, Vec<Pos2>)> = scene.curves.iter().map(|(k, c)| (*k, c.iter().map(|(x, y)| Pos2::new(x + offset.x, y + offset.y)).collect())).collect();

        // Lien survolé (le plus proche sous le seuil), hors tracé d'un nouveau lien.
        let hovered = pointer.filter(|_| app.routes.drag_from.is_none()).and_then(|p| {
            curves
                .iter()
                .map(|(k, c)| (*k, routes::distance_to_polyline((p.x, p.y), &c.iter().map(|q| (q.x, q.y)).collect::<Vec<_>>())))
                .filter(|(_, d)| *d <= HIT)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(k, _)| k)
        });

        for (k, pts) in &curves {
            let link = &links[*k];
            let color = PALETTE[*k % PALETTE.len()];
            let active = active_link(link);
            if app.routes.selected.as_ref() == Some(link) {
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
                painter.add(egui::Shape::line(pts.clone(), stroke));
            } else {
                painter.add(egui::Shape::dashed_line(pts, stroke, 8.0, 6.0));
            }
        }

        // Cartes (dessinées après les liens : en vue cercle, les liens passent dessous).
        let mut released_on: Option<usize> = None;
        for (i, n) in nodes.iter().enumerate() {
            let r = node_rect(i);
            let resp = ui.interact(r, ui.id().with(("route_node", &n.id)), Sense::click_and_drag());
            let target = app.routes.drag_from.as_deref().is_some_and(|f| f != n.id) && pointer.is_some_and(|p| r.contains(p));
            let name = app.display_name(n);
            node(ui, &painter, r, n, &name, &app.lang, Activity::of(n, &app.traffic), resp.hovered() || target);
            resp.on_hover_text(format!("{name}\n{}", app.lang.t(n.kind.label_key())));
            if target && ui.input(|i| i.pointer.any_released()) {
                released_on = Some(i);
            }
            if ui.input(|i| i.pointer.any_pressed()) && pointer.is_some_and(|p| r.contains(p)) && can_act {
                app.routes.drag_from = Some(n.id.clone());
                app.routes.selected = None;
            }
        }
        // Lien en cours de tracé : trait pointillé jusqu'au pointeur.
        if let (Some(from), Some(p)) = (app.routes.drag_from.clone(), pointer) {
            if let Some(i) = nodes.iter().position(|n| n.id == from) {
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
        // Case du survol : trafic des deux cartes du lien.
        if let Some(k) = hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            let link = links[k].clone();
            let bg = bg.clone().on_hover_ui_at_pointer(|ui| traffic_box(app, ui, &nodes, &link, active_link(&link)));
            if bg.clicked() {
                app.routes.selected = Some(link);
            }
        } else if bg.clicked() {
            app.routes.selected = None;
        }
    });

    // Lien sélectionné : trafic, état, actions ; Suppr le supprime.
    if let Some(sel) = app.routes.selected.clone().filter(|s| links.contains(s)) {
        let active = active_link(&sel);
        ui_kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                let (a, b) = (name_of(app, &nodes, &sel.a), name_of(app, &nodes, &sel.b));
                ui.label(Text::Heading.rich(a).color(tk::TEXT_PRIMARY));
                ui.label(ui_kit::icons::rich(ui_kit::icons::phosphor::ARROWS_LEFT_RIGHT, 18.0).color(tk::ACCENT_TEAL_TEXT));
                ui.label(Text::Heading.rich(b).color(tk::TEXT_PRIMARY));
            });
            traffic_box(app, ui, &nodes, &sel, active);
            ui.add_enabled_ui(can_act, |ui| {
                ui.horizontal(|ui| {
                    if !active && ui_kit::button_icon(ui, ui_kit::icons::CHECK, &app.lang.t("routes.reapply"), ButtonKind::Primary).clicked() {
                        // Lien gardé, routage relancé sur ses deux cartes.
                        let cards: Vec<Adapter> = nodes.iter().filter(|n| sel.touches(&n.id) && n.forwarding != Some(true)).cloned().collect();
                        app.confirm = Some(Confirm::Routes { links: links.clone(), enable: cards, disable: vec![] });
                    }
                    let r = ui_kit::button_icon(ui, ui_kit::icons::TRASH, &app.lang.t("routes.remove"), ButtonKind::Destructive);
                    if r.on_hover_text(app.lang.t("routes.remove_tip")).clicked() {
                        remove(app, &nodes, &links, &sel);
                    }
                });
            });
        });
        let delete = ui.input(|i| i.key_pressed(egui::Key::Delete)) && !ui.ctx().wants_keyboard_input();
        if delete && can_act && app.confirm.is_none() {
            remove(app, &nodes, &links, &sel);
        }
    }
}

/// Nom affiché d'une carte par son identifiant (nom donné dans le programme, sinon le sien).
fn name_of(app: &App, nodes: &[Adapter], id: &str) -> String {
    nodes.iter().find(|n| n.id == id).map(|n| app.display_name(n)).unwrap_or_else(|| id.to_owned())
}

/// Case « trafic » d'un lien : débit reçu / émis de chacune de ses deux cartes.
fn traffic_box(app: &App, ui: &mut egui::Ui, nodes: &[Adapter], link: &Link, active: bool) {
    let (key, color) = if active { ("routes.active", tk::SUCCESS) } else { ("routes.inactive", tk::WARNING) };
    ui.label(Text::Caption.rich(app.lang.t(key)).color(color));
    egui::Grid::new(("link_traffic", &link.a, &link.b)).num_columns(3).spacing([tk::SPACE_3, tk::SPACE_1]).show(ui, |ui| {
        for id in [&link.a, &link.b] {
            ui.label(Text::Label.rich(name_of(app, nodes, id)).color(tk::TEXT_SECONDARY));
            let rates = app.traffic.with(id, |s| (s.rx_now(), s.tx_now()));
            let (rx, tx) = rates.map(|(r, t)| (human_rate(r), human_rate(t))).unwrap_or(("-".into(), "-".into()));
            ui.label(Text::Body.rich(format!("{}  {rx}", ui_kit::icons::phosphor::ARROW_DOWN)).font(ui_kit::icons::font(13.0)).color(tk::ACCENT_TEAL_TEXT));
            ui.label(Text::Body.rich(format!("{}  {tx}", ui_kit::icons::phosphor::ARROW_UP)).font(ui_kit::icons::font(13.0)).color(tk::ACCENT_RUST));
            ui.end_row();
        }
    });
}

/// Demande la suppression du lien `sel`.
fn remove(app: &mut App, nodes: &[Adapter], links: &[Link], sel: &Link) {
    let after: Vec<Link> = links.iter().filter(|l| *l != sel).cloned().collect();
    request(app, nodes, after);
}

/// Vue en colonne : cartes l'une sous l'autre, arcs emboîtés à gauche et à droite.
fn column(nodes: &[Adapter], links: &[Link]) -> Scene {
    let pos = |id: &str| nodes.iter().position(|n| n.id == id);
    let drawn: Vec<(usize, usize, usize)> = links.iter().enumerate().filter_map(|(k, l)| Some((k, pos(&l.a)?, pos(&l.b)?))).collect();
    let arcs = routes::layout(&drawn.iter().map(|d| (d.1, d.2)).collect::<Vec<_>>());
    let max_depth = arcs.iter().map(|a| a.depth).max().unwrap_or(0) as f32;
    let margin = ARC_BASE + ARC_STEP * (max_depth + 1.0) + 40.0;
    let size = Vec2::new(NODE_W + 2.0 * margin, nodes.len() as f32 * (NODE_H + NODE_GAP) + NODE_GAP);
    let rects: Vec<Rect> = (0..nodes.len()).map(|i| Rect::from_min_size(Pos2::new(margin, NODE_GAP + i as f32 * (NODE_H + NODE_GAP)), Vec2::new(NODE_W, NODE_H))).collect();
    let curves = drawn
        .iter()
        .zip(&arcs)
        .map(|(&(k, i, j), arc)| {
            let (ri, rj) = (rects[i], rects[j]);
            let bulge = ARC_BASE + ARC_STEP * arc.depth as f32 + 6.0 * i.abs_diff(j) as f32;
            let (x, dx) = match arc.side {
                Side::Right => (ri.right(), bulge),
                Side::Left => (ri.left(), -bulge),
            };
            let (y0, y1) = (ri.center().y, rj.center().y);
            (k, routes::bezier((x, y0), (x + dx, y0), (x + dx, y1), (x, y1), 40))
        })
        .collect();
    Scene { size, nodes: rects, curves }
}

/// Vue en cercle : cartes réparties sur un cercle, liens en courbes qui passent par
/// l'intérieur (attirées vers le centre), chaque ligne nettement séparée des autres.
fn circle(nodes: &[Adapter], links: &[Link]) -> Scene {
    let n = nodes.len();
    let radius = ring_radius(n);
    let pad = RING_W / 2.0 + 24.0;
    let size = Vec2::new(2.0 * (radius + pad), 2.0 * (radius + NODE_H) + 40.0);
    let c = Pos2::new(size.x / 2.0, size.y / 2.0);
    let at = |i: usize| Pos2::new(c.x, c.y) + ring_offset(i, n, radius);
    let rects: Vec<Rect> = (0..n).map(|i| Rect::from_center_size(at(i), Vec2::new(RING_W, NODE_H))).collect();
    let pos = |id: &str| nodes.iter().position(|x| x.id == id);
    let curves = links
        .iter()
        .enumerate()
        .filter_map(|(k, l)| {
            let (i, j) = (pos(&l.a)?, pos(&l.b)?);
            let (p0, p3) = (at(i), at(j));
            // Points de contrôle tirés vers le centre : la courbe traverse le cercle.
            let pull = |p: Pos2| Pos2::new(p.x + (c.x - p.x) * 0.55, p.y + (c.y - p.y) * 0.55);
            let (p1, p2) = (pull(p0), pull(p3));
            Some((k, routes::bezier((p0.x, p0.y), (p1.x, p1.y), (p2.x, p2.y), (p3.x, p3.y), 40)))
        })
        .collect();
    Scene { size, nodes: rects, curves }
}

/// Position d'une carte sur le cercle (la première en haut, puis dans le sens horaire).
fn ring_offset(i: usize, n: usize, radius: f32) -> Vec2 {
    let a = -std::f32::consts::FRAC_PI_2 + i as f32 / n.max(1) as f32 * std::f32::consts::TAU;
    Vec2::new(radius * a.cos(), radius * a.sin())
}

/// Plus petit rayon (pas de 10 points) où aucune carte n'en touche une autre, marge comprise.
fn ring_radius(n: usize) -> f32 {
    let gap = Vec2::new(RING_W + 12.0, NODE_H + 12.0);
    let fits = |r: f32| {
        (0..n).all(|i| {
            (i + 1..n).all(|j| {
                let d = ring_offset(i, n, r) - ring_offset(j, n, r);
                d.x.abs() >= gap.x || d.y.abs() >= gap.y
            })
        })
    };
    let mut r = 170.0;
    while !fits(r) && r < 3000.0 {
        r += 10.0;
    }
    r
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

/// Texte raccourci avec « … » pour tenir dans `max` points de large.
fn elide(ui: &egui::Ui, text: &str, font: &egui::FontId, max: f32) -> String {
    let width = |t: &str| ui.fonts(|f| f.layout_no_wrap(t.to_owned(), font.clone(), Color32::WHITE).size().x);
    if width(text) <= max {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    // Recherche du plus long début qui tient, « … » compris.
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        if width(&candidate) <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    chars[..lo].iter().collect::<String>().trim_end().to_owned() + "…"
}

/// Une carte : icône (colorée selon l'activité), nom, puis adresse IPv4 et état du routage
/// sur la seconde ligne. Le nom est raccourci s'il est trop long (nom complet au survol).
#[allow(clippy::too_many_arguments)]
fn node(ui: &egui::Ui, painter: &egui::Painter, r: Rect, n: &Adapter, name: &str, lang: &crate::lang::Lang, activity: Activity, highlight: bool) {
    let stroke = Stroke::new(if highlight { 2.0 } else { 1.0 }, if highlight { tk::ACCENT_TEAL } else { tk::BORDER });
    painter.rect(r, ui_kit::theme::radius(tk::RADIUS_LG), tk::BG_RAISED, stroke, egui::StrokeKind::Inside);
    kind_icon::paint(painter, r.left_center() + Vec2::new(24.0, 0.0), 22.0, n.kind, activity.color());
    let text_left = r.left() + 46.0;
    let room = r.right() - 12.0 - text_left;
    let big = egui::FontId::proportional(15.0);
    let small = egui::FontId::proportional(12.0);
    painter.text(Pos2::new(text_left, r.top() + 11.0), egui::Align2::LEFT_TOP, elide(ui, name, &big, room), big, tk::TEXT_PRIMARY);
    // Seconde ligne : adresse à gauche, état du routage à droite, sans se chevaucher.
    let (key, color) = match n.forwarding {
        Some(true) => ("routes.on", tk::SUCCESS),
        Some(false) => ("routes.off", tk::TEXT_MUTED),
        None => ("routes.unknown", tk::TEXT_MUTED),
    };
    let state = lang.t(key);
    let state_w = ui.fonts(|f| f.layout_no_wrap(state.clone(), small.clone(), color).size().x);
    painter.text(Pos2::new(r.right() - 12.0, r.top() + 35.0), egui::Align2::RIGHT_TOP, &state, small.clone(), color);
    let ip = n.ipv4.first().map(|a| format!("{}/{}", a.ip, a.prefix)).unwrap_or_else(|| "-".into());
    painter.text(Pos2::new(text_left, r.top() + 35.0), egui::Align2::LEFT_TOP, elide(ui, &ip, &small, room - state_w - 10.0), small, tk::TEXT_MUTED);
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

    fn adapters(n: usize) -> Vec<Adapter> {
        (0..n).map(|i| Adapter { id: format!("Carte {i}"), ..Adapter::default() }).collect()
    }

    #[test]
    fn neon_core_is_lighter_than_its_color() {
        let c = lighten(PALETTE[0]);
        assert!(c.r() > PALETTE[0].r() && c.g() >= PALETTE[0].g() && c.b() >= PALETTE[0].b());
    }

    #[test]
    fn views_place_every_card_without_overlap() {
        let nodes = adapters(7);
        let links = vec![Link::new("Carte 0", "Carte 3").unwrap(), Link::new("Carte 1", "Carte 5").unwrap()];
        for scene in [column(&nodes, &links), circle(&nodes, &links)] {
            assert_eq!(scene.nodes.len(), 7);
            assert_eq!(scene.curves.len(), 2);
            for (i, a) in scene.nodes.iter().enumerate() {
                assert!(a.min.x >= 0.0 && a.min.y >= 0.0 && a.max.x <= scene.size.x && a.max.y <= scene.size.y, "carte {i} hors de la zone");
                for b in &scene.nodes[i + 1..] {
                    assert!(!a.intersects(*b), "cartes superposées");
                }
            }
        }
    }

    #[test]
    fn circle_links_start_and_end_on_their_cards() {
        let nodes = adapters(5);
        let s = circle(&nodes, &[Link::new("Carte 0", "Carte 2").unwrap()]);
        let pts = &s.curves[0].1;
        let first = Pos2::new(pts[0].0, pts[0].1);
        let last = Pos2::new(pts[pts.len() - 1].0, pts[pts.len() - 1].1);
        assert!(s.nodes[0].contains(first) && s.nodes[2].contains(last));
    }
}
