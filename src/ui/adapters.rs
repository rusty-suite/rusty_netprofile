//! Page « Cartes réseau » : configuration actuelle de chaque carte, création d'un profil
//! depuis cette configuration et retour en DHCP.

use super::{admin_banner, info_row, list_or_dash};
use crate::app::{App, Confirm, Editor};
use crate::form::ProfileForm;
use crate::model::Adapter;
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    admin_banner(app, ui);
    if !app.adapters_loaded {
        ui_kit::banner(ui, Tone::Info, &app.lang.t("adapters.scanning"), None);
        return;
    }
    if app.adapters.is_empty() {
        ui_kit::banner(ui, Tone::Info, &app.lang.t("adapters.none"), Some(&app.lang.t("adapters.none_text")));
        return;
    }
    ui.label(Text::Body.rich(app.lang.t("adapters.intro")).color(tk::TEXT_SECONDARY));
    let list = app.adapters.clone();
    for adapter in &list {
        card(app, ui, adapter);
    }
}

fn card(app: &mut App, ui: &mut egui::Ui, a: &Adapter) {
    ui_kit::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(ui_kit::icons::rich(ui_kit::icons::ETHERNET, 18.0).color(tk::TEXT_SECONDARY));
            ui.label(Text::Heading.rich(&a.id).color(tk::TEXT_PRIMARY));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // L'icône double la couleur : jamais la couleur seule.
                let (color, icon, key) =
                    if a.up { (tk::SUCCESS, ui_kit::icons::CHECK, "adapters.up") } else { (tk::TEXT_MUTED, ui_kit::icons::OFFLINE, "adapters.down") };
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
        });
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
            });
        });
    });
}
