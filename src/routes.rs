//! Routage entre cartes réseau (page « Routes ») : calcul pur, testé partout.
//!
//! Un *lien* entre deux cartes signifie : ce PC transmet le trafic d'un réseau à l'autre
//! (routage IP activé sur les deux cartes). Les liens voulus sont gardés dans les réglages ;
//! le routage réel de chaque carte est relu sur le système.
//!
//! Dessin : les cartes sont en colonne et chaque lien est un arc tracé à gauche ou à droite
//! de la colonne. Deux arcs du même côté ne se croisent que si leurs extrémités
//! s'entrelacent (a < c < b < d) : chaque lien est placé du côté où il ne croise rien, et
//! s'écarte d'autant plus que les cartes reliées sont éloignées (les arcs s'emboîtent sans
//! se toucher).

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Lien entre deux cartes (identifiants, dans l'ordre alphabétique).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Link {
    pub a: String,
    pub b: String,
}

impl Link {
    /// Lien entre deux cartes différentes ; `None` pour une carte reliée à elle-même.
    pub fn new(x: &str, y: &str) -> Option<Link> {
        match x.cmp(y) {
            std::cmp::Ordering::Less => Some(Link { a: x.to_owned(), b: y.to_owned() }),
            std::cmp::Ordering::Greater => Some(Link { a: y.to_owned(), b: x.to_owned() }),
            std::cmp::Ordering::Equal => None,
        }
    }

    pub fn touches(&self, id: &str) -> bool {
        self.a == id || self.b == id
    }
}

/// Cartes qui doivent router : celles qui ont au moins un lien.
pub fn routing_cards(links: &[Link]) -> BTreeSet<String> {
    links.iter().flat_map(|l| [l.a.clone(), l.b.clone()]).collect()
}

/// Changements de routage pour passer de `before` à `after` : cartes à activer, cartes à
/// désactiver. Une carte encore reliée par un autre lien reste active.
pub fn changes(before: &[Link], after: &[Link]) -> (Vec<String>, Vec<String>) {
    let (old, new) = (routing_cards(before), routing_cards(after));
    (new.difference(&old).cloned().collect(), old.difference(&new).cloned().collect())
}

/// Liens après le renommage d'une carte (`old` → `new`), toujours dans l'ordre et sans
/// doublon.
pub fn rename_card(links: &[Link], old: &str, new: &str) -> Vec<Link> {
    let swap = |id: &str| if id == old { new.to_owned() } else { id.to_owned() };
    let mut out: Vec<Link> = Vec::new();
    for l in links {
        if let Some(n) = Link::new(&swap(&l.a), &swap(&l.b)) {
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

/// Côté de la colonne où passe un arc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Deux arcs (positions dans la colonne) se croisent-ils s'ils sont du même côté ?
pub fn crosses(x: (usize, usize), y: (usize, usize)) -> bool {
    let (a, b) = (x.0.min(x.1), x.0.max(x.1));
    let (c, d) = (y.0.min(y.1), y.0.max(y.1));
    (a < c && c < b && b < d) || (c < a && a < d && d < b)
}

/// Arc d'un lien : côté et écart (rang d'emboîtement, 0 = le plus près de la colonne).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arc {
    pub side: Side,
    pub depth: usize,
}

/// Place les arcs (positions des deux cartes dans la colonne) : du côté où ils ne croisent
/// aucun arc déjà placé (les plus courts d'abord) ; à défaut, du côté où ils en croisent le
/// moins. Le rang d'emboîtement est le nombre d'arcs du même côté qu'il englobe.
pub fn layout(arcs: &[(usize, usize)]) -> Vec<Arc> {
    let mut order: Vec<usize> = (0..arcs.len()).collect();
    order.sort_by_key(|&i| (arcs[i].0.abs_diff(arcs[i].1), i));
    let mut sides: Vec<Option<Side>> = vec![None; arcs.len()];
    for &i in &order {
        let count = |s: Side| (0..arcs.len()).filter(|&j| sides[j] == Some(s) && crosses(arcs[i], arcs[j])).count();
        let (l, r) = (count(Side::Left), count(Side::Right));
        sides[i] = Some(if r <= l { Side::Right } else { Side::Left });
    }
    (0..arcs.len())
        .map(|i| {
            let side = sides[i].unwrap_or(Side::Right);
            let (a, b) = (arcs[i].0.min(arcs[i].1), arcs[i].0.max(arcs[i].1));
            // Arcs englobés du même côté : celui-ci passe au-dessus d'eux.
            let depth = (0..arcs.len())
                .filter(|&j| j != i && sides[j] == Some(side))
                .filter(|&j| {
                    let (c, d) = (arcs[j].0.min(arcs[j].1), arcs[j].0.max(arcs[j].1));
                    a <= c && d <= b && (c, d) != (a, b)
                })
                .count();
            Arc { side, depth }
        })
        .collect()
}

/// Points d'une courbe de Bézier cubique (tracé et détection du survol).
pub fn bezier(p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), p3: (f32, f32), steps: usize) -> Vec<(f32, f32)> {
    (0..=steps)
        .map(|k| {
            let t = k as f32 / steps.max(1) as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            (a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1)
        })
        .collect()
}

/// Distance d'un point à une ligne brisée.
pub fn distance_to_polyline(p: (f32, f32), pts: &[(f32, f32)]) -> f32 {
    pts.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
            (p.0 - (a.0 + t * dx)).hypot(p.1 - (a.1 + t * dy))
        })
        .fold(f32::MAX, f32::min)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(a: &str, b: &str) -> Link {
        Link::new(a, b).unwrap()
    }

    #[test]
    fn links_are_unordered_and_never_loop() {
        assert_eq!(Link::new("Wi-Fi", "Ethernet"), Link::new("Ethernet", "Wi-Fi"));
        assert_eq!(Link::new("Ethernet", "Ethernet"), None);
    }

    #[test]
    fn a_card_stays_routing_while_another_link_uses_it() {
        let before = vec![l("Ethernet", "Wi-Fi"), l("Ethernet", "VPN")];
        let after = vec![l("Ethernet", "VPN")];
        let (on, off) = changes(&before, &after);
        assert!(on.is_empty());
        assert_eq!(off, vec!["Wi-Fi".to_string()]);
        let (on, off) = changes(&[], &before);
        assert_eq!(on, vec!["Ethernet".to_string(), "VPN".to_string(), "Wi-Fi".to_string()]);
        assert!(off.is_empty());
    }

    #[test]
    fn links_follow_a_renamed_card() {
        let links = vec![l("Ethernet", "Wi-Fi"), l("Ethernet", "VPN")];
        let r = rename_card(&links, "Ethernet", "Bureau");
        assert_eq!(r, vec![l("Bureau", "Wi-Fi"), l("Bureau", "VPN")]);
    }

    #[test]
    fn interleaved_arcs_cross_nested_ones_do_not() {
        assert!(crosses((0, 2), (1, 3)));
        assert!(!crosses((0, 3), (1, 2)));
        assert!(!crosses((0, 1), (2, 3)));
        assert!(!crosses((0, 2), (2, 3)), "extrémité commune : pas de croisement");
    }

    #[test]
    fn layout_puts_crossing_arcs_on_opposite_sides() {
        let arcs = [(0, 2), (1, 3)];
        let lay = layout(&arcs);
        assert_ne!(lay[0].side, lay[1].side);
        // Toutes les paires du même côté sont sans croisement.
        let many = [(0, 2), (1, 3), (0, 3), (1, 2), (2, 4)];
        let lay = layout(&many);
        for i in 0..many.len() {
            for j in i + 1..many.len() {
                if lay[i].side == lay[j].side {
                    assert!(!crosses(many[i], many[j]), "{:?} et {:?} se croisent du même côté", many[i], many[j]);
                }
            }
        }
    }

    #[test]
    fn nested_arcs_get_increasing_depth() {
        let lay = layout(&[(0, 3), (1, 2)]);
        assert_eq!(lay[0].side, lay[1].side);
        assert_eq!((lay[0].depth, lay[1].depth), (1, 0), "l'arc extérieur passe au-dessus");
    }

    #[test]
    fn curve_hit_testing() {
        let pts = bezier((0.0, 0.0), (50.0, 0.0), (50.0, 100.0), (0.0, 100.0), 32);
        assert_eq!(pts.len(), 33);
        assert_eq!(pts[0], (0.0, 0.0));
        assert!(distance_to_polyline((37.5, 50.0), &pts) < 1.0, "sommet de la courbe");
        assert!(distance_to_polyline((100.0, 50.0), &pts) > 50.0);
    }
}
