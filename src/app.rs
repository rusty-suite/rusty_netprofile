//! État de Rusty NetProfile, tâches de fond (lecture des cartes, application d'un profil)
//! et châssis de la charte (menu latéral, barre d'outils, barre d'état, fenêtres communes).

use crate::adapters;
use crate::backend::{self, NetBackend};
use crate::form::{Issue, ProfileForm};
use crate::lang::{self, Lang};
use crate::model::{Adapter, Profile};
use crate::store::{Store, Stored};
use crate::traffic::{Monitor, Target};
use rusty_core::settings::CommonSettings;
use rusty_core::update::{self, Release, UpdateStatus};
use rusty_ui::rusty_logo::{Logo, LogoAnim};
use rusty_ui::{self as ui_kit, Tone};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Identifiant (dossier portable, journal, dépôt, mises à jour).
pub const APP_ID: &str = "rusty_netprofile";
pub const APP_NAME: &str = "Rusty NetProfile";
pub const LICENSE: &str = env!("CARGO_PKG_LICENSE");
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
pub const AUTHORS: &str = env!("CARGO_PKG_AUTHORS");

/// Agent HTTP générique (jamais d'information personnelle).
pub fn user_agent() -> String {
    format!("{APP_ID}/{VERSION}")
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub common: CommonSettings,
    /// Afficher les cartes Bluetooth (PAN) : masquées par défaut, elles encombrent la liste.
    #[serde(default)]
    pub show_bluetooth: bool,
    /// Afficher les cartes virtuelles et VPN : affichées par défaut (comportement historique).
    #[serde(default = "default_true")]
    pub show_virtual: bool,
    /// Liens de routage voulus entre cartes (page « Routes »).
    #[serde(default)]
    pub route_links: Vec<crate::routes::Link>,
    /// Vue choisie de la page « Routes ».
    #[serde(default)]
    pub route_view: RouteView,
    /// Noms donnés aux cartes dans le programme seulement (identifiant de la carte → nom).
    #[serde(default)]
    pub aliases: std::collections::BTreeMap<String, String>,
}

/// Vue de la page « Routes ».
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RouteView {
    /// Cartes en colonne, liens en arcs à gauche et à droite.
    #[default]
    Column,
    /// Schéma en cercle, liens traversant le cercle.
    Circle,
}

impl RouteView {
    pub fn key(self) -> &'static str {
        match self {
            RouteView::Column => "routes.view_column",
            RouteView::Circle => "routes.view_circle",
        }
    }
}

fn default_true() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self { common: CommonSettings::default(), show_bluetooth: false, show_virtual: true, route_links: vec![], route_view: RouteView::Column, aliases: Default::default() }
    }
}

impl Settings {
    /// La carte doit-elle apparaître dans la liste selon les réglages ?
    pub fn shows(&self, a: &Adapter) -> bool {
        (self.show_bluetooth || !a.kind.is_bluetooth()) && (self.show_virtual || !a.kind.is_virtual_like())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Adapters,
    Profiles,
    /// Routage entre cartes, dessiné en liens.
    Routes,
}

/// Sections du menu : (section, clé de langue, icône).
pub const SECTIONS: [(Section, &str, &str); 3] = [
    (Section::Adapters, "nav.adapters", ui_kit::icons::ETHERNET),
    (Section::Profiles, "nav.profiles", ui_kit::icons::LOG),
    (Section::Routes, "nav.routes", ui_kit::icons::phosphor::TREE_STRUCTURE),
];

/// Action en attente de la confirmation de l'utilisateur. Rien n'est appliqué au
/// système tant que la fenêtre de confirmation n'est pas validée.
#[derive(Clone, Debug)]
pub enum Confirm {
    Apply { adapter: Adapter, profile: Profile },
    ResetDhcp { adapter: Adapter },
    /// Libérer puis renouveler le bail DHCP de la carte.
    Renew { adapter: Adapter },
    /// Désactiver puis réactiver la carte.
    Restart { adapter: Adapter },
    /// Renommer la carte dans le système.
    Rename { adapter: Adapter, name: String },
    /// Passer aux liens de routage `links` : routage activé ou coupé sur les cartes.
    Routes { links: Vec<crate::routes::Link>, enable: Vec<Adapter>, disable: Vec<Adapter> },
    Delete { id: String, name: String },
}

/// Profil en cours d'édition (`id` = `None` pour un nouveau profil).
pub struct Editor {
    pub id: Option<String>,
    pub form: ProfileForm,
    /// Erreurs bloquantes de la dernière tentative d'enregistrement.
    pub errors: Vec<Issue>,
    pub open: bool,
}

/// Résultat d'une application, renvoyé par le fil d'arrière-plan.
/// Résultat d'une opération sur le système, et sa nature (pour le message affiché).
type Outcome = (Action, Result<backend::Applied, String>);

/// Opération lancée sur le système.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Profil appliqué ou carte remise en DHCP.
    Apply,
    /// Bail DHCP renouvelé.
    Renew,
    /// Cache DNS vidé.
    FlushDns,
    /// Carte redémarrée.
    Restart,
    /// Routage entre cartes changé.
    Routes,
    /// Carte renommée dans le système.
    Rename,
}

/// Fenêtre « Détails » d'une carte : lecture en cours, puis résultat.
pub struct DetailsView {
    pub adapter: Adapter,
    pub rx: Option<Receiver<backend::Details>>,
    pub data: Option<backend::Details>,
}

pub struct App {
    pub lang: Lang,
    pub work_dir: PathBuf,
    pub settings: Settings,
    pub logo: Logo,
    pub toasts: ui_kit::Toasts,
    pub zones: ui_kit::Zones,
    pub show_language: bool,
    pub show_settings: bool,
    pub show_update: bool,
    pub online: Option<bool>,
    net_rx: Option<Receiver<bool>>,
    lang_rx: Option<Receiver<Result<usize, String>>>,
    pub update: Option<Release>,
    update_rx: Option<Receiver<UpdateStatus>>,
    /// La vérification en cours a été demandée par l'utilisateur (résultat toujours annoncé).
    update_manual: bool,
    /// Un échec d'application a eu lieu : le statut final du logo après la relecture sera rouge.
    apply_failed: bool,
    apply_logo: bool,
    pub install_rx: Option<Receiver<Result<(), String>>>,
    args_rx: Receiver<Vec<String>>,

    pub section: Section,
    /// Le programme a les droits administrateur / root.
    pub elevated: bool,
    pub backend: Arc<dyn NetBackend>,
    pub adapters: Vec<Adapter>,
    pub adapters_loaded: bool,
    adapters_rx: Option<Receiver<Vec<Adapter>>>,
    pub store: Store,
    pub profiles: Vec<Stored>,
    pub editor: Option<Editor>,
    pub confirm: Option<Confirm>,
    apply_rx: Option<Receiver<Outcome>>,
    /// Fenêtre « Détails » ouverte.
    pub details: Option<DetailsView>,
    /// Vue détaillée du trafic d'une carte (clic sur sa mini-courbe).
    pub traffic_view: Option<crate::ui::traffic_view::TrafficView>,
    /// Carte en cours de renommage.
    pub rename: Option<crate::ui::rename::Rename>,
    /// Page « Routes » : sélection et tracé en cours.
    pub routes: crate::ui::routes::RoutesState,
    /// Liens enregistrés si le changement de routage en cours réussit.
    pending_links: Option<Vec<crate::routes::Link>>,
    /// Renommage dans le système en cours : (ancien identifiant, nouveau nom).
    pending_rename: Option<(String, String)>,
    /// Débit en direct des cartes affichées (fil d'arrière-plan, voir `traffic`).
    pub traffic: Monitor,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        lang: Lang,
        work_dir: PathBuf,
        settings: Settings,
        args_rx: Receiver<Vec<String>>,
        rolled_back: Option<String>,
    ) -> Self {
        ui_kit::install(&cc.egui_ctx);
        let tr = lang.clone();
        ui_kit::set_texts(&cc.egui_ctx, ui_kit::KitTexts::from_lookup(|k| tr.t(k)));
        let mut logo = Logo::new(LogoAnim::Scan);
        logo.play_launch(0.0);
        let store = Store::new(&work_dir);
        let profiles = store.list();
        let mut app = Self {
            lang,
            work_dir,
            settings,
            logo,
            toasts: ui_kit::Toasts::default(),
            zones: ui_kit::Zones::default(),
            show_language: false,
            show_settings: false,
            show_update: false,
            online: None,
            net_rx: Some(rusty_core::net::check_in_background(user_agent())),
            lang_rx: None,
            update: None,
            update_rx: None,
            update_manual: false,
            apply_failed: false,
            apply_logo: false,
            install_rx: None,
            args_rx,
            section: Section::Adapters,
            elevated: crate::privilege::is_elevated(),
            backend: Arc::from(backend::current()),
            adapters: vec![],
            adapters_loaded: false,
            adapters_rx: None,
            store,
            profiles,
            editor: None,
            confirm: None,
            apply_rx: None,
            details: None,
            routes: Default::default(),
            traffic_view: None,
            rename: None,
            pending_links: None,
            pending_rename: None,
            traffic: Monitor::start(),
        };
        if let Some(v) = rolled_back {
            let text = app.lang.tf("kit.update_restored_text", &[("version", &v)]);
            app.toasts.push(Tone::Warning, app.lang.t("kit.update_restored"), text);
        }
        app.start_refresh(0.0);
        app
    }

    pub fn busy(&self) -> bool {
        self.adapters_rx.is_some() || self.apply_rx.is_some()
    }

    /// Une application est en cours (les boutons d'action sont alors désactivés).
    pub fn applying(&self) -> bool {
        self.apply_rx.is_some()
    }

    /// Relit les cartes en arrière-plan (WMI / nmcli peuvent prendre une seconde).
    pub fn start_refresh(&mut self, now: f64) {
        if self.adapters_rx.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(adapters::read_all(backend.as_ref()));
        });
        self.adapters_rx = Some(rx);
        self.logo.start(now);
    }

    /// Nom affiché d'une carte : celui donné dans le programme, sinon le sien.
    pub fn display_name(&self, a: &Adapter) -> String {
        self.settings.aliases.get(&a.id).filter(|n| !n.trim().is_empty()).cloned().unwrap_or_else(|| a.id.clone())
    }

    /// Cartes affichées selon les réglages (Bluetooth, virtuelles/VPN).
    pub fn visible_adapters(&self) -> Vec<Adapter> {
        self.adapters.iter().filter(|a| self.settings.shows(a)).cloned().collect()
    }

    /// Indique au moniteur de trafic quelles cartes suivre : seulement celles affichées.
    pub fn sync_traffic(&self) {
        let targets = self.adapters.iter().filter(|a| self.settings.shows(a)).map(|a| Target { id: a.id.clone(), index: a.index, name: a.if_name.clone() }).collect();
        self.traffic.set_targets(targets);
    }

    pub fn reload_profiles(&mut self) {
        self.profiles = self.store.list();
    }

    /// Texte d'une erreur de plan (carte sans connexion, nom invalide…).
    fn plan_error(&mut self, e: backend::PlanError) {
        let _ = self.toasts.push(Tone::Error, self.lang.t("apply.failed"), self.lang.t(e.key()));
    }

    /// Lance l'exécution de la confirmation validée par l'utilisateur.
    pub fn run_confirmed(&mut self, confirm: Confirm) {
        // Cible vérifiée après l'application (carte et profil attendu).
        let check = match &confirm {
            Confirm::Apply { adapter, profile } => Some((adapter.clone(), profile.clone())),
            Confirm::ResetDhcp { adapter } => Some((adapter.clone(), Profile::default())),
            _ => None,
        };
        let action = match confirm {
            Confirm::Renew { .. } => Action::Renew,
            Confirm::Restart { .. } => Action::Restart,
            Confirm::Routes { .. } => Action::Routes,
            Confirm::Rename { .. } => Action::Rename,
            _ => Action::Apply,
        };
        if let Confirm::Rename { adapter, name } = &confirm {
            self.pending_rename = Some((adapter.id.clone(), name.clone()));
        }
        if let Confirm::Routes { links, .. } = &confirm {
            self.pending_links = Some(links.clone());
        }
        let plan = match &confirm {
            Confirm::Apply { adapter, profile } => self.backend.plan_apply(adapter, profile),
            Confirm::ResetDhcp { adapter } => self.backend.plan_reset_dhcp(adapter),
            Confirm::Renew { adapter } => self.backend.plan_renew(adapter),
            Confirm::Restart { adapter } => self.backend.plan_restart(adapter),
            Confirm::Routes { enable, disable, .. } => self.routes_plan(enable, disable),
            Confirm::Rename { adapter, name } => self.backend.plan_rename(adapter, name),
            Confirm::Delete { id, .. } => {
                match self.store.delete(id) {
                    Ok(()) => {
                        self.toasts.push(Tone::Info, self.lang.t("profiles.deleted"), String::new());
                    }
                    Err(e) => {
                        self.toasts.push(Tone::Error, self.lang.t("profiles.save_failed"), e);
                    }
                }
                self.reload_profiles();
                return;
            }
        };
        let cmds = match plan {
            Ok(c) => c,
            Err(e) => return self.plan_error(e),
        };
        let backend = self.backend.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let target = check.as_ref().map(|(a, p)| (a, p));
            let _ = tx.send((action, backend::apply_verified(backend.as_ref(), &cmds, target)));
        });
        self.apply_rx = Some(rx);
    }

    /// Carte renommée dans le système. Sous Windows le nom *est* l'identifiant : profils,
    /// liens de routage et nom donné passent au nouveau nom. Sous Linux l'identifiant (nom
    /// du noyau) reste : le nouveau nom devient le nom affiché.
    fn after_rename(&mut self, old: &str, new: &str) {
        if !self.backend.rename_changes_id() {
            self.settings.aliases.insert(old.to_owned(), new.to_owned());
            self.save_settings();
            return;
        }
        for mut s in self.store.list().into_iter().filter(|s| s.profile.adapter == old) {
            s.profile.adapter = new.to_owned();
            if let Err(e) = self.store.save(Some(&s.id), &s.profile) {
                log::warn!("Profil non mis à jour après renommage : {e}");
            }
        }
        self.reload_profiles();
        self.settings.route_links = crate::routes::rename_card(&self.settings.route_links, old, new);
        self.settings.aliases.remove(old);
        self.save_settings();
    }

    /// Étapes d'un changement de routage : activation puis coupure, carte par carte.
    fn routes_plan(&self, enable: &[Adapter], disable: &[Adapter]) -> Result<Vec<backend::Step>, backend::PlanError> {
        let mut steps = Vec::new();
        for a in enable {
            steps.extend(self.backend.plan_forwarding(a, true)?);
        }
        for a in disable {
            steps.extend(self.backend.plan_forwarding(a, false)?);
        }
        Ok(steps)
    }

    /// Vide le cache DNS du système (sans confirmation : rien n'est modifié durablement).
    pub fn flush_dns(&mut self) {
        if self.applying() {
            return;
        }
        let cmds = self.backend.plan_flush_dns();
        let backend = self.backend.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send((Action::FlushDns, backend::apply_verified(backend.as_ref(), &cmds, None)));
        });
        self.apply_rx = Some(rx);
    }

    /// Ouvre la fenêtre « Détails » d'une carte (lecture en arrière-plan).
    pub fn open_details(&mut self, adapter: &Adapter) {
        let backend = self.backend.clone();
        let a = adapter.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(backend.details(&a));
        });
        self.details = Some(DetailsView { adapter: adapter.clone(), rx: Some(rx), data: None });
    }

    /// Étapes qui seraient exécutées (affichées dans la confirmation, jamais exécutées ici).
    pub fn preview(&self, confirm: &Confirm) -> Vec<backend::Step> {
        match confirm {
            Confirm::Apply { adapter, profile } => self.backend.plan_apply(adapter, profile).unwrap_or_default(),
            Confirm::ResetDhcp { adapter } => self.backend.plan_reset_dhcp(adapter).unwrap_or_default(),
            Confirm::Renew { adapter } => self.backend.plan_renew(adapter).unwrap_or_default(),
            Confirm::Restart { adapter } => self.backend.plan_restart(adapter).unwrap_or_default(),
            Confirm::Routes { enable, disable, .. } => self.routes_plan(enable, disable).unwrap_or_default(),
            Confirm::Rename { adapter, name } => self.backend.plan_rename(adapter, name).unwrap_or_default(),
            Confirm::Delete { .. } => vec![],
        }
    }

    pub fn relaunch_elevated(&mut self, ctx: &egui::Context) {
        match crate::privilege::relaunch_elevated() {
            Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Err(_) => {
                let title = self.lang.t("admin.refused");
                self.toasts.push(Tone::Warning, title, String::new());
            }
        }
    }

    pub fn save_settings(&self) {
        if let Err(e) = rusty_core::settings::save(&self.work_dir, &self.settings) {
            log::warn!("Réglages non enregistrés : {e}");
        }
    }

    pub fn reload_language(&mut self, ctx: &egui::Context) {
        self.lang = lang::load(&self.work_dir, &self.settings.common.language);
        let tr = self.lang.clone();
        ui_kit::set_texts(ctx, ui_kit::KitTexts::from_lookup(|k| tr.t(k)));
    }

    fn poll_work(&mut self, now: f64) {
        if let Some(list) = self.adapters_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.adapters_rx = None;
            self.adapters = list;
            self.adapters_loaded = true;
            self.sync_traffic();
            // Statut final (vert / rouge) : l'en-tête le garde visible (charte, animations).
            self.logo.finish(!std::mem::take(&mut self.apply_failed), now);
        }
        if let Some(data) = self.details.as_mut().and_then(|d| d.rx.as_ref()?.try_recv().ok()) {
            if let Some(d) = self.details.as_mut() {
                d.rx = None;
                d.data = Some(data);
            }
        }
        if let Some((action, result)) = self.apply_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.apply_rx = None;
            self.apply_logo = false;
            let (done, done_text, failed) = match action {
                Action::Apply => ("apply.done", "apply.done_text", "apply.failed"),
                Action::Renew => ("renew.done", "renew.done_text", "renew.failed"),
                Action::FlushDns => ("dns.flushed", "dns.flushed_text", "dns.flush_failed"),
                Action::Restart => ("restart.done", "restart.done_text", "restart.failed"),
                Action::Routes => ("routes.done", "routes.done_text", "routes.failed"),
                Action::Rename => ("rename.done", "rename.done_text", "rename.failed"),
            };
            // Liens de routage : enregistrés seulement si le système a suivi.
            if let Some(links) = self.pending_links.take().filter(|_| result.is_ok()) {
                self.settings.route_links = links;
                self.save_settings();
            }
            if let Some((old, new)) = self.pending_rename.take().filter(|_| result.is_ok()) {
                self.after_rename(&old, &new);
            }
            match result {
                // Étape en erreur mais configuration conforme : réussi (erreur dans le journal).
                Ok(_) => {
                    self.toasts.push(Tone::Success, self.lang.t(done), self.lang.t(done_text));
                }
                Err(e) => {
                    self.apply_failed = true;
                    self.toasts.push(Tone::Error, self.lang.t(failed), e);
                }
            }
            // L'état réel est relu dans tous les cas : c'est lui qui fait foi.
            self.start_refresh(now);
        }
    }

    /// Réseau, langues distantes, mise à jour, second lancement.
    fn poll_kit(&mut self, ctx: &egui::Context) {
        if let Some(online) = self.net_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.net_rx = None;
            self.online = Some(online);
            if online {
                let (dir, ua) = (self.work_dir.clone(), user_agent());
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(rusty_core::lang::refresh_remote(APP_ID, lang::PACKS, &dir, &ua));
                });
                self.lang_rx = Some(rx);
                if self.settings.common.check_updates {
                    self.start_update_check(false);
                }
            }
        }
        if let Some(Ok(n)) = self.lang_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.lang_rx = None;
            if n > 0 {
                self.reload_language(ctx);
            }
        }
        if let Some(status) = self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.update_rx = None;
            let manual = std::mem::take(&mut self.update_manual);
            match status {
                UpdateStatus::Available(release) => {
                    self.update = Some(release);
                    if manual {
                        self.show_update = true;
                    }
                }
                UpdateStatus::UpToDate => {
                    if manual {
                        self.toasts.push(Tone::Success, self.lang.t("kit.update_up_to_date"), String::new());
                    }
                }
                // Non bloquant : simple message, la vérification reprendra plus tard.
                UpdateStatus::RateLimited => {
                    self.toasts.push(Tone::Warning, self.lang.t("kit.update_rate_limited"), String::new());
                }
                UpdateStatus::Failed(e) => {
                    log::warn!("Vérification des mises à jour impossible : {e}");
                    if manual {
                        self.toasts.push(Tone::Error, self.lang.t("kit.update_failed"), e);
                    }
                }
            }
        }
        if let Some(result) = self.install_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.install_rx = None;
            match result {
                Ok(()) => {
                    if let Ok(exe) = std::env::current_exe() {
                        let _ = std::process::Command::new(exe).spawn();
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(e) => {
                    self.show_update = false;
                    self.toasts.push(Tone::Error, self.lang.t("kit.update_failed"), e);
                }
            }
        }
        // Second lancement : ramène la fenêtre ouverte au premier plan.
        if self.args_rx.try_iter().count() > 0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    /// Vérification des mises à jour en arrière-plan : automatique (au plus une fois par 24 h)
    /// ou demandée par l'utilisateur (« Vérifier maintenant », sans le délai de 24 h).
    pub fn start_update_check(&mut self, manual: bool) {
        if self.update_rx.is_some() {
            return;
        }
        let (dir, ua) = (self.work_dir.clone(), user_agent());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let f = if manual { update::check_now } else { update::check_throttled };
            let _ = tx.send(f(&dir, APP_ID, APP_ID, VERSION, &ua));
        });
        self.update_rx = Some(rx);
        self.update_manual = manual;
    }

    pub fn checking_update(&self) -> bool {
        self.update_rx.is_some()
    }

    fn start_install(&mut self) {
        let Some(release) = self.update.clone() else { return };
        let (dir, ua) = (self.work_dir.clone(), user_agent());
        let checksum_text = self.lang.t("kit.update_checksum");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let r = update::install(&release, VERSION, &dir, &ua).map_err(|e| match e {
                update::UpdateError::Checksum => checksum_text,
                other => other.to_string(),
            });
            let _ = tx.send(r);
        });
        self.install_rx = Some(rx);
    }

    pub fn app_info(&self) -> ui_kit::AppInfo {
        ui_kit::AppInfo { name: APP_NAME.into(), description: self.lang.t("app.description"), version: VERSION.into() }
    }

    fn kit_windows(&mut self, ctx: &egui::Context) {
        let lang = self.lang.clone();
        let tr = |k: &str| lang.t(k);
        let langs: Vec<(String, String)> = rusty_core::lang::STEMS
            .iter()
            .map(|s| (s.to_string(), rusty_core::lang::language_name(lang::PACKS, s)))
            .collect();
        let folder = self.work_dir.join("lang").display().to_string();
        if let Some(stem) = ui_kit::language_window(ctx, &mut self.show_language, &tr, &lang.stem, &langs, &folder) {
            self.settings.common.language = stem;
            self.save_settings();
            self.reload_language(ctx);
        }
        crate::ui::settings::show(self, ctx);
        if let Some(v) = self.update.as_ref().map(|r| r.version.clone()) {
            let installing = self.install_rx.is_some();
            if ui_kit::update_window(ctx, &mut self.show_update, &tr, &v, installing) == ui_kit::UpdateChoice::Install && !installing {
                self.start_install();
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = ctx.input(|i| i.time);
        self.zones.begin_frame(ctx);
        self.poll_kit(ctx);
        self.poll_work(now);
        // Application en cours : le logo tourne dès le début, pas seulement à la relecture.
        if self.applying() && !self.apply_logo {
            self.apply_logo = true;
            self.logo.start(now);
        }

        // ── Châssis : barre d'état, menu latéral, barre d'outils ─────────────────
        let languages = self.lang.tf("kit.languages_count", &[("count", &rusty_core::lang::STEMS.len().to_string())]);
        let update_version = self.update.as_ref().map(|r| r.version.clone());
        let mut action = ui_kit::status_bar(
            ctx,
            &ui_kit::StatusInfo { online: self.online, languages: &languages, update: update_version.as_deref(), version: VERSION },
        );
        let info = self.app_info();
        let labels: Vec<String> = SECTIONS.iter().map(|(_, key, _)| self.lang.t(key)).collect();
        let items: Vec<ui_kit::SidebarItem> =
            SECTIONS.iter().zip(&labels).map(|((_, _, icon), label)| ui_kit::SidebarItem { icon, label }).collect();
        let mut selected = SECTIONS.iter().position(|(s, _, _)| *s == self.section).unwrap_or(0);
        let collapsed_before = self.settings.common.sidebar_collapsed;
        let a = ui_kit::sidebar(ctx, &mut self.logo, &info, &items, &mut selected, &mut self.settings.common.sidebar_collapsed);
        if a != ui_kit::ChromeAction::None {
            action = a;
        }
        self.section = SECTIONS[selected.min(SECTIONS.len() - 1)].0;
        if self.settings.common.sidebar_collapsed != collapsed_before {
            self.save_settings();
        }
        let title = labels[selected.min(labels.len() - 1)].clone();
        let (mut refresh, mut flush) = (false, false);
        let refresh_tip = self.lang.t("toolbar.refresh");
        let flush_tip = self.lang.t("toolbar.flush_dns");
        let busy = self.busy();
        let a = ui_kit::toolbar(ctx, &title, |ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if ui_kit::icon_button(ui, ui_kit::icons::REFRESH, &refresh_tip).clicked() {
                    refresh = true;
                }
                // Vider le cache DNS : sans droits administrateur sous Windows.
                if ui_kit::icon_button(ui, ui_kit::icons::phosphor::BROOM, &flush_tip).clicked() {
                    flush = true;
                }
            });
        });
        if flush {
            self.flush_dns();
        }
        if a != ui_kit::ChromeAction::None {
            action = a;
        }
        if refresh || ctx.input(|i| i.key_pressed(egui::Key::F5)) {
            self.start_refresh(now);
        }
        match action {
            // Les « À propos » sont dans la fenêtre des paramètres (rouage).
            ui_kit::ChromeAction::Settings | ui_kit::ChromeAction::About => self.show_settings = true,
            ui_kit::ChromeAction::Language => self.show_language = true,
            ui_kit::ChromeAction::Update => self.show_update = true,
            ui_kit::ChromeAction::None => {}
        }

        ui_kit::content(ctx, false, |ui| match self.section {
            Section::Adapters => crate::ui::adapters::show(self, ui),
            Section::Profiles => crate::ui::profiles::show(self, ui),
            Section::Routes => crate::ui::routes::show(self, ui),
        });

        crate::ui::editor::show(self, ctx);
        crate::ui::confirm::show(self, ctx);
        crate::ui::details::show(self, ctx);
        crate::ui::traffic_view::show(self, ctx);
        crate::ui::rename::show(self, ctx);
        self.kit_windows(ctx);
        self.toasts.show(ctx);
        self.zones.end_frame(ctx);
        // Fenêtre réduite : plus de lecture des compteurs ni de rafraîchissement forcé.
        let minimized = ctx.input(|i| i.viewport().minimized).unwrap_or(false);
        self.traffic.set_active(!minimized);
        if self.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        } else if !minimized && self.section == Section::Adapters {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        }
    }
}
