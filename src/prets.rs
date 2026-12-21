//! Enregistrement des prêts dans data/prets.json.
//!
//! Un prêt garde ses conditions (pseudo, somme, taux, malus par jour de retard, plafond, dates,
//! note), le compte qui l'a enregistré et la date à laquelle il a été remboursé. Le taux appliqué
//! (majoré par le malus en cas de retard), les montants et le statut sont recalculés à la lecture.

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

fn sauver(chemin: &Path, prets: &[Objet]) -> Result<(), Erreur> {
    outils::copie_de_secours(chemin, NB_SAUVEGARDES)?;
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
    // Versements partiels : ceux de Black-Pearl (deja_verse) et ceux notés ici (versements).
    let deja_verse = p.get("deja_verse").and_then(Value::as_i64).unwrap_or(0) + total_versements(p);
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

/// Somme des versements partiels notés sur le site.
fn total_versements(p: &Objet) -> i64 {
    p.get("versements").and_then(Value::as_array).map_or(0, |l| {
        l.iter().map(|v| v.get("montant").and_then(Value::as_i64).unwrap_or(0)).sum()
    })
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
    p.remove("rembourse_par_versement");
    let e = etat(p, outils::aujourdhui());
    sauver(chemin, &prets)?;
    Ok(Value::Object(e))
}

/// Modifie les conditions d'un prêt (pseudo, somme, taux, malus, dates, note). Le plafond, l'auteur
/// et le remboursement sont gardés. Renvoie le prêt et la liste des champs changés.
pub fn modifier(chemin: &Path, id: &str, d: &Objet, compte: &Objet) -> Result<(Value, Vec<String>), Erreur> {
    let nouveaux = saisie_pret(d, true)?;
    let _verrou = VERROU.lock().unwrap();
    let mut prets = charger(chemin)?;
    let p = prets.iter_mut()
        .find(|p| chaine_de(p, "id") == id && peut_gerer(compte, p))
        .ok_or(Erreur::Introuvable)?;
    refuser_si_black_pearl(p, compte)?;
    let changes: Vec<String> = nouveaux.iter()
        .filter(|(k, v)| !meme_valeur(p.get(k.as_str()), v))
        .map(|(k, _)| k.clone())
        .collect();
    if changes.is_empty() {
        return Ok((Value::Object(etat(p, outils::aujourdhui())), changes));
    }
    p.extend(nouveaux);
    p.insert("modifie_le".into(), json!(outils::maintenant()));
    p.insert("modifie_par".into(), json!(chaine_de(compte, "identifiant")));
    let e = etat(p, outils::aujourdhui());
    sauver(chemin, &prets)?;
    Ok((Value::Object(e), changes))
}

/// Deux valeurs égales (15 et 15.0 aussi : les anciens prêts gardent parfois des entiers).
fn meme_valeur(a: Option<&Value>, b: &Value) -> bool {
    match (a.and_then(Value::as_f64), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == Some(b),
    }
}

// ---------- Export CSV (pour Excel, LibreOffice, Google Sheets) ----------

/// Une cellule CSV : entre guillemets si besoin, et jamais lue comme une formule par le tableur
/// (un pseudo « =HYPERLINK(…) » resterait du texte).
fn cellule(v: &Value) -> String {
    let mut t = match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().map(|x| outils::court(x).replace('.', ",")).unwrap_or_default(),
        autre => autre.to_string(),
    };
    if t.starts_with(['=', '+', '-', '@', '\t', '\r']) && !matches!(v, Value::Number(_)) {
        t.insert(0, '\'');
    }
    if t.contains([';', '"', '\n', '\r']) {
        t = format!("\"{}\"", t.replace('"', "\"\""));
    }
    t
}

/// Les prêts que ce compte voit, en CSV (séparateur « ; », virgule décimale, UTF-8 avec BOM :
/// Excel en français l'ouvre directement).
pub fn exporter_csv(chemin: &Path, compte: &Objet) -> Result<String, Erreur> {
    const COLONNES: [(&str, &str); 16] = [
        ("pseudo", "Pseudo"), ("capital", "Somme prêtée"), ("taux", "Taux (%)"), ("malus", "Malus (%/jour)"),
        ("date_pret", "Prêté le"), ("date_rendu", "Échéance"), ("statut", "Statut"), ("taux_applique", "Taux appliqué (%)"),
        ("interets", "Intérêts"), ("a_rembourser", "À rembourser"), ("deja_verse", "Déjà versé"), ("reste", "Reste"),
        ("rembourse_le", "Remboursé le"), ("jours_retard", "Jours de retard"), ("auteur_nom", "Prêteur"), ("note", "Note"),
    ];
    let Value::Array(liste) = lister(chemin, compte)? else { return Ok(String::new()) };
    let mut csv = String::from("\u{feff}");
    csv.push_str(&COLONNES.iter().map(|(_, titre)| *titre).collect::<Vec<_>>().join(";"));
    csv.push_str("\r\n");
    for p in &liste {
        let ligne: Vec<String> = COLONNES.iter().map(|(cle, _)| {
            let v = p.get(*cle).cloned().unwrap_or(Value::Null);
            match (*cle, v.as_str()) {
                ("statut", Some(s)) => match s { "rembourse" => "Remboursé", "en_retard" => "En retard", _ => "En cours" }.to_string(),
                _ => cellule(&v),
            }
        }).collect();
        csv.push_str(&ligne.join(";"));
        csv.push_str("\r\n");
    }
    Ok(csv)
}

// ---------- Versements partiels ----------
//
// Le client rend une partie : le reste à payer baisse. Quand les versements couvrent tout, le prêt
// est noté remboursé à la date du dernier versement (« rembourse_par_versement »), ce qu'annule le
// retrait de ce versement.

/// Ajoute un versement {montant, le (AAAA-MM-JJ, aujourd'hui par défaut)}.
pub fn ajouter_versement(chemin: &Path, id: &str, d: &Objet, compte: &Objet) -> Result<Value, Erreur> {
    let montant = entier_superieur(nombre_borne(d, "montant", "Montant versé", true, None, SOMME_MAX)?);
    let aujourdhui = outils::aujourdhui();
    let le = match texte(d.get("le")).trim() {
        "" => aujourdhui,
        t => date_iso(t).ok_or_else(|| Erreur::Saisie("Date du versement invalide.".into()))?,
    };
    if le > aujourdhui {
        return saisie("Le versement ne peut pas être dans le futur.");
    }
    let _verrou = VERROU.lock().unwrap();
    let mut prets = charger(chemin)?;
    let p = prets.iter_mut()
        .find(|p| chaine_de(p, "id") == id && peut_gerer(compte, p))
        .ok_or(Erreur::Introuvable)?;
    refuser_si_black_pearl(p, compte)?;
    if date_iso(chaine_de(p, "date_pret")).is_some_and(|debut| le < debut) {
        return saisie("Le versement ne peut pas être avant la date du prêt.");
    }
    let avant = etat(p, aujourdhui);
    if chaine_de(&avant, "statut") == "rembourse" {
        return saisie("Ce prêt est déjà remboursé.");
    }
    let reste = nombre_de(&avant, "reste", 0.0) as i64;
    if montant > reste {
        return saisie(format!("Le versement dépasse le reste à payer ({reste}). Utilise « Marquer remboursé » s'il a tout rendu."));
    }
    let le_iso = le.format("%Y-%m-%d").to_string();
    let liste = p.entry("versements").or_insert_with(|| json!([]));
    if let Some(l) = liste.as_array_mut() {
        l.push(json!({"montant": montant, "le": le_iso, "par": chaine_de(compte, "identifiant")}));
    }
    if montant == reste {
        p.insert("rembourse_le".into(), json!(le_iso));
        p.insert("rembourse_par_versement".into(), json!(true));
    }
    let e = etat(p, aujourdhui);
    sauver(chemin, &prets)?;
    Ok(Value::Object(e))
}

/// Retire le versement n° `numero` (0 = le premier).
pub fn retirer_versement(chemin: &Path, id: &str, numero: usize, compte: &Objet) -> Result<Value, Erreur> {
    let _verrou = VERROU.lock().unwrap();
    let mut prets = charger(chemin)?;
    let p = prets.iter_mut()
        .find(|p| chaine_de(p, "id") == id && peut_gerer(compte, p))
        .ok_or(Erreur::Introuvable)?;
    refuser_si_black_pearl(p, compte)?;
    let Some(liste) = p.get_mut("versements").and_then(Value::as_array_mut) else { return Err(Erreur::Introuvable) };
    if numero >= liste.len() {
        return Err(Erreur::Introuvable);
    }
    let retire = liste.remove(numero);
    if p.remove("rembourse_par_versement").is_some() {
        p.insert("rembourse_le".into(), Value::Null); // le prêt n'est plus soldé
    }
    let mut e = etat(p, outils::aujourdhui());
    e.insert("versement_retire".into(), retire);
    sauver(chemin, &prets)?;
    Ok(Value::Object(e))
}

// ---------- Corbeille (data/corbeille.json) ----------
//
// Un prêt supprimé y reste 30 jours : son auteur, un banquier ou l'admin peut le restaurer.

const CORBEILLE_JOURS: i64 = 30;

fn chemin_corbeille(chemin: &Path) -> std::path::PathBuf {
    chemin.with_file_name("corbeille.json")
}

/// Corbeille sans les prêts supprimés depuis plus de 30 jours.
fn charger_corbeille(chemin: &Path) -> Result<Vec<Objet>, Erreur> {
    let limite = (Local::now() - chrono::Duration::days(CORBEILLE_JOURS)).format("%Y-%m-%dT%H:%M:%S").to_string();
    Ok(charger(&chemin_corbeille(chemin))?
        .into_iter()
        .filter(|p| chaine_de(p, "supprime_le") >= limite.as_str())
        .collect())
}

fn sauver_corbeille(chemin: &Path, liste: &[Objet]) -> Result<(), Erreur> {
    outils::ecrire_json(&chemin_corbeille(chemin), &Value::Array(liste.iter().cloned().map(Value::Object).collect()), false)
}

/// Met le prêt à la corbeille. Renvoie le prêt supprimé (pour le journal).
pub fn supprimer(chemin: &Path, id: &str, compte: &Objet) -> Result<Objet, Erreur> {
    let _verrou = VERROU.lock().unwrap();
    let mut prets = charger(chemin)?;
    let position = prets.iter()
        .position(|p| chaine_de(p, "id") == id && peut_gerer(compte, p))
        .ok_or(Erreur::Introuvable)?;
    refuser_si_black_pearl(&prets[position], compte)?;
    let mut retire = prets.remove(position);
    let mut corbeille = charger_corbeille(chemin)?;
    retire.insert("supprime_le".into(), json!(outils::maintenant()));
    retire.insert("supprime_par".into(), json!(chaine_de(compte, "identifiant")));
    corbeille.push(retire.clone());
    sauver_corbeille(chemin, &corbeille)?; // d'abord la corbeille : en cas d'échec, rien n'est perdu
    sauver(chemin, &prets)?;
    Ok(retire)
}

/// Prêts de la corbeille que ce compte peut voir, le plus récent en premier.
pub fn lister_corbeille(chemin: &Path, compte: &Objet) -> Result<Value, Erreur> {
    let mut liste = {
        let _verrou = VERROU.lock().unwrap();
        charger_corbeille(chemin)?
    };
    liste.sort_by(|a, b| chaine_de(b, "supprime_le").cmp(chaine_de(a, "supprime_le")));
    let jour = outils::aujourdhui();
    let admin = comptes::role(compte) == "admin";
    Ok(Value::Array(liste.iter().filter(|p| peut_gerer(compte, p)).map(|p| {
        let mut e = etat(p, jour);
        for cle in ["supprime_le", "supprime_par", "supprime_par_bp"] {
            e.insert(cle.into(), p.get(cle).cloned().unwrap_or(Value::Null));
        }
        // Black-Pearl n'est connu que de l'admin : pour les autres, un prêt de l'admin parti.
        if !admin && vient_de_black_pearl(p) {
            e.remove("bp_id");
            e.insert("supprime_par".into(), Value::Null);
            e.insert("supprime_par_bp".into(), Value::Null);
            e.insert("lecture_seule".into(), json!(true));
        }
        Value::Object(e)
    }).collect()))
}

/// Remet un prêt de la corbeille dans les prêts.
pub fn restaurer(chemin: &Path, id: &str, compte: &Objet) -> Result<Objet, Erreur> {
    let _verrou = VERROU.lock().unwrap();
    let mut corbeille = charger_corbeille(chemin)?;
    let position = corbeille.iter()
        .position(|p| chaine_de(p, "id") == id && peut_gerer(compte, p))
        .ok_or(Erreur::Introuvable)?;
    if corbeille[position].get("supprime_par_bp").is_some_and(|v| v == true) {
        return saisie(if comptes::role(compte) == "admin" {
            "Ce prêt a été supprimé dans Black-Pearl : recrée-le dans Black-Pearl, la synchro le remettra ici."
        } else {
            "Ce prêt ne peut pas être restauré ici."
        });
    }
    let mut p = corbeille.remove(position);
    p.remove("supprime_le");
    p.remove("supprime_par");
    let mut prets = charger(chemin)?;
    if !prets.iter().any(|x| chaine_de(x, "id") == id) {
        prets.push(p.clone());
    }
    sauver(chemin, &prets)?;
    sauver_corbeille(chemin, &corbeille)?;
    Ok(p)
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

    // Prêts supprimés dans Black-Pearl : mis à la corbeille (marqués), et rendus dans le résultat
    // pour le journal et l'alerte de l'admin. Un export vide ne supprime rien (Black-Pearl en panne ?).
    let mut retires: Vec<Value> = Vec::new();
    if synchro && !propres.is_empty() {
        let presents: std::collections::HashSet<String> = propres.iter().map(|p| chaine_de(p, "bp_id").to_string()).collect();
        let (gardes, partis): (Vec<Objet>, Vec<Objet>) = prets.into_iter()
            .partition(|p| !(importe_par_moi(p) && !presents.contains(chaine_de(p, "bp_id"))));
        prets = gardes;
        supprimes = partis.len();
        if !partis.is_empty() {
            let mut corbeille = charger_corbeille(chemin)?;
            let jour = outils::aujourdhui();
            for mut p in partis {
                let e = etat(&p, jour);
                retires.push(json!({"id": p["id"], "pseudo": p["pseudo"], "capital": e["capital"], "reste": e["reste"], "statut": e["statut"]}));
                p.insert("supprime_le".into(), json!(outils::maintenant()));
                p.insert("supprime_par".into(), json!("Black-Pearl"));
                p.insert("supprime_par_bp".into(), json!(true));
                corbeille.push(p);
            }
            sauver_corbeille(chemin, &corbeille)?; // d'abord la corbeille : en cas d'échec, rien n'est perdu
        }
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
    Ok(json!({"ajoutes": ajoutes, "mis_a_jour": mis_a_jour, "inchanges": inchanges, "supprimes": supprimes, "retires": retires}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn jour(s: &str) -> NaiveDate {
        date_iso(s).unwrap()
    }

    fn compte(id: &str, role: &str) -> Objet {
        let Value::Object(c) = json!({"id": id, "identifiant": id, "role": role}) else { panic!() };
        c
    }

    fn saisie(pseudo: &str, capital: i64) -> Objet {
        let Value::Object(d) = json!({"pseudo": pseudo, "capital": capital, "taux": "10", "malus": "0",
            "date_pret": "2026-12-01", "date_rendu": "2026-12-10", "note": ""}) else { panic!() };
        d
    }

    #[test]
    fn csv_sans_formule() {
        assert_eq!(cellule(&json!("=HYPERLINK(\"x\")")), "\"'=HYPERLINK(\"\"x\"\")\"");
        assert_eq!(cellule(&json!("-5 perles")), "'-5 perles");
        assert_eq!(cellule(&json!("a;b")), "\"a;b\"");
        assert_eq!(cellule(&json!(12.5)), "12,5");
        assert_eq!(cellule(&json!(-3)), "-3", "un nombre négatif reste un nombre");
        assert_eq!(cellule(&json!("Linven 🪐")), "Linven 🪐");
    }

    #[test]
    fn supprime_dans_black_pearl_va_a_la_corbeille() {
        let dossier = std::env::temp_dir().join(format!("lc-bp-{}", outils::nouvel_id()));
        let chemin = dossier.join("prets.json");
        let admin = compte("adm", "admin");
        let bp = |id: &str, pseudo: &str| json!({"id": id, "pseudo": pseudo, "capital": 1000, "taux": 10, "malus": 0,
            "date_pret": "2026-12-01", "date_rendu": "2026-12-30"});
        let r = importer_black_pearl(&chemin, Some(&json!([bp("1", "Linven"), bp("2", "Kaelis")])), &admin, 15.0, true).unwrap();
        assert_eq!(r["ajoutes"], 2);

        // Le prêt 2 disparaît de Black-Pearl.
        let r = importer_black_pearl(&chemin, Some(&json!([bp("1", "Linven")])), &admin, 15.0, true).unwrap();
        assert_eq!(r["supprimes"], 1);
        assert_eq!(r["retires"][0]["pseudo"], "Kaelis");
        assert_eq!(tous(&chemin).unwrap().len(), 1);
        let corbeille = lister_corbeille(&chemin, &admin).unwrap();
        assert_eq!(corbeille[0]["supprime_par"], "Black-Pearl");
        assert_eq!(corbeille[0]["supprime_par_bp"], true);

        // Pas de restauration (la synchro le supprimerait encore) ; un banquier ne voit pas Black-Pearl.
        let id = corbeille[0]["id"].as_str().unwrap().to_string();
        assert!(matches!(restaurer(&chemin, &id, &admin), Err(Erreur::Saisie(_))));
        let vu = lister_corbeille(&chemin, &compte("b", "banquier")).unwrap();
        assert!(vu[0]["supprime_par"].is_null() && vu[0].get("bp_id").is_none());

        // Un export vide ne supprime rien.
        let r = importer_black_pearl(&chemin, Some(&json!([])), &admin, 15.0, true).unwrap();
        assert_eq!(r["supprimes"], 0);
        assert_eq!(tous(&chemin).unwrap().len(), 1);
        let _ = fs::remove_dir_all(dossier);
    }

    #[test]
    fn versements_partiels() {
        let dossier = std::env::temp_dir().join(format!("lc-versements-{}", outils::nouvel_id()));
        let chemin = dossier.join("prets.json");
        let alice = compte("alice", "preteur");
        let mut d = saisie("Linven", 1000);
        d.insert("date_pret".into(), json!("2026-01-01"));
        d.insert("date_rendu".into(), json!("2099-01-01"));
        let id = ajouter(&chemin, &d, &alice, 15.0).unwrap()["id"].as_str().unwrap().to_string();
        let versement = |m: i64| { let Value::Object(v) = json!({"montant": m}) else { panic!() }; v };

        // 1000 + 10 % = 1100 à rendre.
        let e = ajouter_versement(&chemin, &id, &versement(400), &alice).unwrap();
        assert_eq!((e["deja_verse"].as_i64(), e["reste"].as_i64(), e["statut"].as_str()), (Some(400), Some(700), Some("en_cours")));
        assert!(ajouter_versement(&chemin, &id, &versement(701), &alice).is_err(), "plus que le reste");
        assert!(ajouter_versement(&chemin, &id, &versement(0), &alice).is_err());

        // Le dernier versement solde le prêt ; le retirer le rouvre.
        let e = ajouter_versement(&chemin, &id, &versement(700), &alice).unwrap();
        assert_eq!((e["reste"].as_i64(), e["statut"].as_str()), (Some(0), Some("rembourse")));
        assert!(ajouter_versement(&chemin, &id, &versement(1), &alice).is_err(), "déjà remboursé");
        let e = retirer_versement(&chemin, &id, 1, &alice).unwrap();
        assert_eq!((e["reste"].as_i64(), e["statut"].as_str()), (Some(700), Some("en_cours")));
        assert!(retirer_versement(&chemin, &id, 5, &alice).is_err());
        assert!(retirer_versement(&chemin, &id, 0, &compte("bob", "preteur")).is_err(), "pas son prêt");
        let _ = fs::remove_dir_all(dossier);
    }

    #[test]
    fn modifier_corbeille_et_droits() {
        let dossier = std::env::temp_dir().join(format!("lc-prets-{}", outils::nouvel_id()));
        let chemin = dossier.join("prets.json");
        let (alice, bob, banquier) = (compte("alice", "preteur"), compte("bob", "preteur"), compte("b", "banquier"));
        let p = ajouter(&chemin, &saisie("Linven", 1000), &alice, 15.0).unwrap();
        let id = p["id"].as_str().unwrap().to_string();

        // Un autre prêteur ne voit pas le prêt : ni modification ni suppression.
        assert!(matches!(modifier(&chemin, &id, &saisie("X", 5), &bob), Err(Erreur::Introuvable)));
        assert!(matches!(supprimer(&chemin, &id, &bob), Err(Erreur::Introuvable)));

        // L'auteur modifie : seuls les champs changés sont listés, le plafond est gardé.
        let (p, changes) = modifier(&chemin, &id, &saisie("Linven", 2000), &alice).unwrap();
        assert_eq!(changes, vec!["capital".to_string()]);
        assert_eq!(p["capital"], 2000);
        assert_eq!(p["plafond"], 15.0);
        assert!(modifier(&chemin, &id, &saisie("Linven", 2000), &alice).unwrap().1.is_empty());

        // Supprimé : il part dans la corbeille, visible par l'auteur et un banquier, pas par bob.
        supprimer(&chemin, &id, &alice).unwrap();
        assert_eq!(tous(&chemin).unwrap().len(), 0);
        assert_eq!(lister_corbeille(&chemin, &banquier).unwrap().as_array().unwrap().len(), 1);
        assert_eq!(lister_corbeille(&chemin, &bob).unwrap().as_array().unwrap().len(), 0);
        assert!(matches!(restaurer(&chemin, &id, &bob), Err(Erreur::Introuvable)));

        // Restauré tel quel.
        restaurer(&chemin, &id, &banquier).unwrap();
        let revenu = tous(&chemin).unwrap();
        assert_eq!(revenu.len(), 1);
        assert_eq!(chaine_de(&revenu[0], "auteur"), "alice");
        assert!(revenu[0].get("supprime_le").is_none());
        assert_eq!(lister_corbeille(&chemin, &banquier).unwrap().as_array().unwrap().len(), 0);
        let _ = fs::remove_dir_all(dossier);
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
