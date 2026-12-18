//! Écrans de Rusty NetProfile et éléments partagés (bandeau administrateur, résumés de
//! configuration, lignes d'information).

pub mod adapters;
pub mod confirm;
pub mod details;
pub mod editor;
pub mod kind_icon;
pub mod profiles;
pub mod rename;
pub mod routes;
pub mod settings;
pub mod sparkline;
pub mod traffic_view;

use crate::app::App;
use crate::lang::Lang;
use crate::model::{Adapter, IpConfig, Mode};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};

/// Bandeau d'avertissement « droits administrateur » avec le bouton de relance. Même
/// approche que Rusty Smart : le programme démarre sans droits et propose de se relancer
/// avec, seulement quand c'est nécessaire (appliquer une configuration).
pub fn admin_banner(app: &mut App, ui: &mut egui::Ui) {
    if app.elevated {
        return;
    }
    ui_kit::banner(ui, Tone::Warning, &app.lang.t("admin.title"), Some(&app.lang.t("admin.text")));
    if ui_kit::button_icon(ui, ui_kit::icons::SHIELD, &app.lang.t("admin.relaunch"), ButtonKind::Primary).clicked() {
        let ctx = ui.ctx().clone();
        app.relaunch_elevated(&ctx);
    }
}

/// Bandeau « opération en cours » pendant l'application d'un profil ; le résultat final
/// est annoncé par une notification et par le statut du logo d'en-tête.
pub fn running_banner(app: &App, ui: &mut egui::Ui) {
    if app.applying() {
        ui_kit::banner(ui, Tone::Info, &app.lang.t("apply.running"), None);
    }
}

/// « C · adresse privée » : classe de l'adresse IPv4 et son usage.
pub fn ip_class_text(lang: &Lang, ip: &std::net::Ipv4Addr) -> String {
    format!("{} · {}", crate::ipclass::Class::of(ip).letter(), lang.t(crate::ipclass::usage_key(ip)))
}

/// Ligne « libellé : valeur » d'une grille d'informations.
pub fn info_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.label(Text::Label.rich(label).color(tk::TEXT_SECONDARY));
    ui.label(Text::Body.rich(value).color(tk::TEXT_PRIMARY));
    ui.end_row();
}

/// Texte d'un mode : « DHCP » / « Statique » (IPv4), « Automatique » / « Statique » (IPv6).
pub fn mode_text(lang: &Lang, mode: Option<Mode>, v6: bool) -> String {
    match (mode, v6) {
        (Some(Mode::Dhcp), false) => lang.t("mode.dhcp"),
        (Some(Mode::Dhcp), true) => lang.t("mode.auto"),
        (Some(Mode::Static), _) => lang.t("mode.static"),
        (None, _) => lang.t("mode.unknown"),
    }
}

/// Liste d'éléments séparés par des virgules, ou un tiret si elle est vide.
pub fn list_or_dash<T: ToString>(items: impl IntoIterator<Item = T>) -> String {
    let v: Vec<String> = items.into_iter().map(|i| i.to_string()).collect();
    if v.is_empty() { "-".into() } else { v.join(", ") }
}

/// Résumé d'une configuration de profil, sur une ligne.
pub fn config_summary(lang: &Lang, c: &IpConfig, v6: bool) -> String {
    if c.mode == Mode::Dhcp {
        return mode_text(lang, Some(Mode::Dhcp), v6);
    }
    let mut parts = vec![format!("{}/{}", c.address, c.prefix)];
    if !c.gateway.is_empty() {
        parts.push(format!("{} {}", lang.t("summary.gateway"), c.gateway));
    }
    parts.push(if c.dns.is_empty() { lang.t("summary.dns_auto") } else { format!("{} {}", lang.t("summary.dns"), c.dns.join(", ")) });
    parts.join(" · ")
}

/// Résumé de la configuration actuelle d'une carte (une famille).
pub fn adapter_summary(lang: &Lang, a: &Adapter, v6: bool) -> String {
    let (dhcp, addrs): (Option<bool>, Vec<String>) = if v6 {
        (a.dhcp6, a.global_v6().map(|x| format!("{}/{}", x.ip, x.prefix)).collect())
    } else {
        (a.dhcp4, a.ipv4.iter().map(|x| format!("{}/{}", x.ip, x.prefix)).collect())
    };
    let mode = mode_text(lang, dhcp.map(|d| if d { Mode::Dhcp } else { Mode::Static }), v6);
    format!("{mode} · {}", list_or_dash(addrs))
}
