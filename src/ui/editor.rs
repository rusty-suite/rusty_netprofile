//! Fenêtre d'édition d'un profil (création, modification). Les erreurs de validation
//! s'affichent sous chaque champ après une tentative d'enregistrement ; l'avertissement
//! « passerelle hors du réseau » est affiché en direct et ne bloque pas.

use crate::app::App;
use crate::form::{Field, IpForm, Issue, Kind};
use crate::lang::Lang;
use crate::model::{Adapter, Mode};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, TextField, Tone};

pub fn show(app: &mut App, ctx: &egui::Context) {
    // L'éditeur est sorti de l'état le temps du dessin : le corps de la fenêtre peut ainsi
    // lire les cartes et la langue pendant qu'il modifie le formulaire.
    let Some(mut ed) = app.editor.take() else { return };
    let warnings: Vec<Issue> = ed.form.build().map(|b| b.warnings).unwrap_or_default();
    let title = app.lang.t(if ed.id.is_some() { "editor.title_edit" } else { "editor.title_new" });
    let (mut save, mut cancel, mut open) = (false, false, ed.open);
    {
        let (lang, adapters) = (&app.lang, &app.adapters);
        let (form, errors) = (&mut ed.form, &ed.errors);
        ui_kit::dialog(
            ctx,
            "profile_editor",
            ui_kit::icons::LOG,
            &title,
            &mut open,
            |ui| {
                egui::ScrollArea::vertical().max_height(440.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = tk::SPACE_3;
                    let err = |f: Field| errors.iter().find(|i| i.field == f).map(|i| lang.t(i.kind.key()));
                    let name_err = err(Field::Name);
                    TextField { label: Some(&lang.t("editor.name")), error: name_err.as_deref(), ..Default::default() }.show(ui, &mut form.name);
                    adapter_select(ui, lang, adapters, form, err(Field::Adapter).as_deref());
                    ui.separator();
                    ip_section(ui, lang, &mut form.ipv4, false, &err, &warnings);
                    ui.separator();
                    ip_section(ui, lang, &mut form.ipv6, true, &err, &warnings);
                });
            },
            |ui| {
                if ui_kit::button(ui, &lang.t("editor.save"), ButtonKind::Primary).clicked() {
                    save = true;
                }
                if ui_kit::button(ui, &lang.t("editor.cancel"), ButtonKind::Secondary).clicked() {
                    cancel = true;
                }
            },
        );
        open &= !cancel;
    }
    if save {
        match ed.form.build() {
            Err(errors) => ed.errors = errors,
            Ok(built) => {
                match app.store.save(ed.id.as_deref(), &built.profile) {
                    Ok(_) => {
                        app.reload_profiles();
                        open = false;
                    }
                    Err(e) => {
                        app.toasts.push(Tone::Error, app.lang.t("profiles.save_failed"), e);
                    }
                }
            }
        }
    }
    if open {
        ed.open = true;
        app.editor = Some(ed);
    }
}

/// Liste des cartes présentes ; la carte du profil est conservée même si elle est absente
/// (profil créé sur une autre machine), pour ne pas la perdre à l'enregistrement.
fn adapter_select(ui: &mut egui::Ui, lang: &Lang, adapters: &[Adapter], form: &mut crate::form::ProfileForm, error: Option<&str>) {
    let mut ids: Vec<String> = adapters.iter().map(|a| a.id.clone()).collect();
    if !form.adapter.is_empty() && !ids.contains(&form.adapter) {
        ids.push(form.adapter.clone());
    }
    let mut idx = ids.iter().position(|i| *i == form.adapter).unwrap_or(0);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = tk::SPACE_1;
        ui.label(Text::Label.rich(lang.t("editor.adapter")).color(tk::TEXT_SECONDARY));
        if ids.is_empty() {
            ui.label(Text::Caption.rich(lang.t("adapters.none")).color(tk::TEXT_MUTED));
        } else if ui_kit::select(ui, "editor_adapter", &mut idx, &ids) {
            form.adapter = ids[idx].clone();
            // La MAC suit la carte choisie ; vide si la carte n'est pas présente.
            form.adapter_mac = adapters.iter().find(|a| a.id == form.adapter).map(|a| a.mac.clone()).unwrap_or_default();
        }
        if let Some(e) = error {
            ui.label(Text::Caption.rich(e).color(tk::DANGER_TEXT));
        }
    });
}

/// Section IPv4 ou IPv6 : mode, puis adresse / préfixe / passerelle / DNS en statique.
fn ip_section(ui: &mut egui::Ui, lang: &Lang, f: &mut IpForm, v6: bool, err: &dyn Fn(Field) -> Option<String>, warnings: &[Issue]) {
    let (fa, fp, fg, fd) = if v6 {
        (Field::V6Address, Field::V6Prefix, Field::V6Gateway, Field::V6Dns)
    } else {
        (Field::V4Address, Field::V4Prefix, Field::V4Gateway, Field::V4Dns)
    };
    ui.label(Text::Heading.rich(lang.t(if v6 { "editor.ipv6" } else { "editor.ipv4" })).color(tk::TEXT_PRIMARY));
    let labels = [super::mode_text(lang, Some(Mode::Dhcp), v6), super::mode_text(lang, Some(Mode::Static), v6)];
    let mut idx = usize::from(f.mode == Mode::Static);
    if ui_kit::select(ui, if v6 { "mode_v6" } else { "mode_v4" }, &mut idx, &labels) {
        f.mode = if idx == 1 { Mode::Static } else { Mode::Dhcp };
    }
    if f.mode == Mode::Dhcp {
        ui.label(Text::Caption.rich(lang.t(if v6 { "editor.auto_help_v6" } else { "editor.auto_help_v4" })).color(tk::TEXT_MUTED));
        return;
    }
    ui.horizontal_top(|ui| {
        let total = ui.available_width();
        let prefix_w = 150.0;
        let (ea, ep) = (err(fa), err(fp));
        ui.allocate_ui(egui::vec2(total - prefix_w - tk::SPACE_2, 0.0), |ui| {
            TextField { label: Some(&lang.t("editor.address")), error: ea.as_deref(), mono: true, width: Some(total - prefix_w - tk::SPACE_2), ..Default::default() }
                .show(ui, &mut f.address);
        });
        let help = lang.t(if v6 { "editor.prefix_help_v6" } else { "editor.prefix_help_v4" });
        ui.allocate_ui(egui::vec2(prefix_w, 0.0), |ui| {
            TextField { label: Some(&lang.t("editor.prefix")), error: ep.as_deref(), help: Some(&help), mono: true, width: Some(prefix_w), ..Default::default() }
                .show(ui, &mut f.prefix);
        });
    });
    let eg = err(fg);
    TextField { label: Some(&lang.t("editor.gateway")), error: eg.as_deref(), mono: true, ..Default::default() }.show(ui, &mut f.gateway);
    if warnings.iter().any(|w| w.field == fg && w.kind == Kind::GatewayOutside) {
        ui.label(Text::Caption.rich(lang.t(Kind::GatewayOutside.key())).color(tk::WARNING));
    }
    let ed = err(fd);
    let help = lang.t("editor.dns_help");
    TextField { label: Some(&lang.t("editor.dns")), error: ed.as_deref(), help: Some(&help), mono: true, ..Default::default() }.show(ui, &mut f.dns);
}
