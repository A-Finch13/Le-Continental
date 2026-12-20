//! Réglages de chaque compte, enregistrés dans data/reglages.json (une entrée par compte).
//!
//! - Valeurs pré-remplies d'un nouveau prêt : taux, malus par jour de retard, délai de remboursement.
//! - Plafond : taux total maximum atteint par le malus de retard (gardé dans chaque prêt à sa création).
//! - Rappels Discord des échéances (voir rappels.rs).

use std::path::Path;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::outils::{self, court, lire_nombre, saisie, Erreur, Objet};
use crate::pret::PLAFOND;
use crate::rappels;

static VERROU: Mutex<()> = Mutex::new(());

fn tout(chemin: &Path) -> Result<Objet, Erreur> {
    Ok(match outils::lire_json(chemin)? {
        Some(Value::Object(o)) => o,
        _ => Objet::new(),
    })
}

pub fn charger(chemin: &Path, id_compte: &str) -> Objet {
    let mut r = Objet::new();
    r.insert("taux".into(), Value::Null);
    r.insert("malus".into(), Value::Null);
    r.insert("delai".into(), json!(7));
    r.insert("plafond".into(), json!(PLAFOND));
    rappels::par_defaut(&mut r);
    if let Ok(t) = tout(chemin) {
        if let Some(Value::Object(propres)) = t.get(id_compte) {
            for (k, v) in propres {
                r.insert(k.clone(), v.clone());
            }
        }
    }
    r
}

pub fn plafond(chemin: &Path, id_compte: &str) -> f64 {
    outils::nombre_de(&charger(chemin, id_compte), "plafond", PLAFOND)
}

/// Lit un nombre positif ; un champ vide donne `vide`.
fn nombre(d: &Objet, cle: &str, nom: &str, entier: bool, maximum: f64, vide: Value) -> Result<Value, Erreur> {
    let Ok(lu) = lire_nombre(d, cle) else { return saisie(format!("{nom} : nombre invalide.")) };
    let Some(x) = lu else { return Ok(vide) };
    if x < 0.0 || x > maximum {
        return saisie(format!("{nom} : doit être entre 0 et {}.", court(maximum)));
    }
    if entier {
        if x.fract() != 0.0 {
            return saisie(format!("{nom} : nombre de jours entier attendu."));
        }
        return Ok(json!(x as i64));
    }
    Ok(json!(x))
}

pub fn sauver(chemin: &Path, id_compte: &str, d: &Objet) -> Result<Value, Erreur> {
    let mut r = Objet::new();
    r.insert("taux".into(), nombre(d, "taux", "Taux de départ", false, 1000.0, Value::Null)?);
    r.insert("malus".into(), nombre(d, "malus", "Malus par jour", false, 100.0, Value::Null)?);
    r.insert("delai".into(), nombre(d, "delai", "Délai de remboursement", true, 3650.0, json!(7))?);
    r.insert("plafond".into(), nombre(d, "plafond", "Taux maximum en retard", false, 1000.0, json!(PLAFOND))?);
    completer(chemin, id_compte, r)
}

/// Réglages des rappels Discord (formulaire à part : les autres réglages sont gardés).
pub fn sauver_rappels(chemin: &Path, id_compte: &str, d: &Objet) -> Result<Value, Erreur> {
    completer(chemin, id_compte, rappels::lire_formulaire(d)?)
}

/// Remplace ces valeurs dans les réglages du compte, garde les autres ; renvoie tous ses réglages.
fn completer(chemin: &Path, id_compte: &str, valeurs: Objet) -> Result<Value, Erreur> {
    {
        let _verrou = VERROU.lock().unwrap();
        let mut t = tout(chemin)?;
        let entree = t.entry(id_compte.to_string()).or_insert_with(|| json!({}));
        if !entree.is_object() {
            *entree = json!({});
        }
        let o = entree.as_object_mut().expect("objet");
        o.extend(valeurs);
        outils::ecrire_json(chemin, &Value::Object(t), false)?;
    }
    Ok(Value::Object(charger(chemin, id_compte)))
}
