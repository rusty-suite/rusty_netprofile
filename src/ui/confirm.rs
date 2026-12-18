//! Fenêtre de confirmation : résume ce qui va changer avant toute modification du
//! système. Aucune commande n'est lancée sans un clic explicite sur « Appliquer ».

use super::{adapter_summary, config_summary, info_row};
use crate::app::{App, Confirm};
use crate::model::Profile;
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text};

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(confirm) = app.confirm.clone() else { return };
    let lang = app.lang.clone();
    let (title, icon) = match &confirm {
        Confirm::Apply { .. } => (lang.t("confirm.apply_title"), ui_kit::icons::CHECK),
        Confirm::ResetDhcp { .. } => (lang.t("confirm.reset_title"), ui_kit::icons::ROLLBACK),
        Confirm::Renew { .. } => (lang.t("confirm.renew_title"), ui_kit::icons::REFRESH),
        Confirm::Restart { .. } => (lang.t("confirm.restart_title"), ui_kit::icons::phosphor::POWER),
        Confirm::Routes { .. } => (lang.t("confirm.routes_title"), ui_kit::icons::phosphor::TREE_STRUCTURE),
        Confirm::Rename { .. } => (lang.t("confirm.rename_title"), ui_kit::icons::phosphor::PENCIL_SIMPLE),
        Confirm::Delete { .. } => (lang.t("confirm.delete_title"), ui_kit::icons::TRASH),
    };
    // Étapes calculées une fois par image pour la section « détails techniques ».
    let commands = app.preview(&confirm);
    let backend = app.backend.name();
    let (mut open, mut accepted, mut cancel) = (true, false, false);
    ui_kit::dialog(
        ctx,
        "confirm",
        icon,
        &title,
        &mut open,
        |ui| {
            ui.spacing_mut().item_spacing.y = tk::SPACE_3;
            match &confirm {
                Confirm::Apply { adapter, profile } => {
                    ui.label(Text::Body.rich(lang.tf("confirm.apply_text", &[("profile", &profile.name), ("adapter", &adapter.id)])).color(tk::TEXT_PRIMARY));
                    changes(ui, &lang, adapter, profile);
                }
                Confirm::ResetDhcp { adapter } => {
                    ui.label(Text::Body.rich(lang.tf("confirm.reset_text", &[("adapter", &adapter.id)])).color(tk::TEXT_PRIMARY));
                    changes(ui, &lang, adapter, &Profile::default());
                }
                Confirm::Renew { adapter } => {
                    ui.label(Text::Body.rich(lang.tf("confirm.renew_text", &[("adapter", &adapter.id)])).color(tk::TEXT_PRIMARY));
                }
                Confirm::Restart { adapter } => {
                    ui.label(Text::Body.rich(lang.tf("confirm.restart_text", &[("adapter", &adapter.id)])).color(tk::TEXT_PRIMARY));
                }
                Confirm::Rename { adapter, name } => {
                    ui.label(Text::Body.rich(lang.tf("confirm.rename_text", &[("adapter", &adapter.id), ("name", name)])).color(tk::TEXT_PRIMARY));
                }
                Confirm::Routes { enable, disable, .. } => {
                    let names = |v: &[crate::model::Adapter]| v.iter().map(|a| a.id.clone()).collect::<Vec<_>>().join(", ");
                    if !enable.is_empty() {
                        ui.label(Text::Body.rich(lang.tf("confirm.routes_enable", &[("adapters", &names(enable))])).color(tk::TEXT_PRIMARY));
                    }
                    if !disable.is_empty() {
                        ui.label(Text::Body.rich(lang.tf("confirm.routes_disable", &[("adapters", &names(disable))])).color(tk::TEXT_PRIMARY));
                    }
                    ui.label(Text::Caption.rich(lang.t("confirm.routes_note")).color(tk::TEXT_MUTED));
                }
                Confirm::Delete { name, .. } => {
                    ui.label(Text::Body.rich(lang.tf("confirm.delete_text", &[("profile", name)])).color(tk::TEXT_PRIMARY));
                }
            }
            if !matches!(confirm, Confirm::Delete { .. }) {
                ui.label(Text::Caption.rich(lang.t("confirm.warning")).color(tk::WARNING));
                egui::CollapsingHeader::new(Text::Caption.rich(format!("{} ({backend})", lang.t("confirm.details"))).color(tk::TEXT_SECONDARY)).show(ui, |ui| {
                    for c in &commands {
                        ui.label(Text::Mono.rich(c.line()).color(tk::TEXT_MUTED));
                    }
                });
            }
        },
        |ui| {
            let (label, kind) = match &confirm {
                Confirm::Delete { .. } => (lang.t("profiles.delete"), ButtonKind::Destructive),
                _ => (lang.t("confirm.apply"), ButtonKind::Primary),
            };
            if ui_kit::button(ui, &label, kind).clicked() {
                accepted = true;
            }
            if ui_kit::button(ui, &lang.t("editor.cancel"), ButtonKind::Secondary).clicked() {
                cancel = true;
            }
        },
    );
    open &= !cancel;
    if accepted {
        app.confirm = None;
        app.run_confirmed(confirm);
    } else if !open {
        app.confirm = None;
    }
}

/// Tableau « avant → après » pour IPv4 et IPv6.
fn changes(ui: &mut egui::Ui, lang: &crate::lang::Lang, adapter: &crate::model::Adapter, profile: &Profile) {
    egui::Grid::new("confirm_changes").num_columns(2).spacing([tk::SPACE_4, tk::SPACE_2]).show(ui, |ui| {
        for v6 in [false, true] {
            let cfg = if v6 { &profile.ipv6 } else { &profile.ipv4 };
            let label = lang.t(if v6 { "adapters.ipv6" } else { "adapters.ipv4" });
            info_row(ui, &label, &lang.tf("confirm.before", &[("value", &adapter_summary(lang, adapter, v6))]));
            info_row(ui, "", &lang.tf("confirm.after", &[("value", &config_summary(lang, cfg, v6))]));
        }
    });
}
