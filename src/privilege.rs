//! Droits administrateur : modifier la configuration d'une carte réseau est une opération
//! réservée à l'administrateur (Windows) ou à root (Linux).
//!
//! Le programme démarre sans droits élevés et propose de se relancer avec, plutôt que
//! d'exiger l'élévation à chaque ouverture (charte : pas de privilèges inutiles). Test et
//! relance passent par le kit (`rusty_core::elevate`) : jeton du processus et fenêtre UAC
//! native, sans lancer `net` ni PowerShell.

/// Argument ajouté à la relance avec droits élevés (voir `main`).
pub const ELEVATED_ARG: &str = "--elevated";

/// `true` si le programme a déjà les droits nécessaires.
pub fn is_elevated() -> bool {
    rusty_core::elevate::is_elevated()
}

/// Relance le programme avec les droits élevés. `Ok` signifie que la demande a été
/// acceptée : l'instance actuelle peut se fermer.
pub fn relaunch_elevated() -> Result<(), String> {
    rusty_core::elevate::relaunch_elevated(&[ELEVATED_ARG.to_string()])
}
