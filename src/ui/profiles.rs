//! Page « Profils » : liste des profils enregistrés et actions (appliquer, modifier,
//! dupliquer, supprimer).

use super::{admin_banner, config_summary, info_row};
use crate::adapters::find_for_profile;
use crate::app::{App, Confirm, Editor};
use crate::form::ProfileForm;
use crate::model::Profile;
use crate::store::Stored;
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    admin_banner(app, ui);
    super::running_banner(app, ui);
    ui.horizontal(|ui| {
        ui.label(Text::Body.rich(app.lang.t("profiles.intro")).color(tk::TEXT_SECONDARY));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui_kit::button_icon(ui, ui_kit::icons::LOG, &app.lang.t("profiles.new"), ButtonKind::Primary).clicked() {
                let profile = Profile { name: app.lang.t("profiles.new_name"), ..Profile::default() };
                let mut form = ProfileForm::from_profile(&profile);
                // Carte proposée par défaut : la première, pour éviter un champ vide.
                if let Some(a) = app.adapters.first() {
                    form.adapter = a.id.clone();
                    form.adapter_mac = a.mac.clone();
                }
                app.editor = Some(Editor { id: None, form, errors: vec![], open: true });
            }
        });
    });
    if app.profiles.is_empty() {
        ui_kit::banner(ui, Tone::Info, &app.lang.t("profiles.empty"), Some(&app.lang.t("profiles.empty_text")));
        return;
    }
    let list = app.profiles.clone();
    for s in &list {
        card(app, ui, s);
    }
}

fn card(app: &mut App, ui: &mut egui::Ui, s: &Stored) {
    let p = &s.profile;
    let adapter = find_for_profile(&app.adapters, &p.adapter, &p.adapter_mac).cloned();
    ui_kit::card(ui, |ui| {
        ui.label(Text::Heading.rich(&p.name).color(tk::TEXT_PRIMARY));
        egui::Grid::new(("profile", &s.id)).num_columns(2).spacing([tk::SPACE_4, tk::SPACE_1]).show(ui, |ui| {
            let l = &app.lang;
            let adapter_text = match &adapter {
                Some(a) if a.id != p.adapter => l.tf("profiles.adapter_renamed", &[("name", &p.adapter), ("current", &a.id)]),
                Some(_) => p.adapter.clone(),
                None => l.tf("profiles.adapter_missing", &[("name", &p.adapter)]),
            };
            info_row(ui, &l.t("profiles.adapter"), &adapter_text);
            info_row(ui, &l.t("adapters.ipv4"), &config_summary(l, &p.ipv4, false));
            info_row(ui, &l.t("adapters.ipv6"), &config_summary(l, &p.ipv6, true));
        });
        ui.add_space(tk::SPACE_3);
        ui.horizontal_wrapped(|ui| {
            // Appliquer : admin requis, carte présente, aucune application déjà en cours.
            let can_apply = app.elevated && adapter.is_some() && !app.applying();
            ui.add_enabled_ui(can_apply, |ui| {
                if ui_kit::button_icon(ui, ui_kit::icons::CHECK, &app.lang.t("profiles.apply"), ButtonKind::Primary).clicked() {
                    if let Some(a) = &adapter {
                        app.confirm = Some(Confirm::Apply { adapter: a.clone(), profile: p.clone() });
                    }
                }
            });
            if ui_kit::button_icon(ui, ui_kit::icons::FILE, &app.lang.t("profiles.edit"), ButtonKind::Secondary).clicked() {
                app.editor = Some(Editor { id: Some(s.id.clone()), form: ProfileForm::from_profile(p), errors: vec![], open: true });
            }
            if ui_kit::button_icon(ui, ui_kit::icons::COPY, &app.lang.t("profiles.duplicate"), ButtonKind::Secondary).clicked() {
                let name = app.lang.tf("profiles.copy_name", &[("name", &p.name)]);
                match app.store.duplicate(&s.id, name) {
                    Ok(_) => app.reload_profiles(),
                    Err(e) => {
                        app.toasts.push(Tone::Error, app.lang.t("profiles.save_failed"), e);
                    }
                }
            }
            if ui_kit::button_icon(ui, ui_kit::icons::TRASH, &app.lang.t("profiles.delete"), ButtonKind::Destructive).clicked() {
                app.confirm = Some(Confirm::Delete { id: s.id.clone(), name: p.name.clone() });
            }
        });
    });
}
