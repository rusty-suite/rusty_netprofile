//! Page « Cartes réseau » : configuration actuelle de chaque carte, création d'un profil
//! depuis cette configuration et retour en DHCP.

use super::{admin_banner, info_row, list_or_dash};
use crate::app::{App, Confirm, Editor};
use crate::form::ProfileForm;
use crate::model::Adapter;
use crate::traffic::{human_rate, Monitor};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    admin_banner(app, ui);
    super::running_banner(app, ui);
    if !app.adapters_loaded {
        ui_kit::banner(ui, Tone::Info, &app.lang.t("adapters.scanning"), None);
        return;
    }
    if app.adapters.is_empty() {
        ui_kit::banner(ui, Tone::Info, &app.lang.t("adapters.none"), Some(&app.lang.t("adapters.none_text")));
        return;
    }
    ui.label(Text::Body.rich(app.lang.t("adapters.intro")).color(tk::TEXT_SECONDARY));
    let list = app.visible_adapters();
    let hidden = app.adapters.len() - list.len();
    if hidden > 0 {
        ui.label(Text::Caption.rich(app.lang.tf("adapters.hidden", &[("count", &hidden.to_string())])).color(tk::TEXT_MUTED));
    }
    for adapter in &list {
        card(app, ui, adapter);
    }
}

fn card(app: &mut App, ui: &mut egui::Ui, a: &Adapter) {
    ui_kit::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(ui_kit::icons::rich(a.kind.icon(), 18.0).color(tk::TEXT_SECONDARY));
            ui.label(Text::Heading.rich(&a.id).color(tk::TEXT_PRIMARY));
            // Le type s'écrit en toutes lettres : l'icône seule ne suffit pas à le lire.
            ui.label(Text::Caption.rich(app.lang.t(a.kind.label_key())).color(tk::TEXT_MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // L'icône double la couleur : jamais la couleur seule.
                let (color, icon, key) =
                    if a.is_connected() { (tk::SUCCESS, ui_kit::icons::CHECK, "adapters.up") } else { (tk::TEXT_MUTED, ui_kit::icons::OFFLINE, "adapters.down") };
                ui.label(Text::BodyStrong.rich(app.lang.t(key)).color(color));
                ui.label(ui_kit::icons::rich(icon, 16.0).color(color));
            });
        });
        if !a.description.is_empty() && a.description != a.id {
            ui.label(Text::Caption.rich(&a.description).color(tk::TEXT_MUTED));
        }
        ui.add_space(tk::SPACE_2);
        egui::Grid::new(("adapter", &a.id)).num_columns(2).spacing([tk::SPACE_4, tk::SPACE_1]).show(ui, |ui| {
            let l = &app.lang;
            info_row(ui, &l.t("adapters.mac"), if a.mac.is_empty() { "-" } else { &a.mac });
            info_row(ui, &l.t("adapters.ipv4"), &super::adapter_summary(l, a, false));
            info_row(ui, &l.t("adapters.ipv6"), &super::adapter_summary(l, a, true));
            info_row(ui, &l.t("adapters.gateway"), &list_or_dash(&a.gateways));
            info_row(ui, &l.t("adapters.dns"), &list_or_dash(&a.dns));
            traffic_row(ui, l, &app.traffic, a);
        });
        // Adresse de secours 169.254.x.x : le DHCP n'a pas répondu (souvent après un passage
        // en DHCP ou une reconnexion Wi-Fi) ; un nouveau bail règle le plus souvent le cas.
        let apipa = a.dhcp4 != Some(false) && a.ipv4.iter().any(|x| crate::backend::state::is_apipa(&x.ip));
        if apipa {
            ui.add_space(tk::SPACE_2);
            ui_kit::banner(ui, Tone::Warning, &app.lang.t("adapters.apipa"), Some(&app.lang.t("adapters.apipa_text")));
        }
        if a.kind.is_bluetooth() && !cfg!(windows) {
            ui.label(Text::Caption.rich(app.lang.t("adapters.bluetooth_note")).color(tk::TEXT_MUTED));
        }
        ui.add_space(tk::SPACE_3);
        let can_act = app.elevated && !app.applying();
        ui.horizontal(|ui| {
            if ui_kit::button_icon(ui, ui_kit::icons::COPY, &app.lang.t("adapters.create_profile"), ButtonKind::Secondary).clicked() {
                let name = app.lang.tf("adapters.profile_name", &[("adapter", &a.id)]);
                let form = ProfileForm::from_profile(&a.to_profile(name));
                app.editor = Some(Editor { id: None, form, errors: vec![], open: true });
            }
            ui.add_enabled_ui(can_act, |ui| {
                let r = ui_kit::button_icon(ui, ui_kit::icons::ROLLBACK, &app.lang.t("adapters.reset_dhcp"), ButtonKind::Secondary);
                if r.on_hover_text(app.lang.t("adapters.reset_dhcp_tip")).clicked() {
                    app.confirm = Some(Confirm::ResetDhcp { adapter: a.clone() });
                }
                // Nouveau bail : seulement si la carte est en DHCP (sinon il n'y a rien à renouveler).
                if a.dhcp4 != Some(false) {
                    let kind = if apipa { ButtonKind::Primary } else { ButtonKind::Secondary };
                    let r = ui_kit::button_icon(ui, ui_kit::icons::REFRESH, &app.lang.t("adapters.renew"), kind);
                    if r.on_hover_text(app.lang.t("adapters.renew_tip")).clicked() {
                        app.confirm = Some(Confirm::Renew { adapter: a.clone() });
                    }
                }
            });
            ui.add_enabled_ui(can_act, |ui| {
                let r = ui_kit::button_icon(ui, ui_kit::icons::phosphor::POWER, &app.lang.t("adapters.restart"), ButtonKind::Secondary);
                if r.on_hover_text(app.lang.t("adapters.restart_tip")).clicked() {
                    app.confirm = Some(Confirm::Restart { adapter: a.clone() });
                }
            });
            if ui_kit::button_icon(ui, ui_kit::icons::phosphor::INFO, &app.lang.t("adapters.details"), ButtonKind::Quiet).clicked() {
                app.open_details(a);
            }
        });
    });
}

/// Ligne « Trafic » : débits reçu / émis et mini-courbe. Rien tant que la carte est
/// déconnectée ou qu'aucune mesure n'est encore disponible.
fn traffic_row(ui: &mut egui::Ui, lang: &crate::lang::Lang, monitor: &Monitor, a: &Adapter) {
    ui.label(Text::Label.rich(lang.t("adapters.traffic")).color(tk::TEXT_SECONDARY));
    let series = if a.is_connected() { monitor.with(&a.id, Clone::clone) } else { None };
    match series.filter(|s| !s.rx.is_empty()) {
        Some(s) => {
            ui.horizontal(|ui| {
                let arrows = ui_kit::icons::phosphor::ARROW_DOWN;
                ui.label(ui_kit::icons::rich(arrows, 14.0).color(tk::ACCENT_TEAL_TEXT)).on_hover_text(lang.t("adapters.traffic_rx"));
                ui.label(Text::Body.rich(human_rate(s.rx_now())).color(tk::TEXT_PRIMARY));
                ui.label(ui_kit::icons::rich(ui_kit::icons::phosphor::ARROW_UP, 14.0).color(tk::ACCENT_RUST)).on_hover_text(lang.t("adapters.traffic_tx"));
                ui.label(Text::Body.rich(human_rate(s.tx_now())).color(tk::TEXT_PRIMARY));
                super::sparkline::show(ui, &s);
            });
        }
        None => {
            ui.label(Text::Body.rich("-").color(tk::TEXT_MUTED));
        }
    }
    ui.end_row();
}
