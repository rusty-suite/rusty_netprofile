//! Fenêtre « Détails » d'une carte : tout ce qu'on cherche d'habitude avec
//! `ipconfig /all` ou `nmcli device show` (adresses, passerelles, DNS, bail DHCP, serveur
//! DHCP, vitesse du lien, MTU, suffixe DNS), en lecture seule.

use super::{adapter_summary, info_row, list_or_dash, mode_text};
use crate::app::App;
use crate::lang::Lang;
use crate::model::Mode;
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text};

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(view) = app.details.as_ref() else { return };
    let lang = app.lang.clone();
    let a = view.adapter.clone();
    let data = view.data.clone();
    let mut open = true;
    let mut close = false;
    ui_kit::dialog(
        ctx,
        "adapter_details",
        ui_kit::icons::phosphor::INFO,
        &lang.tf("details.title", &[("adapter", &a.id)]),
        &mut open,
        |ui| {
            ui.set_min_width(460.0);
            egui::Grid::new("details_grid").num_columns(2).spacing([tk::SPACE_4, tk::SPACE_2]).show(ui, |ui| {
                info_row(ui, &lang.t("details.description"), if a.description.is_empty() { "-" } else { &a.description });
                info_row(ui, &lang.t("adapters.mac"), if a.mac.is_empty() { "-" } else { &a.mac });
                info_row(ui, &lang.t("details.state"), &lang.t(if a.is_connected() { "adapters.up" } else { "adapters.down" }));
                info_row(ui, &lang.t("adapters.ipv4"), &adapter_summary(&lang, &a, false));
                if let Some(v4) = a.ipv4.first() {
                    info_row(ui, &lang.t("adapters.ip_class"), &super::ip_class_text(&lang, &v4.ip));
                }
                let v6: Vec<String> = a.ipv6.iter().map(|x| format!("{}/{}", x.ip, x.prefix)).collect();
                info_row(ui, &lang.t("adapters.ipv6"), &format!("{} · {}", mode_text(&lang, a.dhcp6.map(|d| if d { Mode::Dhcp } else { Mode::Static }), true), list_or_dash(v6)));
                info_row(ui, &lang.t("adapters.gateway"), &list_or_dash(&a.gateways));
                info_row(ui, &lang.t("adapters.dns"), &list_or_dash(&a.dns));
                if let Some(d) = &data {
                    info_row(ui, &lang.t("details.dhcp_server"), d.dhcp_server.as_deref().unwrap_or("-"));
                    info_row(ui, &lang.t("details.lease_obtained"), &d.lease_age.map(|s| lang.tf("details.ago", &[("time", &duration(&lang, s))])).unwrap_or_else(|| "-".into()));
                    let left = match d.lease_left {
                        Some(s) if s > 0 => lang.tf("details.in", &[("time", &duration(&lang, s as u64))]),
                        Some(_) => lang.t("details.expired"),
                        None => "-".into(),
                    };
                    info_row(ui, &lang.t("details.lease_expires"), &left);
                    info_row(ui, &lang.t("details.speed"), &d.speed.map(speed).unwrap_or_else(|| "-".into()));
                    info_row(ui, &lang.t("details.mtu"), &d.mtu.map(|m| m.to_string()).unwrap_or_else(|| "-".into()));
                    info_row(ui, &lang.t("details.dns_suffix"), d.dns_suffix.as_deref().unwrap_or("-"));
                }
            });
            if data.is_none() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(Text::Caption.rich(lang.t("details.reading")).color(tk::TEXT_MUTED));
                });
            }
        },
        |ui| {
            if ui_kit::button(ui, &lang.t("details.close"), ButtonKind::Secondary).clicked() {
                close = true;
            }
        },
    );
    if !open || close {
        app.details = None;
    }
}

/// Durée lisible : « 2 j 3 h », « 5 h 12 min », « 40 s ».
fn duration(lang: &Lang, secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs / 3_600 % 24, secs / 60 % 60);
    let (dl, hl, ml, sl) = (lang.t("details.unit_d"), lang.t("details.unit_h"), lang.t("details.unit_min"), lang.t("details.unit_s"));
    if d > 0 {
        format!("{d} {dl} {h} {hl}")
    } else if h > 0 {
        format!("{h} {hl} {m} {ml}")
    } else if m > 0 {
        format!("{m} {ml}")
    } else {
        format!("{secs} {sl}")
    }
}

/// Vitesse du lien : « 1 Gbit/s », « 866,7 Mbit/s ».
fn speed(bps: u64) -> String {
    if bps >= 1_000_000_000 && bps.is_multiple_of(1_000_000_000) {
        format!("{} Gbit/s", bps / 1_000_000_000)
    } else if bps >= 1_000_000_000 {
        format!("{:.1} Gbit/s", bps as f64 / 1e9)
    } else if bps.is_multiple_of(1_000_000) {
        format!("{} Mbit/s", bps / 1_000_000)
    } else {
        format!("{:.1} Mbit/s", bps as f64 / 1e6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_speed_is_readable() {
        assert_eq!(speed(1_000_000_000), "1 Gbit/s");
        assert_eq!(speed(2_500_000_000), "2.5 Gbit/s");
        assert_eq!(speed(100_000_000), "100 Mbit/s");
        assert_eq!(speed(866_700_000), "866.7 Mbit/s");
    }
}
