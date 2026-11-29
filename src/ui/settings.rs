//! Fenêtre des paramètres (rouage de l'en-tête) : réglages généraux et « À propos ».

use super::info_row;
use crate::app::{App, AUTHORS, LICENSE, REPOSITORY};
use rusty_ui::{self as ui_kit, tokens as tk, Text};

pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.show_settings {
        return;
    }
    let title = app.lang.t("settings.title");
    let info = app.app_info();
    let mut open = true;
    let mut check_updates = app.settings.common.check_updates;
    let (mut show_bluetooth, mut show_virtual) = (app.settings.show_bluetooth, app.settings.show_virtual);
    let lang = app.lang.clone();
    let (checking, mut check_now) = (app.checking_update(), false);
    ui_kit::dialog(
        ctx,
        "settings",
        ui_kit::icons::GEAR,
        &title,
        &mut open,
        |ui| {
            ui.spacing_mut().item_spacing.y = tk::SPACE_3;
            ui_kit::setting_row(ui, &lang.t("settings.check_updates"), Some(&lang.t("settings.check_updates_help")), |ui| {
                let text = lang.t(if check_updates { "settings.on" } else { "settings.off" });
                ui_kit::slider2(ui, &mut check_updates, &text);
            });
            ui_kit::setting_row(ui, &lang.t("settings.show_bluetooth"), Some(&lang.t("settings.show_bluetooth_help")), |ui| {
                let text = lang.t(if show_bluetooth { "settings.on" } else { "settings.off" });
                ui_kit::slider2(ui, &mut show_bluetooth, &text);
            });
            ui_kit::setting_row(ui, &lang.t("settings.show_virtual"), Some(&lang.t("settings.show_virtual_help")), |ui| {
                let text = lang.t(if show_virtual { "settings.on" } else { "settings.off" });
                ui_kit::slider2(ui, &mut show_virtual, &text);
            });
            ui.add_enabled_ui(!checking, |ui| {
                if ui_kit::button_icon(ui, ui_kit::icons::UPDATE, &lang.t("kit.update_check_now"), ui_kit::ButtonKind::Secondary).clicked() {
                    check_now = true;
                }
            });
            ui.separator();
            ui.label(Text::Heading.rich(lang.t("settings.about")).color(tk::TEXT_PRIMARY));
            ui.label(Text::BodyStrong.rich(&info.name).color(tk::TEXT_PRIMARY));
            ui.label(Text::Body.rich(&info.description).color(tk::TEXT_SECONDARY));
            egui::Grid::new("about_grid").num_columns(2).spacing([tk::SPACE_4, tk::SPACE_1]).show(ui, |ui| {
                info_row(ui, &lang.t("settings.version"), &info.version);
                info_row(ui, &lang.t("settings.license"), LICENSE);
                info_row(ui, &lang.t("settings.repository"), REPOSITORY);
                info_row(ui, &lang.t("settings.authors"), AUTHORS);
            });
        },
        |_| {},
    );
    if check_updates != app.settings.common.check_updates {
        app.settings.common.check_updates = check_updates;
        app.save_settings();
    }
    if (show_bluetooth, show_virtual) != (app.settings.show_bluetooth, app.settings.show_virtual) {
        app.settings.show_bluetooth = show_bluetooth;
        app.settings.show_virtual = show_virtual;
        app.save_settings();
        app.sync_traffic();
    }
    if check_now {
        app.start_update_check(true);
    }
    app.show_settings = open;
}
