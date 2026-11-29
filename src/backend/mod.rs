//! Accès au système : lecture des informations complémentaires (DHCP, DNS, passerelles)
//! et application d'une configuration.
//!
//! Chaque plateforme implémente `NetBackend` dans son propre fichier. Le trait sépare
//! volontairement le *plan* (liste de commandes, calcul pur et testable) de l'*exécution* :
//! les tests ne lancent jamais rien, ils vérifient seulement les commandes construites.
//! Pour ajouter une plateforme : un nouveau fichier, un `impl NetBackend`, une ligne dans
//! `current()`.

// Les deux implémentations sont compilées partout (leurs plans sont testés sur toute
// machine de développement) ; seule `current()` choisit celle de la plateforme.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub mod linux;
#[cfg_attr(not(windows), allow(dead_code))]
pub mod windows;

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

    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
}

/// Informations de configuration qu'`netdev` ne fournit pas de façon fiable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Extra {
    /// Identifiant de la carte (même valeur que `Adapter::id`).
    pub id: String,
    pub dhcp4: Option<bool>,
    pub dhcp6: Option<bool>,
    pub dns: Vec<IpAddr>,
    pub gateways: Vec<IpAddr>,
    pub connection: Option<String>,
    /// État du média (câble, association Wi-Fi, lien Bluetooth) ; `None` si inconnu.
    pub connected: Option<bool>,
    /// Indices pour déterminer le type de carte.
    pub hints: KindHints,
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
    /// Nom court affiché dans l'interface (« netsh », « nmcli »).
    fn name(&self) -> &'static str;
    /// Lit DHCP, DNS, passerelles et connexion de chaque carte (lecture seule).
    fn read_extras(&self) -> Vec<Extra>;
    /// Commandes appliquant `profile` à `adapter`.
    fn plan_apply(&self, adapter: &Adapter, profile: &Profile) -> Result<Vec<CommandSpec>, PlanError>;
    /// Commandes remettant IPv4, IPv6 et DNS en automatique.
    fn plan_reset_dhcp(&self, adapter: &Adapter) -> Result<Vec<CommandSpec>, PlanError>;
}

/// Backend de la plateforme courante.
pub fn current() -> Box<dyn NetBackend> {
    #[cfg(windows)]
    {
        Box::new(windows::Netsh)
    }
    #[cfg(not(windows))]
    {
        Box::new(linux::NmCli)
    }
}

/// Refuse un nom de carte contenant des caractères de contrôle (fichier de profil édité
/// à la main) avant de s'en servir dans une commande.
pub fn check_name(name: &str) -> Result<(), PlanError> {
    if name.trim().is_empty() || name.chars().any(char::is_control) { Err(PlanError::BadName) } else { Ok(()) }
}

/// Préparation d'une commande : sous Windows, jamais de fenêtre console qui clignote.
fn command(program: &str) -> Command {
    // `mut` ne sert que sous Windows (drapeaux de création) : pas d'avertissement sous Linux.
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Lance une commande de lecture et renvoie sa sortie standard (UTF-8, tolérant).
pub fn capture(program: &str, args: &[&str]) -> Option<String> {
    let out = command(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Exécute les commandes dans l'ordre ; s'arrête à la première erreur non facultative
/// et renvoie son message. Seul point du programme qui modifie vraiment le système.
pub fn execute(cmds: &[CommandSpec]) -> Result<(), String> {
    for spec in cmds {
        let out = command(&spec.program).args(&spec.args).output().map_err(|e| format!("{} : {e}", spec.program))?;
        if !out.status.success() && !spec.optional {
            let mut text = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            if text.is_empty() {
                text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            }
            return Err(format!("{} {} : {text}", spec.program, spec.args.first().map(String::as_str).unwrap_or("")));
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
