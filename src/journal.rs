//! Journal des actions, dans data/journal.jsonl (une ligne JSON par action, la plus récente à la fin).
//!
//! Qui a fait quoi et quand : connexions (réussies ou non), prêts ajoutés, modifiés, remboursés,
//! supprimés ou restaurés, comptes et badges modifiés, sécurité du compte. Jamais de mot de passe
//! ni de code. Quand le fichier dépasse 2 Mo, il devient journal.1.jsonl (l'ancien est remplacé) :
//! on garde ainsi de 2 à 4 Mo d'historique. Lisible par l'admin seulement.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::outils::{self, chaine_de, Objet};

static VERROU: Mutex<()> = Mutex::new(());
const TAILLE_MAX: u64 = 2 * 1024 * 1024;
const LECTURE_MAX: usize = 500;

fn ancien(chemin: &Path) -> PathBuf {
    chemin.with_extension("1.jsonl")
}

/// Ajoute une ligne. `compte` : qui agit (None pour une connexion ratée, le serveur ou Discord).
/// Une erreur d'écriture est seulement affichée : elle ne doit pas faire échouer l'action.
pub fn noter(chemin: &Path, compte: Option<&Objet>, ip: &str, action: &str, details: Value) {
    let ligne = json!({
        "le": outils::maintenant(),
        "par": compte.map(|c| chaine_de(c, "identifiant")),
        "ip": ip,
        "action": action,
        "details": details,
    });
    let _verrou = VERROU.lock().unwrap();
    let resultat = (|| -> std::io::Result<()> {
        if fs::metadata(chemin).map(|m| m.len() > TAILLE_MAX).unwrap_or(false) {
            fs::rename(chemin, ancien(chemin))?;
        }
        let mut f = OpenOptions::new().create(true).append(true).open(chemin)?;
        writeln!(f, "{ligne}")?;
        Ok(())
    })();
    if let Err(e) = resultat {
        eprintln!("Journal : écriture impossible ({e}).");
    }
    outils::rendre_prive(chemin);
}

/// Les dernières actions, la plus récente en premier.
pub fn lire(chemin: &Path) -> Value {
    let _verrou = VERROU.lock().unwrap();
    let mut lignes: Vec<Value> = Vec::new();
    for fichier in [ancien(chemin), chemin.to_path_buf()] {
        if let Ok(texte) = fs::read_to_string(&fichier) {
            lignes.extend(texte.lines().filter_map(|l| serde_json::from_str(l).ok()));
        }
    }
    let debut = lignes.len().saturating_sub(LECTURE_MAX);
    Value::Array(lignes.drain(debut..).rev().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noter_puis_lire() {
        let dossier = std::env::temp_dir().join(format!("lc-journal-{}", outils::nouvel_id()));
        fs::create_dir_all(&dossier).unwrap();
        let chemin = dossier.join("journal.jsonl");
        let Value::Object(c) = json!({"identifiant": "sayko"}) else { panic!() };
        noter(&chemin, Some(&c), "1.2.3.4", "pret.ajout", json!({"pseudo": "Linven"}));
        noter(&chemin, None, "1.2.3.4", "connexion.echec", json!({"identifiant": "x"}));
        let l = lire(&chemin);
        assert_eq!(l[0]["action"], "connexion.echec");
        assert_eq!(l[1]["par"], "sayko");
        let _ = fs::remove_dir_all(dossier);
    }
}
