//! Renommer une carte : un nom propre au programme (aucun changement dans le système), ou
//! aussi dans le système sur demande (nom de la connexion sous Windows, connexion
//! NetworkManager sous Linux ; droits administrateur).
//!
//! Le type de la carte (Ethernet, Wi-Fi, virtuelle…) ne dépend pas de son nom quand le
//! système dit si c'est un matériel réel (`kind::classify`) : renommer ne le change pas.

use crate::app::{App, Confirm};
use crate::model::Adapter;
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, TextField};

/// Longueur maximale d'un nom (au-delà, illisible dans l'interface comme dans le système).
pub const MAX_NAME: usize = 64;

pub struct Rename {
    pub adapter: Adapter,
    pub name: String,
    /// Renommer aussi dans le système.
    pub system: bool,
    error: Option<String>,
}

impl Rename {
    pub fn new(a: &Adapter, current: &str) -> Rename {
        Rename { adapter: a.clone(), name: current.to_owned(), system: false, error: None }
    }
}

/// Nom accepté : non vide, sans caractère de contrôle, `MAX_NAME` caractères au plus.
/// Renvoie la clé de langue de l'erreur.
pub fn check(name: &str) -> Result<String, &'static str> {
    let n = name.trim();
    if n.is_empty() {
        Err("rename.empty")
    } else if n.chars().any(char::is_control) {
        Err("rename.invalid")
    } else if n.chars().count() > MAX_NAME {
        Err("rename.too_long")
    } else {
        Ok(n.to_owned())
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut r) = app.rename.take() else { return };
    let lang = app.lang.clone();
    let elevated = app.elevated;
    let (mut open, mut save, mut clear, mut cancel) = (true, false, false, false);
    ui_kit::dialog(
        ctx,
        "rename_adapter",
        ui_kit::icons::phosphor::PENCIL_SIMPLE,
        &lang.tf("rename.title", &[("adapter", &r.adapter.id)]),
        &mut open,
        |ui| {
            ui.set_min_width(420.0);
            ui.spacing_mut().item_spacing.y = tk::SPACE_3;
            TextField { label: Some(&lang.t("rename.name")), error: r.error.as_deref(), ..Default::default() }.show(ui, &mut r.name);
            ui.add_enabled_ui(elevated, |ui| {
                ui.checkbox(&mut r.system, Text::Label.rich(lang.t(if cfg!(windows) { "rename.system" } else { "rename.system_linux" })));
            });
            let note = if r.system { lang.t("rename.system_note") } else { lang.t("rename.local_note") };
            ui.label(Text::Caption.rich(note).color(tk::TEXT_MUTED));
            if !elevated {
                ui.label(Text::Caption.rich(lang.t("rename.admin_needed")).color(tk::WARNING));
            }
        },
        |ui| {
            if ui_kit::button(ui, &lang.t("rename.save"), ButtonKind::Primary).clicked() {
                save = true;
            }
            if app.settings.aliases.contains_key(&r.adapter.id) && ui_kit::button(ui, &lang.t("rename.clear"), ButtonKind::Secondary).clicked() {
                clear = true;
            }
            if ui_kit::button(ui, &lang.t("editor.cancel"), ButtonKind::Quiet).clicked() {
                cancel = true;
            }
        },
    );
    if clear {
        app.settings.aliases.remove(&r.adapter.id);
        app.save_settings();
        return;
    }
    if save {
        match check(&r.name) {
            Err(key) => r.error = Some(lang.t(key)),
            Ok(name) if r.system && elevated => {
                app.confirm = Some(Confirm::Rename { adapter: r.adapter.clone(), name });
                return;
            }
            Ok(name) => {
                // Nom propre au programme ; son propre nom retire l'alias.
                if name == r.adapter.id {
                    app.settings.aliases.remove(&r.adapter.id);
                } else {
                    app.settings.aliases.insert(r.adapter.id.clone(), name);
                }
                app.save_settings();
                return;
            }
        }
    }
    if open && !cancel {
        app.rename = Some(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_checked() {
        assert_eq!(check("  Bureau  "), Ok("Bureau".into()));
        assert_eq!(check("   "), Err("rename.empty"));
        assert_eq!(check("a\nb"), Err("rename.invalid"));
        assert_eq!(check(&"x".repeat(65)), Err("rename.too_long"));
    }
}
