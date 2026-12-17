//! Enregistrement des prêts dans data/prets.json.
//!
//! Un prêt garde ses conditions (pseudo, somme, taux, malus par jour de retard, plafond, dates,
//! note), le compte qui l'a enregistré et la date à laquelle il a été remboursé. Le taux appliqué
//! (majoré par le malus en cas de retard), les montants et le statut sont recalculés à la lecture.

use std::fs;
use std::path::Path;
use std::sync::Mutex;

use chrono::{Local, NaiveDate, NaiveDateTime};
use serde_json::{json, Value};

use crate::comptes::{self, VOIT_TOUT};
use crate::outils::{self, chaine_de, date_iso, lire_nombre, nombre_de, saisie, texte, tronquer, Erreur, Objet};
use crate::pret::{calculer_pret, entier_superieur, taux_en_retard, PLAFOND};

static VERROU: Mutex<()> = Mutex::new(());
const NB_SAUVEGARDES: usize = 30;
const IMPORT_MAX: usize = 10_000;

// ---------- Fichier ----------

fn charger(chemin: &Path) -> Result<Vec<Objet>, Erreur> {
    Ok(match outils::lire_json(chemin)? {
        Some(Value::Array(liste)) => liste.into_iter().filter_map(|v| match v {
            Value::Object(o) => Some(o),
            _ => None,
        }).collect(),
        _ => Vec::new(),
    })
}

/// Copie le fichier dans data/sauvegardes/ avant de le modifier (garde les 30 dernières).
fn copie_de_secours(chemin: &Path) -> Result<(), Erreur> {
    if !chemin.exists() {
        return Ok(());
    }
    let dossier = chemin.with_file_name("sauvegardes");
    fs::create_dir_all(&dossier)?;
    let nom = chemin.file_stem().and_then(|s| s.to_str()).unwrap_or("prets");
    let horodatage = Local::now().format("%Y-%m-%d_%H-%M-%S_%6f");
    fs::copy(chemin, dossier.join(format!("{nom}_{horodatage}.json")))?;
    let prefixe = format!("{nom}_");
    let mut copies: Vec<_> = fs::read_dir(&dossier)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefixe) && n.ends_with(".json")))
        .collect();
    copies.sort();
    if copies.len() > NB_SAUVEGARDES {
        for ancienne in &copies[..copies.len() - NB_SAUVEGARDES] {
            let _ = fs::remove_file(ancienne);
        }
    }
    Ok(())
}

fn sauver(chemin: &Path, prets: &[Objet]) -> Result<(), Erreur> {
    copie_de_secours(chemin)?;
    outils::ecrire_json(chemin, &Value::Array(prets.iter().cloned().map(Value::Object).collect()), false)
}

// ---------- Lecture des saisies ----------

fn nombre(d: &Objet, cle: &str, nom: &str, strict: bool, defaut: Option<f64>) -> Result<f64, Erreur> {
    nombre_borne(d, cle, nom, strict, defaut, f64::INFINITY)
}

fn nombre_borne(d: &Objet, cle: &str, nom: &str, strict: bool, defaut: Option<f64>, maximum: f64) -> Result<f64, Erreur> {
    let lu = lire_nombre(d, cle).or_else(|_| saisie(format!("{nom} : nombre invalide.")))?;
    let x = match (lu, defaut) {
        (Some(x), _) => x,
        (None, Some(d)) => return Ok(d),
        (None, None) => return saisie(format!("{nom} : nombre invalide.")),
    };
    if x < 0.0 || (strict && x == 0.0) {
        let mot = if strict { "supérieur" } else { "au moins égal" };
        return saisie(format!("{nom} : doit être {mot} à 0."));
    }
    if x > maximum {
        return saisie(format!("{nom} : {} au maximum.", outils::court(maximum)));
    }
    Ok(x)
}

fn date(d: &Objet, cle: &str, nom: &str) -> Result<String, Erreur> {
    match date_iso(&texte(d.get(cle))) {
        Some(j) => Ok(j.format("%Y-%m-%d").to_string()),
        None => saisie(format!("{nom} : date invalide.")),
    }
}

/// Bornes d'une saisie dans le formulaire (un malus de 90 000 %/jour est une faute de frappe).
/// Les prêts repris de Black-Pearl ne sont pas bornés : une valeur inhabituelle là-bas ne doit pas
/// bloquer toute la synchro.
const TAUX_MAX: f64 = 1000.0;
const MALUS_MAX: f64 = 100.0;
const SOMME_MAX: f64 = 1e12;

/// Champs d'un prêt saisis dans le formulaire (bornes = true) ou repris de Black-Pearl.
fn saisie_pret(d: &Objet, bornes: bool) -> Result<Objet, Erreur> {
    let (somme_max, taux_max, malus_max) =
        if bornes { (SOMME_MAX, TAUX_MAX, MALUS_MAX) } else { (f64::INFINITY, f64::INFINITY, f64::INFINITY) };
    let pseudo = texte(d.get("pseudo")).trim().to_string();
    if pseudo.is_empty() {
        return saisie("Pseudo : obligatoire.");
    }
    if pseudo.chars().count() > 40 {
        return saisie("Pseudo : 40 caractères maximum.");
    }
    let capital = entier_superieur(nombre_borne(d, "capital", "Somme prêtée", true, None, somme_max)?);
    let taux = nombre_borne(d, "taux", "Taux d'intérêt", false, None, taux_max)?;
    let malus = nombre_borne(d, "malus", "Malus par jour", false, Some(0.0), malus_max)?;
    let date_pret = date(d, "date_pret", "Date du prêt")?;
    let date_rendu = date(d, "date_rendu", "Date de rendu")?;
    let note = tronquer(texte(d.get("note")).trim(), 200);
    if date_rendu < date_pret {
        return saisie("La date de rendu doit être après la date du prêt.");
    }
    let Value::Object(p) = json!({
        "pseudo": pseudo, "capital": capital, "taux": taux, "malus": malus,
        "date_pret": date_pret, "date_rendu": date_rendu, "note": note,
    }) else { unreachable!() };
    Ok(p)
}

// ---------- État d'un prêt ----------

/// Ajoute au prêt enregistré ses montants et son statut.
///
/// Retard : compté jusqu'au remboursement (ou jusqu'à aujourd'hui s'il n'est pas remboursé) ;
/// chaque jour ajoute le malus au taux, sans dépasser le plafond du prêt.
pub fn etat(p: &Objet, aujourdhui: NaiveDate) -> Objet {
    let echeance = date_iso(chaine_de(p, "date_rendu")).unwrap_or(aujourdhui);
    // Le malus ne dépasse jamais 100 %/jour (vaut aussi pour un ancien prêt ou un prêt de Black-Pearl).
    let malus = nombre_de(p, "malus", 0.0).clamp(0.0, MALUS_MAX);
    let plafond = nombre_de(p, "plafond", PLAFOND);
    let taux = nombre_de(p, "taux", 0.0);
    let rembourse_le = p.get("rembourse_le").and_then(Value::as_str).and_then(date_iso);
    let fin = rembourse_le.unwrap_or(aujourdhui);
    let jours_retard = outils::jours_entre(echeance, fin).max(0);
    let taux_applique = taux_en_retard(taux, malus, jours_retard, plafond);
    let statut = if rembourse_le.is_some() {
        "rembourse"
    } else if jours_retard > 0 {
        "en_retard"
    } else {
        "en_cours"
    };
    let calcul = calculer_pret(nombre_de(p, "capital", 0.0), taux_applique);
    let deja_verse = p.get("deja_verse").and_then(Value::as_i64).unwrap_or(0); // versements partiels de Black-Pearl
    let reste = if statut == "rembourse" { 0 } else { (calcul.a_rembourser - deja_verse).max(0) };

    let mut e = p.clone();
    if !e.contains_key("malus") || nombre_de(p, "malus", 0.0) > MALUS_MAX {
        e.insert("malus".into(), json!(malus));
    }
    if !e.contains_key("plafond") {
        e.insert("plafond".into(), json!(PLAFOND));
    }
    e.insert("capital".into(), json!(calcul.capital));
    e.insert("taux_applique".into(), json!(taux_applique));
    e.insert("interets".into(), json!(calcul.interets));
    e.insert("a_rembourser".into(), json!(calcul.a_rembourser));
    e.insert("deja_verse".into(), json!(deja_verse));
    e.insert("reste".into(), json!(reste));
    e.insert("jours_retard".into(), json!(jours_retard));
    e.insert("statut".into(), json!(statut));
    e.insert("jours_restants".into(), json!(outils::jours_entre(aujourdhui, echeance)));
    e
}

// ---------- Actions ----------

/// Admin et banquiers : tous les prêts. Prêteurs : seulement les leurs.
pub fn peut_gerer(compte: &Objet, pret: &Objet) -> bool {
    VOIT_TOUT.contains(&comptes::role(compte)) || chaine_de(pret, "auteur") == chaine_de(compte, "id")
}

/// Tous les prêts, sans tri ni calcul (pour les badges des clients).
pub fn tous(chemin: &Path) -> Result<Vec<Objet>, Erreur> {
    let _verrou = VERROU.lock().unwrap();
    charger(chemin)
}

pub fn lister(chemin: &Path, compte: &Objet) -> Result<Value, Erreur> {
    let mut prets = {
        let _verrou = VERROU.lock().unwrap();
        charger(chemin)?
    };
    prets.sort_by(|a, b| {
        (chaine_de(b, "cree_le"), chaine_de(b, "id")).cmp(&(chaine_de(a, "cree_le"), chaine_de(a, "id")))
    });
    let jour = outils::aujourdhui();
    let admin = comptes::role(compte) == "admin";
    Ok(Value::Array(prets.iter().filter(|p| peut_gerer(compte, p)).map(|p| {
        let mut e = etat(p, jour);
        // Black-Pearl n'est connu que de l'admin : pour les autres, un prêt repris de Black-Pearl
        // est juste un prêt de l'admin, qu'ils ne peuvent pas modifier.
        if !admin && vient_de_black_pearl(p) {
            e.remove("bp_id");
            e.insert("lecture_seule".into(), json!(true));
        }
        Value::Object(e)
    }).collect()))
}

fn vient_de_black_pearl(p: &Objet) -> bool {
    p.get("bp_id").is_some_and(|v| !v.is_null())
}

/// Un prêt repris de Black-Pearl se gère dans Black-Pearl : la synchro remplacerait la modification.
fn refuser_si_black_pearl(p: &Objet, compte: &Objet) -> Result<(), Erreur> {
    if !vient_de_black_pearl(p) {
        return Ok(());
    }
    if comptes::role(compte) == "admin" {
        saisie("Ce prêt vient de Black-Pearl : modifie-le dans Black-Pearl (la synchro le mettra à jour ici).")
    } else {
        saisie("Seul l'auteur de ce prêt peut le modifier.")
    }
}

pub fn ajouter(chemin: &Path, d: &Objet, compte: &Objet, plafond: f64) -> Result<Value, Erreur> {
    let mut p = Objet::new();
    p.insert("id".into(), json!(outils::nouvel_id()));
    p.extend(saisie_pret(d, true)?);
    p.insert("plafond".into(), json!(plafond));
    p.insert("rembourse_le".into(), Value::Null);
    p.insert("auteur".into(), json!(chaine_de(compte, "id")));
    p.insert("auteur_nom".into(), json!(chaine_de(compte, "identifiant")));
    p.insert("cree_le".into(), json!(outils::maintenant()));
    let _verrou = VERROU.lock().unwrap();
    let mut prets = charger(chemin)?;
    prets.push(p.clone());
    sauver(chemin, &prets)?;
    Ok(Value::Object(etat(&p, outils::aujourdhui())))
}

/// Note le prêt comme remboursé aujourd'hui, ou annule le remboursement.
pub fn marquer_rembourse(chemin: &Path, id: &str, rembourse: bool, compte: &Objet) -> Result<Value, Erreur> {
    let _verrou = VERROU.lock().unwrap();
    let mut prets = charger(chemin)?;
    let p = prets.iter_mut()
        .find(|p| chaine_de(p, "id") == id && peut_gerer(compte, p))
        .ok_or(Erreur::Introuvable)?;
    refuser_si_black_pearl(p, compte)?;
    let valeur = if rembourse { json!(outils::aujourdhui().format("%Y-%m-%d").to_string()) } else { Value::Null };
    p.insert("rembourse_le".into(), valeur);
    let e = etat(p, outils::aujourdhui());
    sauver(chemin, &prets)?;
    Ok(Value::Object(e))
}

pub fn supprimer(chemin: &Path, id: &str, compte: &Objet) -> Result<(), Erreur> {
    let _verrou = VERROU.lock().unwrap();
    let prets = charger(chemin)?;
    if let Some(p) = prets.iter().find(|p| chaine_de(p, "id") == id && peut_gerer(compte, p)) {
        refuser_si_black_pearl(p, compte)?;
    }
    let restants: Vec<Objet> = prets.iter()
        .filter(|p| !(chaine_de(p, "id") == id && peut_gerer(compte, p)))
        .cloned()
        .collect();
    if restants.len() == prets.len() {
        return Err(Erreur::Introuvable);
    }
    sauver(chemin, &restants)
}

// ---------- Import et synchro depuis Black-Pearl ----------

/// Date à laquelle le prêt Black-Pearl est soldé, et total versé.
///
/// Un export de Black-Pearl donne « rembourse » et « date_remboursement » ; pour un fichier brut
/// (transactions.json), on refait le calcul de Black-Pearl : soldé au premier versement où le
/// cumul couvre ce qui était dû ce jour-là (malus de retard compris).
fn solde_black_pearl(brut: &Objet, p: &Objet) -> Result<(Option<String>, i64), Erreur> {
    let mut versements: Vec<(String, i64)> = Vec::new();
    if let Some(liste) = brut.get("versements").and_then(Value::as_array) {
        for v in liste {
            let Value::Object(v) = v else { return saisie("versement : format inattendu.") };
            let jour = date(v, "date", "Date du versement")?;
            let somme = entier_superieur(nombre(v, "somme", "Somme versée", true, None)?);
            versements.push((jour, somme));
        }
    }
    versements.sort();
    let total: i64 = versements.iter().map(|(_, s)| s).sum();

    if brut.contains_key("rembourse") {
        if outils::vrai(brut.get("rembourse")) {
            return Ok((Some(date(brut, "date_remboursement", "Date du remboursement")?), total));
        }
        return Ok((None, total));
    }
    let rendu = date_iso(chaine_de(p, "date_rendu")).expect("date vérifiée");
    let mut cumul = 0;
    for (jour, somme) in &versements {
        cumul += somme;
        let retard = outils::jours_entre(rendu, date_iso(jour).expect("date vérifiée")).max(0);
        let taux = taux_en_retard(nombre_de(p, "taux", 0.0), nombre_de(p, "malus", 0.0).clamp(0.0, MALUS_MAX), retard, nombre_de(p, "plafond", PLAFOND));
        if cumul >= calculer_pret(nombre_de(p, "capital", 0.0), taux).a_rembourser {
            return Ok((Some(jour.clone()), total));
        }
    }
    Ok((None, total))
}

fn horodatage(v: Option<&Value>) -> Option<String> {
    let t = texte(v);
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(&t, f).ok())
        .map(|d| d.format("%Y-%m-%dT%H:%M:%S").to_string())
}

fn depuis_black_pearl(brut: &Value, plafond: f64) -> Result<Objet, Erreur> {
    let Value::Object(brut) = brut else { return saisie("format inattendu.") };
    let id = texte(brut.get("id")).trim().to_string();
    if id.is_empty() || id.chars().count() > 64 {
        return saisie("identifiant Black-Pearl manquant.");
    }
    let mut p = saisie_pret(brut, false)?;
    p.insert("plafond".into(), json!(nombre(brut, "plafond", "Plafond", false, Some(plafond))?));
    let (rembourse_le, total_verse) = solde_black_pearl(brut, &p)?;
    if let Some(r) = &rembourse_le {
        if r.as_str() < chaine_de(&p, "date_pret") {
            return saisie("remboursement antérieur à la date du prêt.");
        }
    }
    p.insert("deja_verse".into(), json!(if rembourse_le.is_some() { 0 } else { total_verse }));
    p.insert("rembourse_le".into(), rembourse_le.map(Value::String).unwrap_or(Value::Null));
    p.insert("bp_id".into(), json!(id));
    let cree_le = horodatage(brut.get("cree_le")).unwrap_or_else(|| format!("{}T00:00:00", chaine_de(&p, "date_pret")));
    p.insert("cree_le".into(), json!(cree_le));
    Ok(p)
}

/// Ajoute les prêts d'un export JSON de Black-Pearl au compte, ou met à jour ceux déjà importés.
///
/// Un prêt est reconnu par son identifiant Black-Pearl (pour ce compte) : réimporter un export
/// plus récent ne crée pas de doublon, il reprend les changements (conditions, remboursement).
/// Tout ou rien : un prêt invalide bloque l'import.
///
/// Import à la main : rien n'est supprimé. Synchro automatique (synchro = true) : les prêts
/// importés qui ont disparu de Black-Pearl sont aussi retirés, sauf si l'export est vide
/// (par prudence : un export vide par erreur n'efface rien).
pub fn importer_black_pearl(chemin: &Path, liste: Option<&Value>, compte: &Objet, plafond: f64, synchro: bool)
    -> Result<Value, Erreur> {
    let Some(Value::Array(liste)) = liste else {
        return saisie("Import : une liste de prêts est attendue (fichier « Exporter JSON » de Black-Pearl).");
    };
    if liste.is_empty() && !synchro {
        return saisie("Import : le fichier ne contient aucun prêt.");
    }
    if liste.len() > IMPORT_MAX {
        return saisie(format!("Import : {IMPORT_MAX} prêts maximum."));
    }
    let mut propres = Vec::with_capacity(liste.len());
    for (numero, brut) in liste.iter().enumerate() {
        match depuis_black_pearl(brut, plafond) {
            Ok(p) => propres.push(p),
            Err(Erreur::Saisie(e)) => {
                let pseudo = brut.get("pseudo").map(|v| tronquer(texte(Some(v)).trim(), 40)).unwrap_or_default();
                let qui = if pseudo.is_empty() { String::new() } else { format!(" ({pseudo})") };
                return saisie(format!("Prêt n° {}{qui} : {e}", numero + 1));
            }
            Err(autre) => return Err(autre),
        }
    }

    let id_compte = chaine_de(compte, "id").to_string();
    let (mut ajoutes, mut mis_a_jour, mut inchanges, mut supprimes) = (0, 0, 0, 0);
    let _verrou = VERROU.lock().unwrap();
    let mut prets = charger(chemin)?;
    let importe_par_moi = |p: &Objet| p.get("bp_id").is_some_and(|v| !v.is_null()) && chaine_de(p, "auteur") == id_compte;

    if synchro && !propres.is_empty() {
        let presents: std::collections::HashSet<&str> = propres.iter().map(|p| chaine_de(p, "bp_id")).collect();
        let avant = prets.len();
        prets.retain(|p| !(importe_par_moi(p) && !presents.contains(chaine_de(p, "bp_id"))));
        supprimes = avant - prets.len();
    }
    for nouveau in propres {
        let bp_id = chaine_de(&nouveau, "bp_id").to_string();
        match prets.iter_mut().find(|p| importe_par_moi(p) && chaine_de(p, "bp_id") == bp_id) {
            Some(existant) => {
                let avant = existant.clone();
                for (k, v) in nouveau {
                    existant.insert(k, v);
                }
                if *existant != avant { mis_a_jour += 1 } else { inchanges += 1 }
            }
            None => {
                let mut p = Objet::new();
                p.insert("id".into(), json!(outils::nouvel_id()));
                p.extend(nouveau);
                p.insert("auteur".into(), json!(id_compte));
                p.insert("auteur_nom".into(), json!(chaine_de(compte, "identifiant")));
                prets.push(p);
                ajoutes += 1;
            }
        }
    }
    if ajoutes > 0 || mis_a_jour > 0 || supprimes > 0 {
        sauver(chemin, &prets)?;
    }
    Ok(json!({"ajoutes": ajoutes, "mis_a_jour": mis_a_jour, "inchanges": inchanges, "supprimes": supprimes}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jour(s: &str) -> NaiveDate {
        date_iso(s).unwrap()
    }

    #[test]
    fn etat_avec_malus() {
        let Value::Object(p) = json!({"capital": 1000, "taux": 10.0, "malus": 2.0, "plafond": 15.0,
            "date_pret": "2026-12-01", "date_rendu": "2026-12-10", "rembourse_le": null}) else { panic!() };
        let resume = |j| {
            let e = etat(&p, jour(j));
            (e["a_rembourser"].as_i64().unwrap(), e["statut"].as_str().unwrap().to_string())
        };
        assert_eq!(resume("2026-12-10"), (1100, "en_cours".into()));
        assert_eq!(resume("2026-12-11"), (1120, "en_retard".into()));
        assert_eq!(resume("2026-12-20"), (1150, "en_retard".into()));
        let mut r = p.clone();
        r.insert("rembourse_le".into(), json!("2026-12-12"));
        let e = etat(&r, jour("2026-12-20"));
        assert_eq!((e["a_rembourser"].as_i64(), e["statut"].as_str()), (Some(1140), Some("rembourse")));
    }

    #[test]
    fn malus_limite_a_100() {
        let Value::Object(p) = json!({"capital": 1000, "taux": 10.0, "malus": 90000.0, "plafond": 500.0,
            "date_pret": "2026-12-01", "date_rendu": "2026-12-10"}) else { panic!() };
        let e = etat(&p, jour("2026-12-11"));
        assert_eq!((e["malus"].as_f64(), e["taux_applique"].as_f64()), (Some(100.0), Some(110.0)));
        let Value::Object(d) = json!({"pseudo": "x", "capital": "10", "taux": "5", "malus": "100,5",
            "date_pret": "2026-12-01", "date_rendu": "2026-12-08"}) else { panic!() };
        assert!(matches!(saisie_pret(&d, true), Err(Erreur::Saisie(m)) if m == "Malus par jour : 100 au maximum."));
        let mut ok = d.clone();
        ok.insert("malus".into(), json!("100"));
        assert!(saisie_pret(&ok, true).is_ok());
    }

    #[test]
    fn ancien_pret_sans_malus() {
        let Value::Object(p) = json!({"capital": 100, "taux": 10, "date_pret": "2026-12-01", "date_rendu": "2026-12-10"}) else { panic!() };
        assert_eq!(etat(&p, jour("2026-12-20"))["a_rembourser"], json!(110));
    }
}
