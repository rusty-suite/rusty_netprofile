//! Stockage des profils : un fichier TOML par profil dans `profiles/` du dossier de
//! données portable (`rusty_netprofile-data`). Un fichier par profil permet de les
//! copier, partager ou versionner un par un.

use crate::model::Profile;
use std::path::{Path, PathBuf};

/// Profil et son identifiant (nom du fichier sans extension).
#[derive(Clone, Debug)]
pub struct Stored {
    pub id: String,
    pub profile: Profile,
}

pub struct Store {
    dir: PathBuf,
}

/// Identifiant de fichier sûr déduit du nom : minuscules, chiffres et tirets.
/// Jamais de séparateur de chemin ni de nom réservé : le nom saisi ne sort pas du dossier.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    let out: String = out.chars().take(40).collect();
    if out.is_empty() { "profil".into() } else { out }
}

impl Store {
    pub fn new(data_dir: &Path) -> Self {
        Self { dir: data_dir.join("profiles") }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.toml"))
    }

    /// Tous les profils lisibles, triés par nom. Un fichier illisible est ignoré (journal).
    pub fn list(&self) -> Vec<Stored> {
        let mut out: Vec<Stored> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if path.extension().and_then(|x| x.to_str()) != Some("toml") {
                    return None;
                }
                let id = path.file_stem()?.to_string_lossy().into_owned();
                match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| toml::from_str::<Profile>(&t).map_err(|e| e.to_string())) {
                    Ok(profile) => Some(Stored { id, profile }),
                    Err(e) => {
                        log::warn!("Profil {id} illisible : {e}");
                        None
                    }
                }
            })
            .collect();
        out.sort_by_key(|s| s.profile.name.to_lowercase());
        out
    }

    /// Identifiant libre dérivé du nom (`nom`, `nom-2`, `nom-3`…).
    fn free_id(&self, name: &str) -> String {
        let base = slug(name);
        let mut id = base.clone();
        let mut n = 2;
        while self.path(&id).exists() {
            id = format!("{base}-{n}");
            n += 1;
        }
        id
    }

    /// Enregistre un profil : `id` existant = remplacement, `None` = nouveau fichier.
    pub fn save(&self, id: Option<&str>, profile: &Profile) -> Result<String, String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let id = match id {
            Some(id) => id.to_owned(),
            None => self.free_id(&profile.name),
        };
        let text = toml::to_string_pretty(profile).map_err(|e| e.to_string())?;
        // Écriture atomique : une coupure ne doit jamais tronquer un profil existant.
        let path = self.path(&id);
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
        Ok(id)
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        std::fs::remove_file(self.path(id)).map_err(|e| e.to_string())
    }

    /// Copie d'un profil sous un nouveau nom ; renvoie le nouvel identifiant.
    pub fn duplicate(&self, id: &str, new_name: String) -> Result<String, String> {
        let text = std::fs::read_to_string(self.path(id)).map_err(|e| e.to_string())?;
        let mut profile: Profile = toml::from_str(&text).map_err(|e| e.to_string())?;
        profile.name = new_name;
        self.save(None, &profile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("rusty_netprofile_test_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (Store::new(&dir), dir)
    }

    /// Profil tel qu'écrit par v0.1.0 (sans champs ajoutés ensuite) : il se relit sans perte,
    /// et enregistrer par-dessus ne laisse pas de fichier temporaire.
    #[test]
    fn profile_from_a_previous_version_loads_and_resaves_losslessly() {
        let (store, dir) = temp_store("compat");
        std::fs::create_dir_all(dir.join("profiles")).unwrap();
        std::fs::write(
            dir.join("profiles").join("bureau.toml"),
            "name = \"Bureau\"
adapter = \"Ethernet\"
[ipv4]
mode = \"static\"
address = \"192.0.2.10\"
prefix = 24
gateway = \"192.0.2.1\"
dns = [\"192.0.2.53\"]
",
        )
        .unwrap();
        let list = store.list();
        assert_eq!(list.len(), 1);
        let p = &list[0].profile;
        assert_eq!((p.name.as_str(), p.adapter.as_str()), ("Bureau", "Ethernet"));
        assert_eq!(p.ipv4.address, "192.0.2.10");
        assert_eq!(p.ipv4.dns, vec!["192.0.2.53".to_string()]);
        store.save(Some("bureau"), p).unwrap();
        assert_eq!(store.list()[0].profile, *p);
        assert!(!dir.join("profiles").join("bureau.toml.tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn slug_is_filesystem_safe() {
        assert_eq!(slug("Bureau / Wi-Fi"), "bureau-wi-fi");
        assert_eq!(slug("../../etc"), "etc");
        assert_eq!(slug("   "), "profil");
        assert_eq!(slug("Été"), "t");
        assert!(slug(&"a".repeat(100)).len() <= 40);
    }

    #[test]
    fn save_list_duplicate_delete() {
        let (store, dir) = temp_store("crud");
        assert!(store.list().is_empty());
        let p = Profile { name: "Bureau".into(), adapter: "Ethernet".into(), ..Profile::default() };
        let id = store.save(None, &p).unwrap();
        assert_eq!(id, "bureau");
        // Même nom : identifiant différent, pas d'écrasement.
        assert_eq!(store.save(None, &p).unwrap(), "bureau-2");
        let copy = store.duplicate(&id, "Bureau (copie)".into()).unwrap();
        assert_eq!(copy, "bureau-copie");
        let list = store.list();
        assert_eq!(list.len(), 3);
        assert!(list.iter().any(|s| s.profile.name == "Bureau (copie)"));
        store.delete(&id).unwrap();
        assert_eq!(store.list().len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_file_is_skipped() {
        let (store, dir) = temp_store("corrupt");
        store.save(None, &Profile { name: "ok".into(), ..Profile::default() }).unwrap();
        std::fs::write(dir.join("profiles").join("bad.toml"), "name = [").unwrap();
        assert_eq!(store.list().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
