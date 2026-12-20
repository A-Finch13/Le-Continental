//! Badges des clients (les joueurs à qui on prête).
//!
//! Fidèle et VIP sont donnés à la main par l'admin (un groupe de banquiers décide du passage) :
//! ils sont gardés dans data/badges.json. Dès qu'un client remplit les conditions ci-dessous, il
//! reçoit tout seul le badge « en validation » (vu par tous), jusqu'à ce que l'admin donne le
//! badge ou refuse le passage :
//!
//! - Fidèle : au moins 5 prêts et 60 000 perles empruntées au total ;
//! - VIP : au moins 20 prêts, 200 000 perles empruntées, et remboursé en moyenne au moins
//!   3 jours avant l'échéance (sur les prêts remboursés ; un retard compte en négatif).
//!
//! Automatiques : Nouveau client (aucun prêt encore remboursé) et Signalé (un prêt encore impayé
//! plus de 7 jours après l'échéance ; un client signalé n'est plus éligible).
//!
//! Tout est calculé sur tous les prêts du client, quel que soit le banquier ou le prêteur qui les
//! a faits. Un client est reconnu par son pseudo, sans tenir compte des majuscules, des espaces
//! ni des émojis ou symboles ajoutés (« Linven 🪐 » et « linven » sont le même client).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

use chrono::NaiveDate;
use serde_json::{json, Value};

use crate::comptes::{self, VOIT_TOUT};
use crate::outils::{self, chaine_de, date_iso, nombre_de, saisie, texte, Erreur, Objet};
use crate::prets;

static VERROU: Mutex<()> = Mutex::new(());
pub const BADGES: [&str; 2] = ["fidele", "vip"];

pub struct Conditions {
    pub fidele_prets: usize,
    pub fidele_montant: i64,
    pub vip_prets: usize,
    pub vip_montant: i64,
    pub vip_avance_jours: f64,
    pub signalement_jours: i64,
}

pub const CONDITIONS: Conditions = Conditions {
    fidele_prets: 5,
    fidele_montant: 60_000,
    vip_prets: 20,
    vip_montant: 200_000,
    vip_avance_jours: 3.0,
    signalement_jours: 7,
};

#[derive(Default, Debug)]
pub struct Client {
    pub pseudo: String,
    pub prets: usize,
    pub emprunte: i64,
    pub rembourses: usize,
    /// Somme des jours d'avance des prêts remboursés (négatif pour un retard).
    pub avance_totale: i64,
    pub en_retard: usize,
    pub signale: bool,
    auteurs: Vec<String>,
}

impl Client {
    pub fn avance_moyenne(&self) -> Option<f64> {
        (self.rembourses > 0).then(|| self.avance_totale as f64 / self.rembourses as f64)
    }

    pub fn eligible_fidele(&self) -> bool {
        !self.signale && self.prets >= CONDITIONS.fidele_prets && self.emprunte >= CONDITIONS.fidele_montant
    }

    pub fn eligible_vip(&self) -> bool {
        !self.signale
            && self.prets >= CONDITIONS.vip_prets
            && self.emprunte >= CONDITIONS.vip_montant
            && self.avance_moyenne().is_some_and(|a| a >= CONDITIONS.vip_avance_jours)
    }

    pub fn nouveau(&self) -> bool {
        self.rembourses == 0
    }
}

/// Clé d'un client : lettres, chiffres et « -_.' » du pseudo, en minuscules, espaces resserrés.
/// Les émojis et autres symboles ne comptent pas (si le pseudo n'a que ça, il est gardé tel quel).
/// Même règle dans assets/web/app.js (cleClient).
pub fn cle(pseudo: &str) -> String {
    let garde: String = pseudo
        .chars()
        .map(|c| if c.is_alphanumeric() || "-_.'".contains(c) { c } else { ' ' })
        .collect();
    let cle = garde.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    if cle.is_empty() { pseudo.trim().to_lowercase() } else { cle }
}

/// Remet les clés d'un fichier (badges, annonces) à la règle de `cle` (anciens pseudos avec émojis).
pub fn recle(o: Objet) -> Objet {
    let mut n = Objet::new();
    for (k, v) in o {
        n.entry(cle(&k)).or_insert(v);
    }
    n
}

/// Regroupe les prêts par client.
pub fn regrouper(prets: &[Objet], jour: NaiveDate) -> BTreeMap<String, Client> {
    let mut clients: BTreeMap<String, Client> = BTreeMap::new();
    for p in prets {
        let pseudo = chaine_de(p, "pseudo").trim();
        if pseudo.is_empty() {
            continue;
        }
        let e = prets::etat(p, jour);
        let c = clients.entry(cle(pseudo)).or_default();
        if c.pseudo.is_empty() {
            c.pseudo = pseudo.to_string();
        }
        c.prets += 1;
        c.emprunte += nombre_de(&e, "capital", 0.0) as i64;
        match chaine_de(&e, "statut") {
            "rembourse" => {
                c.rembourses += 1;
                let rendu = date_iso(chaine_de(p, "date_rendu"));
                let rembourse_le = date_iso(chaine_de(p, "rembourse_le"));
                if let (Some(rendu), Some(le)) = (rendu, rembourse_le) {
                    c.avance_totale += outils::jours_entre(le, rendu);
                }
            }
            "en_retard" => {
                c.en_retard += 1;
                if nombre_de(&e, "jours_retard", 0.0) as i64 > CONDITIONS.signalement_jours {
                    c.signale = true;
                }
            }
            _ => {}
        }
        let auteur = chaine_de(p, "auteur").to_string();
        if !c.auteurs.contains(&auteur) {
            c.auteurs.push(auteur);
        }
    }
    clients
}

// ---------- Badges donnés par l'admin (data/badges.json) ----------

fn charger_badges(chemin: &Path) -> Result<Objet, Erreur> {
    Ok(match outils::lire_json(chemin)? {
        Some(Value::Object(o)) => recle(o),
        _ => Objet::new(),
    })
}

/// Décision de l'admin pour un client : badge donné (« fidele », « vip » ou vide) et passage
/// refusé (« fidele », « vip » ou vide : le badge « en validation » de ce niveau ne s'affiche
/// plus). Réservé à l'admin (vérifié par le serveur).
pub fn attribuer(chemin: &Path, d: &Objet, compte: &Objet) -> Result<Value, Erreur> {
    let pseudo = texte(d.get("pseudo")).trim().to_string();
    if pseudo.is_empty() || pseudo.chars().count() > 40 {
        return saisie("Pseudo : 1 à 40 caractères.");
    }
    let lire = |cle: &str| -> Result<Value, Erreur> {
        let v = texte(d.get(cle));
        if v.is_empty() {
            Ok(Value::Null)
        } else if BADGES.contains(&v.as_str()) {
            Ok(json!(v))
        } else {
            saisie("Badge : fidele, vip, ou vide.")
        }
    };
    let (badge, refuse) = (lire("badge")?, lire("refuse")?);
    decider(chemin, &pseudo, badge.as_str(), refuse.as_str(), chaine_de(compte, "identifiant"))?;
    Ok(json!({"pseudo": pseudo, "badge": badge, "refuse": refuse}))
}

/// Enregistre une décision (de l'admin, ou du vote Discord).
pub fn decider(chemin: &Path, pseudo: &str, badge: Option<&str>, refuse: Option<&str>, par: &str) -> Result<(), Erreur> {
    let _verrou = VERROU.lock().unwrap();
    let mut badges = charger_badges(chemin)?;
    if badge.is_none() && refuse.is_none() {
        badges.remove(&cle(pseudo));
    } else {
        badges.insert(cle(pseudo), json!({
            "pseudo": pseudo,
            "badge": badge,
            "refuse": refuse,
            "par": par,
            "le": outils::maintenant(),
        }));
    }
    outils::copie_de_secours(chemin, 30)?;
    outils::ecrire_json(chemin, &Value::Object(badges), false)
}

/// Badge « en validation » : le client remplit les conditions d'un niveau qu'il n'a pas encore,
/// et l'admin n'a pas refusé ce passage.
pub fn en_validation(c: &Client, badge: Option<&str>, refuse: Option<&str>) -> Option<&'static str> {
    if c.eligible_vip() && badge != Some("vip") && refuse != Some("vip") {
        Some("vip")
    } else if c.eligible_fidele() && badge.is_none() && refuse.is_none() {
        Some("fidele")
    } else {
        None
    }
}

/// Badges de tous les clients, avec les seuils (pour afficher la progression).
///
/// Tout le monde voit les badges (donnés, en validation, Nouveau client, Signalé). Admin et
/// banquiers voient aussi la décision (qui, quand, refus), la progression et le détail de chaque client (nombre de prêts, total emprunté, avance
/// moyenne) ; un prêteur, le détail seulement des clients à qui il a lui-même prêté.
/// Tous les clients (y compris ceux qui ont un badge mais plus aucun prêt) et les décisions.
fn clients_et_decisions(chemin_prets: &Path, chemin_badges: &Path) -> Result<(BTreeMap<String, Client>, Objet), Erreur> {
    let tous = prets::tous(chemin_prets)?;
    let donnes = charger_badges(chemin_badges)?;
    let mut groupes = regrouper(&tous, outils::aujourdhui());
    for (cle, b) in &donnes {
        groupes.entry(cle.clone()).or_insert_with(|| Client {
            pseudo: b.get("pseudo").and_then(Value::as_str).unwrap_or(cle).to_string(),
            ..Client::default()
        });
    }
    Ok((groupes, donnes))
}

pub struct EnValidation {
    pub cle: String,
    pub pseudo: String,
    pub niveau: &'static str,
    pub badge: Option<String>,
    pub prets: usize,
    pub emprunte: i64,
}

/// Clients en validation, avec le niveau (« fidele » ou « vip ») et le badge qu'ils ont déjà.
pub fn en_validation_tous(chemin_prets: &Path, chemin_badges: &Path) -> Result<Vec<EnValidation>, Erreur> {
    let (groupes, donnes) = clients_et_decisions(chemin_prets, chemin_badges)?;
    Ok(groupes
        .into_iter()
        .filter_map(|(cle, c)| {
            let champ = |nom: &str| donnes.get(&cle).and_then(|b| b.get(nom)).and_then(Value::as_str);
            let niveau = en_validation(&c, champ("badge"), champ("refuse"))?;
            Some(EnValidation { badge: champ("badge").map(str::to_string), cle, prets: c.prets, emprunte: c.emprunte, pseudo: c.pseudo, niveau })
        })
        .collect())
}

// ---------- Identifiants Discord des clients (data/contacts.json) ----------
//
// Gérés par l'admin et les banquiers, pour les rappels envoyés aux clients (voir rappels.rs).

fn chemin_contacts(chemin_badges: &Path) -> std::path::PathBuf {
    chemin_badges.with_file_name("contacts.json")
}

/// { clé du client : { pseudo, discord_id, par, le } }
pub fn contacts(chemin_badges: &Path) -> Result<Objet, Erreur> {
    Ok(match outils::lire_json(&chemin_contacts(chemin_badges))? {
        Some(Value::Object(o)) => recle(o),
        _ => Objet::new(),
    })
}

/// Identifiant Discord d'un client (vide = retiré).
pub fn discord_de(contacts: &Objet, cle_client: &str) -> String {
    contacts.get(cle_client).and_then(|c| c.get("discord_id")).and_then(Value::as_str).unwrap_or("").to_string()
}

/// Enregistre (ou retire, si vide) l'identifiant Discord d'un client.
pub fn definir_discord(chemin_badges: &Path, d: &Objet, compte: &Objet) -> Result<Value, Erreur> {
    let pseudo = texte(d.get("pseudo")).trim().to_string();
    if pseudo.is_empty() || pseudo.chars().count() > 40 {
        return saisie("Pseudo : 1 à 40 caractères.");
    }
    let discord_id = crate::rappels::lire_id(d.get("discord_id"))?;
    let _verrou = VERROU.lock().unwrap();
    let mut tous = contacts(chemin_badges)?;
    if discord_id.is_empty() {
        tous.remove(&cle(&pseudo));
    } else {
        tous.insert(cle(&pseudo), json!({
            "pseudo": pseudo, "discord_id": discord_id, "par": chaine_de(compte, "identifiant"), "le": outils::maintenant(),
        }));
    }
    outils::ecrire_json(&chemin_contacts(chemin_badges), &Value::Object(tous), false)?;
    Ok(json!({"pseudo": pseudo, "discord_id": discord_id}))
}

pub fn lister(chemin_prets: &Path, chemin_badges: &Path, compte: &Objet) -> Result<Value, Erreur> {
    let (groupes, donnes) = clients_et_decisions(chemin_prets, chemin_badges)?;
    let carnet = contacts(chemin_badges).unwrap_or_default();
    let voit_tout = VOIT_TOUT.contains(&comptes::role(compte));
    let moi = chaine_de(compte, "id");
    let clients: serde_json::Map<String, Value> = groupes
        .into_iter()
        .map(|(cle, c)| {
            let donne = donnes.get(&cle);
            let champ = |nom: &str| donne.and_then(|b| b.get(nom)).and_then(Value::as_str);
            let (badge, refuse) = (champ("badge"), champ("refuse"));
            let mut v = json!({
                "pseudo": c.pseudo,
                "badge": badge,
                "en_validation": en_validation(&c, badge, refuse),
                "signale": c.signale,
                "nouveau": c.nouveau(),
            });
            if voit_tout {
                v["refuse"] = json!(refuse);
                v["decide_par"] = json!(champ("par"));
                v["decide_le"] = json!(champ("le"));
                v["discord_id"] = json!(discord_de(&carnet, &cle));
            }
            if voit_tout || c.auteurs.iter().any(|a| a == moi) {
                v["detail"] = json!({
                    "prets": c.prets,
                    "emprunte": c.emprunte,
                    "rembourses": c.rembourses,
                    "en_retard": c.en_retard,
                    "avance_moyenne": c.avance_moyenne(),
                });
            }
            (cle, v)
        })
        .collect();
    Ok(json!({
        "conditions": {
            "fidele_prets": CONDITIONS.fidele_prets,
            "fidele_montant": CONDITIONS.fidele_montant,
            "vip_prets": CONDITIONS.vip_prets,
            "vip_montant": CONDITIONS.vip_montant,
            "vip_avance_jours": CONDITIONS.vip_avance_jours,
            "signalement_jours": CONDITIONS.signalement_jours,
        },
        "voit_progression": voit_tout,
        "clients": clients,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emojis_ignores_dans_le_pseudo() {
        assert_eq!(cle("Linven 🪐"), "linven");
        assert_eq!(cle("  LINVEN"), "linven");
        assert_eq!(cle("🔥Barbe-Noire 🏴‍☠️"), "barbe-noire");
        assert_eq!(cle("Jean  Élie ✨ 2"), "jean élie 2");
        assert_eq!(cle("🪐"), "🪐");
        let groupes = regrouper(&[pret("Linven 🪐", 1000, "2026-01-10", None), pret("Linven", 1000, "2026-01-10", None)],
            NaiveDate::from_ymd_opt(2026, 1, 5).unwrap());
        assert_eq!(groupes.len(), 1);
        assert_eq!(groupes["linven"].prets, 2);
    }

    fn pret(pseudo: &str, capital: i64, rendu: &str, rembourse_le: Option<&str>) -> Objet {
        let Value::Object(p) = json!({"pseudo": pseudo, "capital": capital, "taux": 10, "malus": 0,
            "date_pret": "2026-01-01", "date_rendu": rendu, "rembourse_le": rembourse_le, "auteur": "a"}) else { panic!() };
        p
    }

    fn jour(s: &str) -> NaiveDate {
        date_iso(s).unwrap()
    }

    #[test]
    fn fidele_il_faut_5_prets_et_60k() {
        let mut liste: Vec<Objet> = (0..4).map(|_| pret("Bob", 20_000, "2026-02-01", Some("2026-02-01"))).collect();
        let c = &regrouper(&liste, jour("2026-12-01"))["bob"];
        assert!(!c.eligible_fidele() && !c.nouveau(), "4 prêts, 80k : pas encore fidèle");
        liste.push(pret("  BOB ", 1_000, "2026-12-20", None));
        let c = &regrouper(&liste, jour("2026-12-01"))["bob"];
        assert!(c.eligible_fidele() && !c.eligible_vip());
        assert_eq!((c.prets, c.emprunte, c.pseudo.as_str()), (5, 81_000, "Bob"));

        let petits: Vec<Objet> = (0..10).map(|_| pret("Al", 5_000, "2026-02-01", None)).collect();
        assert!(!regrouper(&petits, jour("2026-01-15"))["al"].eligible_fidele(), "10 prêts mais 50k seulement");
    }

    #[test]
    fn vip_il_faut_rembourser_en_avance() {
        let en_avance = |avance: &str| -> Vec<Objet> {
            (0..20).map(|_| pret("Vic", 10_000, "2026-02-10", Some(avance))).collect()
        };
        let c = &regrouper(&en_avance("2026-02-07"), jour("2026-12-01"))["vic"];
        assert_eq!(c.avance_moyenne(), Some(3.0));
        assert!(c.eligible_vip() && c.eligible_fidele());
        assert!(!regrouper(&en_avance("2026-02-08"), jour("2026-12-01"))["vic"].eligible_vip(), "2 jours d'avance seulement");
    }

    #[test]
    fn signale_plus_eligible() {
        let mut liste: Vec<Objet> = (0..20).map(|_| pret("Zed", 20_000, "2026-02-10", Some("2026-02-01"))).collect();
        liste.push(pret("Zed", 1_000, "2026-11-20", None));
        assert!(regrouper(&liste, jour("2026-11-27"))["zed"].eligible_vip(), "7 jours de retard : pas encore signalé");
        let c = &regrouper(&liste, jour("2026-11-28"))["zed"];
        assert!(c.signale && !c.eligible_vip() && !c.eligible_fidele());
    }
}

#[cfg(test)]
mod tests_badges {
    use super::*;

    #[test]
    fn donner_puis_retirer() {
        let dossier = std::env::temp_dir().join(format!("lc-badges-{}", outils::nouvel_id()));
        let chemin = dossier.join("badges.json");
        let Value::Object(admin) = json!({"id": "a", "identifiant": "chef", "role": "admin"}) else { panic!() };
        let d = |pseudo: &str, badge: &str| {
            let Value::Object(o) = json!({"pseudo": pseudo, "badge": badge}) else { panic!() };
            o
        };
        attribuer(&chemin, &d(" Vic ", "vip"), &admin).unwrap();
        assert_eq!(charger_badges(&chemin).unwrap()["vic"]["badge"], json!("vip"));
        assert!(attribuer(&chemin, &d("Vic", "or"), &admin).is_err());
        attribuer(&chemin, &d("VIC", ""), &admin).unwrap();
        assert!(charger_badges(&chemin).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dossier);
    }
}

#[cfg(test)]
mod tests_validation {
    use super::*;

    #[test]
    fn en_validation_jusqu_a_la_decision() {
        let fidele = Client { prets: 5, emprunte: 60_000, ..Client::default() };
        assert_eq!(en_validation(&fidele, None, None), Some("fidele"));
        assert_eq!(en_validation(&fidele, Some("fidele"), None), None, "badge donné");
        assert_eq!(en_validation(&fidele, None, Some("fidele")), None, "passage refusé");

        let vip = Client { prets: 20, emprunte: 200_000, rembourses: 2, avance_totale: 6, ..Client::default() };
        assert_eq!(en_validation(&vip, None, None), Some("vip"));
        assert_eq!(en_validation(&vip, Some("fidele"), Some("fidele")), Some("vip"), "nouvelle étape franchie");
        assert_eq!(en_validation(&vip, Some("fidele"), Some("vip")), None);
        assert_eq!(en_validation(&vip, Some("vip"), None), None);

        let signale = Client { signale: true, ..vip };
        assert_eq!(en_validation(&signale, None, None), None);
    }
}
