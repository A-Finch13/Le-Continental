//! Comptes et connexions, enregistrés dans data/comptes.json.
//!
//! Rôles :
//! - admin    : gère les comptes des banquiers et des prêteurs, voit tous les prêts.
//!              Créé seulement en ligne de commande (le-continental admin <identifiant>).
//! - banquier : voit et gère tous les prêts.
//! - preteur  : voit et gère seulement ses propres prêts.
//!
//! Une personne peut demander un compte depuis la page de connexion : il est créé « en attente »
//! et ne peut pas se connecter tant que l'admin ne l'a pas accepté. Refuser une demande la supprime.
//!
//! Mots de passe hachés en PBKDF2-SHA256 (sel aléatoire), au format
//! « pbkdf2_sha256$itérations$sel$empreinte ». Cookie de session : « id.version.expiration.signature »
//! (HMAC-SHA256 avec la clé de data/session.key). Changer le mot de passe, le rôle ou désactiver
//! un compte augmente sa version : ses sessions ouvertes ne marchent plus.
//!
//! Double authentification facultative (voir totp.rs) : clé dans « totp », dernier code utilisé
//! dans « totp_dernier ». Un nouveau mot de passe donné par l'admin (ou en ligne de commande)
//! la retire : c'est la façon de récupérer un compte dont le téléphone est perdu.

use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use serde_json::{json, Value};
use sha2::Sha256;

use crate::outils::{self, chaine_de, saisie, texte, tronquer, vrai, Erreur, Objet};
use crate::totp;

pub const ROLES: [&str; 3] = ["admin", "banquier", "preteur"];
pub const ROLES_GERES: [&str; 2] = ["banquier", "preteur"];
pub const VOIT_TOUT: [&str; 2] = ["admin", "banquier"];
pub const NOM_COOKIE: &str = "lc_session";
pub const DUREE_S: u64 = 30 * 24 * 3600; // 30 jours
const ITERATIONS: u32 = 600_000;
const MOT_DE_PASSE_MIN: usize = 8;
const DEMANDES_MAX: usize = 50; // demandes en attente au plus, contre le remplissage par des inconnus

static VERROU: Mutex<()> = Mutex::new(());

/// Connexion refusée alors que le mot de passe est bon.
pub enum Refus {
    /// L'admin n'a pas encore accepté la demande de compte.
    EnAttente,
    /// Double authentification : le code à 6 chiffres est demandé.
    CodeRequis,
    /// Double authentification : code faux ou déjà utilisé.
    CodeFaux,
}

// ---------- Mots de passe ----------

fn empreinte(mot_de_passe: &str, sel: &[u8], iterations: u32) -> Vec<u8> {
    let mut sortie = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(mot_de_passe.as_bytes(), sel, iterations, &mut sortie);
    sortie.to_vec()
}

pub fn hacher(mot_de_passe: &str) -> String {
    let sel = outils::octets_aleatoires(16);
    let e = empreinte(mot_de_passe, &sel, ITERATIONS);
    format!("pbkdf2_sha256${ITERATIONS}${}${}", outils::hex(&sel), outils::hex(&e))
}

pub fn verifier(mot_de_passe: &str, stocke: &str) -> bool {
    let morceaux: Vec<&str> = stocke.split('$').collect();
    let [_, iterations, sel, attendu] = morceaux[..] else { return false };
    let (Ok(iterations), Some(sel), Some(attendu)) =
        (iterations.parse::<u32>(), outils::depuis_hex(sel), outils::depuis_hex(attendu))
    else {
        return false;
    };
    if iterations == 0 || iterations > 10_000_000 {
        return false;
    }
    outils::egal_constant(&empreinte(mot_de_passe, &sel, iterations), &attendu)
}

/// Pour répondre aussi lentement à un identifiant inconnu qu'à un mauvais mot de passe.
fn faux_hache() -> &'static str {
    static FAUX: OnceLock<String> = OnceLock::new();
    FAUX.get_or_init(|| hacher(&outils::hex(&outils::octets_aleatoires(8))))
}

fn verifier_mot_de_passe(v: Option<&Value>) -> Result<String, Erreur> {
    let Some(Value::String(m)) = v else {
        return saisie(format!("Mot de passe : {MOT_DE_PASSE_MIN} caractères minimum."));
    };
    let n = m.chars().count();
    if n < MOT_DE_PASSE_MIN {
        return saisie(format!("Mot de passe : {MOT_DE_PASSE_MIN} caractères minimum."));
    }
    if n > 200 {
        return saisie("Mot de passe : 200 caractères maximum.");
    }
    Ok(m.clone())
}

// ---------- Fichier ----------

pub fn charger(chemin: &Path) -> Result<Vec<Objet>, Erreur> {
    Ok(match outils::lire_json(chemin)? {
        Some(Value::Array(liste)) => liste.into_iter().filter_map(|v| match v {
            Value::Object(o) => Some(o),
            _ => None,
        }).collect(),
        _ => Vec::new(),
    })
}

fn sauver(chemin: &Path, comptes: &[Objet]) -> Result<(), Erreur> {
    let valeur = Value::Array(comptes.iter().cloned().map(Value::Object).collect());
    outils::copie_de_secours(chemin, 30)?;
    outils::ecrire_json(chemin, &valeur, true)
}

pub fn role(c: &Objet) -> &str {
    chaine_de(c, "role")
}

pub fn en_attente(c: &Objet) -> bool {
    vrai(c.get("en_attente"))
}

fn actif(c: &Objet) -> bool {
    c.get("actif").and_then(Value::as_bool).unwrap_or(false)
}

/// Ce qu'on peut montrer d'un compte (jamais le mot de passe haché).
pub fn public(c: &Objet) -> Value {
    let mut o = Objet::new();
    for cle in ["id", "identifiant", "role", "actif", "en_attente", "message", "cree_le", "derniere_connexion"] {
        o.insert(cle.into(), c.get(cle).cloned().unwrap_or(Value::Null));
    }
    // Le guide de prise en main est obligatoire tant qu'il n'a pas été suivi jusqu'au bout une fois.
    o.insert("guide_fait".into(), json!(vrai(c.get("guide_fait"))));
    o.insert("totp".into(), json!(a_totp(c)));
    Value::Object(o)
}

pub fn trouver(chemin: &Path, id: &str) -> Result<Option<Objet>, Erreur> {
    Ok(charger(chemin)?.into_iter().find(|c| chaine_de(c, "id") == id))
}

pub fn trouver_par_identifiant(chemin: &Path, identifiant: &str) -> Result<Option<Objet>, Erreur> {
    let cherche = identifiant.to_lowercase();
    Ok(charger(chemin)?.into_iter().find(|c| chaine_de(c, "identifiant").to_lowercase() == cherche))
}

// ---------- Gestion des comptes ----------

fn identifiant_valide(v: Option<&Value>) -> Result<String, Erreur> {
    let t = texte(v).trim().to_string();
    let n = t.chars().count();
    if (3..=32).contains(&n) && t.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        Ok(t)
    } else {
        saisie("Identifiant : 3 à 32 caractères (lettres, chiffres, . _ -).")
    }
}

pub fn creer(chemin: &Path, identifiant: Option<&Value>, mot_de_passe: Option<&Value>, role: &str,
             en_attente: bool, message: &str) -> Result<Value, Erreur> {
    let identifiant = identifiant_valide(identifiant)?;
    if !ROLES.contains(&role) {
        return saisie("Rôle inconnu.");
    }
    let mot_de_passe = verifier_mot_de_passe(mot_de_passe)?;
    let hache = hacher(&mot_de_passe); // lent : hors du verrou
    let _verrou = VERROU.lock().unwrap();
    let mut comptes = charger(chemin)?;
    let bas = identifiant.to_lowercase();
    if comptes.iter().any(|c| chaine_de(c, "identifiant").to_lowercase() == bas) {
        return saisie("Cet identifiant est déjà pris.");
    }
    if en_attente && comptes.iter().filter(|c| en_attente_de(c)).count() >= DEMANDES_MAX {
        return saisie("Trop de demandes en attente. Réessaie plus tard.");
    }
    let Value::Object(c) = json!({
        "id": outils::nouvel_id(),
        "identifiant": identifiant,
        "role": role,
        "actif": true,
        "en_attente": en_attente,
        "message": tronquer(message.trim(), 200),
        "mot_de_passe": hache,
        "version": 1,
        "cree_le": outils::maintenant(),
        "derniere_connexion": null,
    }) else { unreachable!() };
    let reponse = public(&c);
    comptes.push(c);
    sauver(chemin, &comptes)?;
    Ok(reponse)
}

fn en_attente_de(c: &Objet) -> bool {
    en_attente(c)
}

/// Demande de compte envoyée depuis la page de connexion.
pub fn demander(chemin: &Path, d: &Objet) -> Result<Value, Erreur> {
    let role = texte(d.get("role"));
    if !ROLES_GERES.contains(&role.as_str()) {
        return saisie("Rôle : banquier ou prêteur.");
    }
    if d.get("mot_de_passe") != d.get("confirmation") {
        return saisie("Les deux mots de passe ne correspondent pas.");
    }
    creer(chemin, d.get("identifiant"), d.get("mot_de_passe"), &role, true, &texte(d.get("message")))
}

fn modifier(chemin: &Path, id: &str, action: impl FnOnce(&mut Objet) -> Result<(), Erreur>) -> Result<Value, Erreur> {
    let _verrou = VERROU.lock().unwrap();
    let mut comptes = charger(chemin)?;
    let c = comptes.iter_mut().find(|c| chaine_de(c, "id") == id).ok_or(Erreur::Introuvable)?;
    action(c)?;
    let reponse = public(c);
    sauver(chemin, &comptes)?;
    Ok(reponse)
}

fn version_suivante(c: &mut Objet) {
    let v = c.get("version").and_then(Value::as_i64).unwrap_or(1);
    c.insert("version".into(), json!(v + 1));
}

/// L'admin accepte une demande, avec le rôle demandé ou un autre.
pub fn accepter(chemin: &Path, id: &str, role: &str) -> Result<Value, Erreur> {
    if !ROLES_GERES.contains(&role) {
        return saisie("Rôle : banquier ou prêteur.");
    }
    let role = role.to_string();
    modifier(chemin, id, |c| {
        if !en_attente(c) {
            return saisie("Ce compte n'est pas une demande en attente.");
        }
        c.insert("en_attente".into(), json!(false));
        c.insert("role".into(), json!(role));
        version_suivante(c);
        Ok(())
    })
}

/// L'admin change le rôle, active/désactive ou redonne un mot de passe à un banquier ou prêteur.
pub fn modifier_par_admin(chemin: &Path, id: &str, d: &Objet) -> Result<Value, Erreur> {
    let nouveau_hache = if vrai(d.get("mot_de_passe")) {
        Some(hacher(&verifier_mot_de_passe(d.get("mot_de_passe"))?))
    } else {
        None
    };
    modifier(chemin, id, |c| {
        if !ROLES_GERES.contains(&role(c)) {
            return saisie("Ce compte ne se gère pas depuis la page.");
        }
        if let Some(r) = d.get("role") {
            let r = texte(Some(r));
            if !ROLES_GERES.contains(&r.as_str()) {
                return saisie("Rôle : banquier ou prêteur.");
            }
            c.insert("role".into(), json!(r));
        }
        if d.contains_key("actif") {
            c.insert("actif".into(), json!(vrai(d.get("actif"))));
        }
        if let Some(h) = nouveau_hache {
            c.insert("mot_de_passe".into(), json!(h));
            retirer_totp(c); // compte récupéré par l'admin : la double authentification est à refaire
        }
        version_suivante(c); // déconnecte le compte modifié
        Ok(())
    })
}

pub fn changer_mot_de_passe(chemin: &Path, id: &str, actuel: Option<&Value>, nouveau: Option<&Value>) -> Result<(), Erreur> {
    let actuel = texte(actuel);
    let stocke = trouver(chemin, id)?.ok_or(Erreur::Introuvable)?;
    if !verifier(&actuel, chaine_de(&stocke, "mot_de_passe")) {
        return saisie("Mot de passe actuel incorrect.");
    }
    let hache = hacher(&verifier_mot_de_passe(nouveau)?);
    modifier(chemin, id, |c| {
        c.insert("mot_de_passe".into(), json!(hache));
        version_suivante(c);
        Ok(())
    })?;
    Ok(())
}

/// Ligne de commande : remplace le mot de passe sans demander l'ancien.
pub fn definir_mot_de_passe(chemin: &Path, id: &str, nouveau: &str) -> Result<(), Erreur> {
    let hache = hacher(&verifier_mot_de_passe(Some(&json!(nouveau)))?);
    modifier(chemin, id, |c| {
        c.insert("mot_de_passe".into(), json!(hache));
        c.insert("actif".into(), json!(true));
        retirer_totp(c);
        version_suivante(c);
        Ok(())
    })?;
    Ok(())
}

/// Le compte a suivi le guide jusqu'au bout (ne déconnecte pas : la version ne change pas).
pub fn marquer_guide_fait(chemin: &Path, id: &str) -> Result<Value, Erreur> {
    modifier(chemin, id, |c| {
        c.insert("guide_fait".into(), json!(true));
        Ok(())
    })
}

pub fn supprimer_par_admin(chemin: &Path, id: &str) -> Result<(), Erreur> {
    let _verrou = VERROU.lock().unwrap();
    let comptes = charger(chemin)?;
    let cible = comptes.iter().find(|c| chaine_de(c, "id") == id).ok_or(Erreur::Introuvable)?;
    if !ROLES_GERES.contains(&role(cible)) {
        return saisie("Ce compte ne se gère pas depuis la page.");
    }
    let restants: Vec<Objet> = comptes.iter().filter(|c| chaine_de(c, "id") != id).cloned().collect();
    sauver(chemin, &restants)
}

// ---------- Connexion et sessions ----------

/// Le compte si l'identifiant, le mot de passe (et le code de double authentification s'il en a
/// une) sont bons et le compte actif ; Ok(None) si l'identifiant ou le mot de passe est faux.
pub fn authentifier(chemin: &Path, identifiant: Option<&Value>, mot_de_passe: Option<&Value>, code: Option<&Value>)
    -> Result<Option<Objet>, Refus> {
    let identifiant = texte(identifiant).trim().to_lowercase();
    let mot_de_passe = texte(mot_de_passe);
    let Ok(Some(c)) = trouver_par_identifiant(chemin, &identifiant) else {
        verifier(&mot_de_passe, faux_hache());
        return Ok(None);
    };
    if !verifier(&mot_de_passe, chaine_de(&c, "mot_de_passe")) {
        return Ok(None);
    }
    if en_attente(&c) {
        return Err(Refus::EnAttente); // dit seulement à qui a le bon mot de passe
    }
    if !actif(&c) {
        return Ok(None);
    }
    let id = chaine_de(&c, "id").to_string();
    let mut pas_utilise = None;
    if a_totp(&c) {
        let code = texte(code);
        if code.trim().is_empty() {
            return Err(Refus::CodeRequis);
        }
        let dernier = c.get("totp_dernier").and_then(Value::as_u64).unwrap_or(0);
        match totp::verifier(chaine_de(&c, "totp"), &code, dernier) {
            Some(pas) => pas_utilise = Some(pas),
            None => return Err(Refus::CodeFaux),
        }
    }
    let _ = modifier(chemin, &id, |c| {
        c.insert("derniere_connexion".into(), json!(outils::maintenant()));
        if let Some(pas) = pas_utilise {
            c.insert("totp_dernier".into(), json!(pas));
        }
        Ok(())
    });
    Ok(trouver(chemin, &id).ok().flatten())
}

// ---------- Double authentification et sessions ----------

fn a_totp(c: &Objet) -> bool {
    !chaine_de(c, "totp").is_empty()
}

fn retirer_totp(c: &mut Objet) {
    for cle in ["totp", "totp_dernier", "totp_attente"] {
        c.remove(cle);
    }
}

/// Première étape : une clé est créée (pas encore active) ; le compte l'ajoute dans son appli.
pub fn preparer_totp(chemin: &Path, id: &str) -> Result<Value, Erreur> {
    let cle = totp::nouvelle_cle();
    let mut identifiant = String::new();
    modifier(chemin, id, |c| {
        if a_totp(c) {
            return saisie("La double authentification est déjà active.");
        }
        identifiant = chaine_de(c, "identifiant").to_string();
        c.insert("totp_attente".into(), json!(cle));
        Ok(())
    })?;
    Ok(json!({"cle": cle, "lien": totp::lien(&cle, &identifiant)}))
}

/// Deuxième étape : un premier code donné par l'appli prouve qu'elle est bien réglée.
pub fn activer_totp(chemin: &Path, id: &str, code: Option<&Value>) -> Result<Value, Erreur> {
    modifier(chemin, id, |c| {
        let attente = chaine_de(c, "totp_attente").to_string();
        if attente.is_empty() {
            return saisie("Recommence : clique d'abord sur « Activer ».");
        }
        let Some(pas) = totp::verifier(&attente, &texte(code), 0) else {
            return saisie("Code incorrect : vérifie que l'heure du téléphone est à jour.");
        };
        c.remove("totp_attente");
        c.insert("totp".into(), json!(attente));
        c.insert("totp_dernier".into(), json!(pas));
        Ok(())
    })
}

/// Retire la double authentification : il faut le mot de passe et un code.
pub fn desactiver_totp(chemin: &Path, id: &str, mot_de_passe: Option<&Value>, code: Option<&Value>) -> Result<Value, Erreur> {
    let stocke = trouver(chemin, id)?.ok_or(Erreur::Introuvable)?;
    if !verifier(&texte(mot_de_passe), chaine_de(&stocke, "mot_de_passe")) {
        return saisie("Mot de passe incorrect.");
    }
    modifier(chemin, id, |c| {
        let dernier = c.get("totp_dernier").and_then(Value::as_u64).unwrap_or(0);
        if totp::verifier(chaine_de(c, "totp"), &texte(code), dernier).is_none() {
            return saisie("Code incorrect.");
        }
        retirer_totp(c);
        Ok(())
    })
}

/// Ferme toutes les sessions du compte (la version change) ; l'appelant redonne un jeton à la sienne.
pub fn deconnecter_partout(chemin: &Path, id: &str) -> Result<Value, Erreur> {
    modifier(chemin, id, |c| {
        version_suivante(c);
        Ok(())
    })
}

pub fn cle_session(dossier: &Path) -> std::io::Result<Vec<u8>> {
    let fichier = dossier.join("session.key");
    if !fichier.exists() {
        fs::create_dir_all(dossier)?;
        fs::write(&fichier, outils::octets_aleatoires(32))?;
        outils::rendre_prive(&fichier);
    }
    fs::read(&fichier)
}

fn signature(cle: &[u8], texte: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(cle).expect("clé HMAC");
    mac.update(texte.as_bytes());
    outils::hex(&mac.finalize().into_bytes())
}

fn secondes() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn creer_jeton(cle: &[u8], c: &Objet) -> String {
    let version = c.get("version").and_then(Value::as_i64).unwrap_or(1);
    let texte = format!("{}.{}.{}", chaine_de(c, "id"), version, secondes() + DUREE_S);
    format!("{texte}.{}", signature(cle, &texte))
}

/// Compte connecté par ce jeton, ou None (jeton faux, expiré, compte désactivé ou modifié).
pub fn compte_du_jeton(chemin: &Path, cle: &[u8], jeton: &str) -> Option<Objet> {
    let morceaux: Vec<&str> = jeton.split('.').collect();
    let [id, version, expiration, sig] = morceaux[..] else { return None };
    let texte = format!("{id}.{version}.{expiration}");
    if !outils::egal_constant(sig.as_bytes(), signature(cle, &texte).as_bytes()) {
        return None;
    }
    if expiration.parse::<u64>().ok()? < secondes() {
        return None;
    }
    let c = trouver(chemin, id).ok()??;
    let version_actuelle = c.get("version").and_then(Value::as_i64).unwrap_or(1).to_string();
    if !actif(&c) || en_attente(&c) || version_actuelle != version {
        return None;
    }
    Some(c)
}

pub fn lire_cookie<'a>(entete: &'a str, nom: &str) -> Option<&'a str> {
    entete.split(';').find_map(|morceau| {
        let (cle, valeur) = morceau.trim().split_once('=')?;
        (cle == nom).then_some(valeur)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hacher_puis_verifier() {
        let h = hacher("motdepasse-admin");
        assert!(verifier("motdepasse-admin", &h));
        assert!(!verifier("autre", &h));
    }

    #[test]
    fn cookie() {
        assert_eq!(lire_cookie("a=1; lc_session=abc.def", NOM_COOKIE), Some("abc.def"));
        assert_eq!(lire_cookie("a=1", NOM_COOKIE), None);
    }
}
