//! Accès au système : lecture des informations complémentaires (DHCP, DNS, passerelles)
//! et application d'une configuration.
//!
//! Chaque plateforme implémente `NetBackend` dans son propre fichier. Le trait sépare
//! volontairement le *plan* (liste d'étapes, calcul pur et testable) de l'*exécution* :
//! les tests ne lancent jamais rien, ils vérifient seulement les étapes construites.
//! Linux passe par `nmcli` ; Windows par ses API (`win_native`), sans programme lancé.
//! Pour ajouter une plateforme : un nouveau fichier, un `impl NetBackend`, une ligne dans
//! `current()`.

// Les deux implémentations sont compilées partout (leurs plans sont testés sur toute
// machine de développement) ; seule `current()` choisit celle de la plateforme.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub mod linux;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod windows;
pub mod state;
#[cfg(windows)]
mod win_native;

use crate::kind::KindHints;
use crate::model::{Adapter, Profile};
use std::net::IpAddr;
use std::process::Command;

/// Une commande à exécuter (programme + arguments séparés : aucun passage par un shell,
/// donc aucune injection possible via un nom de carte ou une adresse).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    /// Un échec n'interrompt pas la suite (ex. supprimer une route qui n'existe pas).
    pub optional: bool,
}

impl CommandSpec {
    pub fn new(program: &str, args: &[&str]) -> Self {
        Self { program: program.into(), args: args.iter().map(|a| (*a).to_owned()).collect(), optional: false }
    }

    pub fn from_args(program: &str, args: Vec<String>) -> Self {
        Self { program: program.into(), args, optional: false }
    }
}

/// Étape d'un plan : programme lancé (Linux) ou opération native (Windows).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Command(CommandSpec),
    Windows(windows::WinStep),
}

impl Step {
    /// Un échec n'interrompt pas la suite.
    pub fn optional(&self) -> bool {
        match self {
            Step::Command(c) => c.optional,
            Step::Windows(w) => w.optional,
        }
    }

    /// Ligne technique affichée dans la fenêtre de confirmation.
    pub fn line(&self) -> String {
        match self {
            Step::Command(c) => format!("{} {}", c.program, c.args.join(" ")),
            Step::Windows(w) => w.line(),
        }
    }

    /// Commande lancée, pour une étape Linux.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn command(&self) -> Option<&CommandSpec> {
        match self {
            Step::Command(c) => Some(c),
            Step::Windows(_) => None,
        }
    }
}

/// Informations de configuration qu'`netdev` ne fournit pas de façon fiable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    /// Identifiant de la carte (même valeur que `Adapter::id`).
    pub id: String,
    pub dhcp4: Option<bool>,
    pub dhcp6: Option<bool>,
    /// Routage IPv4 de la carte.
    pub forwarding: Option<bool>,
    pub dns: Vec<IpAddr>,
    pub gateways: Vec<IpAddr>,
    pub connection: Option<String>,
    /// État du média (câble, association Wi-Fi, lien Bluetooth) ; `None` si inconnu.
    pub connected: Option<bool>,
    /// Indices pour déterminer le type de carte.
    pub hints: KindHints,
}

/// Détails d'une carte, au-delà de ce qu'affiche sa fiche (fenêtre « Détails »).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    /// Serveur DHCP qui a donné l'adresse IPv4.
    pub dhcp_server: Option<String>,
    /// Bail DHCP : obtenu il y a, expire dans (secondes ; négatif : expiré).
    pub lease_age: Option<u64>,
    pub lease_left: Option<i64>,
    /// Vitesse du lien (bits par seconde), taille maximale des paquets, suffixe DNS.
    pub speed: Option<u64>,
    pub mtu: Option<u32>,
    pub dns_suffix: Option<String>,
}

/// Pourquoi un plan n'a pas pu être construit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// Linux : la carte n'a pas de connexion NetworkManager active.
    NoConnection,
    /// Le nom de la carte contient des caractères de contrôle.
    BadName,
}

impl PlanError {
    pub fn key(&self) -> &'static str {
        match self {
            PlanError::NoConnection => "error.no_connection",
            PlanError::BadName => "error.bad_name",
        }
    }
}

pub trait NetBackend: Send + Sync {
    /// Nom court affiché dans l'interface (« nmcli », API Windows).
    fn name(&self) -> &'static str;
    /// Lit DHCP, DNS, passerelles et connexion de chaque carte (lecture seule).
    fn read_extras(&self) -> Vec<Extra>;
    /// Étapes appliquant `profile` à `adapter`.
    fn plan_apply(&self, adapter: &Adapter, profile: &Profile) -> Result<Vec<Step>, PlanError>;
    /// Étapes remettant IPv4, IPv6 et DNS en automatique.
    fn plan_reset_dhcp(&self, adapter: &Adapter) -> Result<Vec<Step>, PlanError>;
    /// Étapes libérant puis renouvelant le bail DHCP de la carte (nouvelle demande au
    /// serveur, comme `ipconfig /release` puis `/renew`).
    fn plan_renew(&self, adapter: &Adapter) -> Result<Vec<Step>, PlanError>;
    /// Étapes vidant le cache DNS du système.
    fn plan_flush_dns(&self) -> Vec<Step>;
    /// Étapes redémarrant la carte (désactivée puis réactivée).
    fn plan_restart(&self, adapter: &Adapter) -> Result<Vec<Step>, PlanError>;
    /// Étapes activant ou coupant le routage IP de la carte (page « Routes »).
    fn plan_forwarding(&self, adapter: &Adapter, on: bool) -> Result<Vec<Step>, PlanError>;
    /// Étapes renommant la carte dans le système.
    fn plan_rename(&self, adapter: &Adapter, name: &str) -> Result<Vec<Step>, PlanError>;
    /// Renommer dans le système change-t-il l'identifiant de la carte (Windows : le nom de
    /// la connexion *est* l'identifiant) ? Profils, liens et noms donnés suivent alors.
    fn rename_changes_id(&self) -> bool;
    /// Configuration IP réelle de la carte (vérification après application) ; `None` si
    /// la plateforme ne sait pas la lire.
    fn read_state(&self, _adapter: &Adapter) -> Option<state::IfaceState> {
        None
    }
    /// Détails de la carte (bail DHCP, vitesse…), lus à la demande.
    fn details(&self, _adapter: &Adapter) -> Details {
        Details::default()
    }
}

/// Résultat d'une application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Applied {
    /// Toutes les étapes ont réussi.
    Done,
    /// Une étape a signalé une erreur (texte gardé pour le journal), mais la configuration
    /// lue ensuite sur la carte est bien celle du profil : c'est un succès.
    Verified(String),
}

/// Exécute les étapes ; en cas d'erreur, relit la carte et ne conclut à l'échec que si sa
/// configuration ne correspond pas au profil (`check`). Plusieurs lectures espacées : le
/// système met un instant à refléter un changement.
pub fn apply_verified(backend: &dyn NetBackend, steps: &[Step], check: Option<(&Adapter, &Profile)>) -> Result<Applied, String> {
    let Err(e) = execute(steps) else { return Ok(Applied::Done) };
    let Some((adapter, profile)) = check else { return Err(e) };
    for _ in 0..4 {
        std::thread::sleep(std::time::Duration::from_millis(600));
        if let Some(s) = backend.read_state(adapter) {
            let missing = state::missing(&s, profile);
            if missing.is_empty() {
                log::warn!("Étape en erreur mais configuration conforme : {e}");
                return Ok(Applied::Verified(e));
            }
            log::info!("Configuration pas encore conforme : {}", missing.join(", "));
        }
    }
    Err(e)
}

/// Backend de la plateforme courante.
pub fn current() -> Box<dyn NetBackend> {
    #[cfg(windows)]
    {
        Box::new(windows::Native)
    }
    #[cfg(not(windows))]
    {
        Box::new(linux::NmCli)
    }
}

/// Refuse un nom de carte contenant des caractères de contrôle (fichier de profil édité
/// à la main) avant de s'en servir dans une commande ou un affichage.
pub fn check_name(name: &str) -> Result<(), PlanError> {
    if name.trim().is_empty() || name.chars().any(char::is_control) { Err(PlanError::BadName) } else { Ok(()) }
}

/// Lance une commande de lecture et renvoie sa sortie standard (UTF-8, tolérant).
/// Linux seulement : Windows lit par ses API.
#[cfg_attr(windows, allow(dead_code))]
pub fn capture(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Exécute une commande (Linux).
fn run_command(spec: &CommandSpec) -> Result<(), String> {
    let out = Command::new(&spec.program).args(&spec.args).output().map_err(|e| format!("{} : {e}", spec.program))?;
    if out.status.success() {
        return Ok(());
    }
    let mut text = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    if text.is_empty() {
        text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    }
    Err(format!("{} {} : {text}", spec.program, spec.args.first().map(String::as_str).unwrap_or("")))
}

/// Exécute une opération native (Windows).
fn run_native(step: &windows::WinStep) -> Result<(), String> {
    #[cfg(windows)]
    {
        win_native::run(step.index, &step.op).map_err(|e| format!("{} : {e}", step.line()))
    }
    #[cfg(not(windows))]
    {
        Err(format!("{} : Windows seulement", step.line()))
    }
}

/// Exécute les étapes dans l'ordre ; s'arrête à la première erreur non facultative
/// et renvoie son message. Seul point du programme qui modifie vraiment le système.
pub fn execute(steps: &[Step]) -> Result<(), String> {
    for step in steps {
        let result = match step {
            Step::Command(c) => run_command(c),
            Step::Windows(w) => run_native(w),
        };
        match result {
            Err(e) if !step.optional() => return Err(e),
            Err(e) => log::info!("Étape facultative ignorée : {e}"),
            Ok(()) => {}
        }
    }
    Ok(())
}

/// Fusionne les informations du backend dans les cartes lues par `netdev`.
pub fn merge_extras(adapters: &mut [Adapter], extras: &[Extra]) {
    for a in adapters {
        let Some(x) = extras.iter().find(|x| x.id == a.id) else { continue };
        a.dhcp4 = x.dhcp4;
        a.dhcp6 = x.dhcp6;
        a.forwarding = x.forwarding;
        a.connection = x.connection.clone();
        a.connected = x.connected;
        // Les indices de la plateforme complètent ceux de netdev (type, tun) sans les écraser.
        a.hints = KindHints { if_type: a.hints.if_type.take(), tun: a.hints.tun, ..x.hints.clone() };
        // Le backend voit la configuration réelle (DNS/passerelle de la carte) : il prime
        // sur ce que netdev a pu déduire, mais ne l'écrase pas s'il n'a rien trouvé.
        if !x.dns.is_empty() {
            a.dns = x.dns.clone();
        }
        if !x.gateways.is_empty() {
            a.gateways = x.gateways.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_name_rejects_control_characters() {
        assert!(check_name("Ethernet 2").is_ok());
        assert_eq!(check_name("a\nb"), Err(PlanError::BadName));
        assert_eq!(check_name("  "), Err(PlanError::BadName));
    }

    #[test]
    fn extras_are_merged_by_id() {
        let mut a = vec![Adapter { id: "eth0".into(), ..Adapter::default() }, Adapter { id: "eth1".into(), ..Adapter::default() }];
        let x = vec![Extra { id: "eth1".into(), dhcp4: Some(true), dns: vec!["1.1.1.1".parse().unwrap()], ..Extra::default() }];
        merge_extras(&mut a, &x);
        assert_eq!(a[0].dhcp4, None);
        assert_eq!(a[1].dhcp4, Some(true));
        assert_eq!(a[1].dns.len(), 1);
    }
}
