//! Journal d'accès : une ligne JSON par requête HTTP, lu par The Machine (suivi des visites).
//!
//! Activé par LC_ACCES (chemin du fichier ; vide = désactivé). Sur le serveur :
//! /var/log/le-continental/acces.jsonl, lisible par le groupe le-continental (The Machine en fait
//! partie) mais pas par les autres comptes. On y note l'adresse réelle du visiteur (celle que
//! serveur.rs lit dans X-Forwarded-For derrière le Funnel), la méthode, le chemin, le statut, la
//! taille, le User-Agent et le référent. Jamais de cookie, de corps de requête ni de mot de passe.
//! Quand le fichier dépasse 5 Mo, il devient acces.1.jsonl (l'ancien est remplacé).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

static VERROU: Mutex<()> = Mutex::new(());
const TAILLE_MAX: u64 = 5 * 1024 * 1024;
/// Un chemin ou un User-Agent démesuré (envoyé par un scanner) est coupé.
const LONGUEUR_MAX: usize = 512;

pub struct Acces<'a> {
    pub ip: &'a str,
    pub methode: &'a str,
    pub chemin: &'a str,
    pub statut: u16,
    pub octets: Option<usize>,
    pub agent: &'a str,
    pub referent: &'a str,
}

fn couper(s: &str) -> &str {
    if s.len() <= LONGUEUR_MAX {
        return s;
    }
    let mut fin = LONGUEUR_MAX;
    while !s.is_char_boundary(fin) {
        fin -= 1;
    }
    &s[..fin]
}

fn vide_en_null(s: &str) -> serde_json::Value {
    if s.is_empty() { serde_json::Value::Null } else { json!(couper(s)) }
}

/// Ajoute une ligne. Une erreur d'écriture est seulement affichée : la requête ne doit pas échouer.
pub fn noter(chemin: &Path, a: &Acces) {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let ligne = json!({
        "ts": ts,
        "ip": a.ip,
        "methode": a.methode,
        "chemin": couper(a.chemin),
        "statut": a.statut,
        "octets": a.octets,
        "agent": vide_en_null(a.agent),
        "referent": vide_en_null(a.referent),
    });
    let _verrou = VERROU.lock().unwrap_or_else(|e| e.into_inner());
    let resultat = (|| -> std::io::Result<()> {
        if fs::metadata(chemin).map(|m| m.len() > TAILLE_MAX).unwrap_or(false) {
            fs::rename(chemin, chemin.with_extension("1.jsonl"))?;
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o640); // lisible par le groupe du service (The Machine), pas par les autres
        }
        let mut f = options.open(chemin)?;
        writeln!(f, "{ligne}")?;
        Ok(())
    })();
    if let Err(e) = resultat {
        eprintln!("Journal d'accès : écriture impossible ({e}).");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ecrit_une_ligne_json_et_coupe_les_valeurs_longues() {
        let dossier = std::env::temp_dir().join(format!("lc-acces-{}", std::process::id()));
        fs::create_dir_all(&dossier).unwrap();
        let fichier = dossier.join("acces.jsonl");
        let long = "é".repeat(400); // 800 octets, multi-octets : la coupe doit tomber sur une frontière
        noter(&fichier, &Acces { ip: "203.0.113.5", methode: "POST", chemin: "/api/connexion", statut: 401, octets: Some(52), agent: &long, referent: "" });
        noter(&fichier, &Acces { ip: "203.0.113.5", methode: "GET", chemin: "/", statut: 303, octets: None, agent: "", referent: "" });
        let texte = fs::read_to_string(&fichier).unwrap();
        let lignes: Vec<serde_json::Value> = texte.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lignes.len(), 2);
        assert_eq!(lignes[0]["ip"], "203.0.113.5");
        assert_eq!(lignes[0]["statut"], 401);
        assert!(lignes[0]["agent"].as_str().unwrap().len() <= LONGUEUR_MAX);
        assert!(lignes[0]["referent"].is_null());
        assert!(lignes[1]["octets"].is_null());
        assert!(lignes[1]["ts"].as_u64().unwrap() > 1_700_000_000);
        fs::remove_dir_all(&dossier).unwrap();
    }
}
