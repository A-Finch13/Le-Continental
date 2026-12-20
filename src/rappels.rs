//! Rappels Discord des échéances, réglés par chaque personne (onglet Menu › Réglages).
//!
//! Chaque compte choisit :
//! - s'il reçoit des rappels (désactivé par défaut) ;
//! - son identifiant Discord, pour être mentionné (sinon le message porte seulement son nom) ;
//! - quels rappels : la veille de l'échéance, le jour même, et les retards (à J+1, J+3, J+7,
//!   puis chaque semaine) ;
//! - l'heure d'envoi (10 h par défaut, heure du serveur).
//!
//! Un seul message par personne et par jour, qui regroupe tous SES prêts concernés (ceux qu'elle a
//! enregistrés ; les prêts repris de Black-Pearl sont ceux de l'admin). Le jour du dernier envoi est
//! gardé dans data/rappels.json. Le serveur n'envoie rien tant que Discord n'est pas réglé.
//! Ces récaps partent dans le salon des sondages (réservé aux banquiers et prêteurs).
//!
//! Clients : l'admin ou un banquier enregistre l'identifiant Discord d'un client (data/contacts.json).
//! Si le salon des clients est réglé (LC_DISCORD_CLIENTS), chaque client reçoit alors SON propre
//! message (veille, jour J, retards), qui ne montre que ses prêts, en mentionnant son prêteur.

use chrono::{Datelike, NaiveDate};
use serde_json::{json, Value};

use crate::outils::{chaine_de, date_iso, nombre_de, saisie, texte, vrai, Erreur, Objet};

/// Réglages de rappel d'un compte, avec leurs valeurs par défaut.
pub fn par_defaut(r: &mut Objet) {
    for (cle, v) in [
        ("rappels", json!(false)),
        ("discord_id", json!("")),
        ("rappel_veille", json!(true)),
        ("rappel_jour", json!(true)),
        ("rappel_retard", json!(true)),
        ("rappel_heure", json!(10)),
    ] {
        r.entry(cle).or_insert(v);
    }
}

/// Identifiant Discord saisi (vide accepté). Copié depuis Discord, il peut arriver sous la forme
/// d'une mention : <@123…>.
pub fn lire_id(v: Option<&Value>) -> Result<String, Erreur> {
    let brut: String = texte(v).chars().filter(|c| !c.is_whitespace()).collect();
    let id = brut.trim_start_matches("<@").trim_start_matches('!').trim_end_matches('>').to_string();
    if (!id.is_empty() && !(17..=20).contains(&id.len())) || !id.bytes().all(|b| b.is_ascii_digit()) {
        return saisie("Identifiant Discord : 17 à 20 chiffres (Discord › Paramètres › Avancés › Mode développeur, puis clic droit sur le nom › Copier l'identifiant).");
    }
    Ok(id)
}

/// Lit le formulaire « Rappels Discord ».
pub fn lire_formulaire(d: &Objet) -> Result<Objet, Erreur> {
    let discord_id = lire_id(d.get("discord_id"))?;
    let heure = texte(d.get("rappel_heure")).trim().parse::<i64>().unwrap_or(-1);
    if !(0..=23).contains(&heure) {
        return saisie("Heure des rappels : de 0 à 23.");
    }
    let mut r = Objet::new();
    r.insert("rappels".into(), json!(vrai(d.get("rappels"))));
    r.insert("discord_id".into(), json!(discord_id));
    for cle in ["rappel_veille", "rappel_jour", "rappel_retard"] {
        r.insert(cle.into(), json!(vrai(d.get(cle))));
    }
    r.insert("rappel_heure".into(), json!(heure));
    Ok(r)
}

/// Jours de retard qui déclenchent un rappel : J+1, J+3, J+7, puis chaque semaine.
pub fn retard_rappele(jours: i64) -> bool {
    matches!(jours, 1 | 3 | 7) || (jours > 7 && jours % 7 == 0)
}

const MOIS: [&str; 12] = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

pub fn date_courte(j: NaiveDate) -> String {
    format!("{} {}", j.day(), MOIS[j.month0() as usize])
}

/// 215000 -> « 215 000 ».
pub fn milliers(n: i64) -> String {
    let chiffres = n.abs().to_string();
    let mut groupes: Vec<&str> = Vec::new();
    let mut fin = chiffres.len();
    while fin > 3 {
        groupes.insert(0, &chiffres[fin - 3..fin]);
        fin -= 3;
    }
    groupes.insert(0, &chiffres[..fin]);
    format!("{}{}", if n < 0 { "-" } else { "" }, groupes.join(" "))
}

/// Un pseudo tel quel dans Discord (les * _ ~ ` | > ne deviennent pas de la mise en forme).
fn sans_mise_en_forme(s: &str) -> String {
    s.chars().flat_map(|c| if "\\*_~`|>#[]()".contains(c) { vec!['\\', c] } else { vec![c] }).collect()
}

/// Lignes du rappel du jour pour un compte : `prets` sont les états de SES prêts (prets::etat).
pub fn lignes(prets: &[Objet], r: &Objet) -> Vec<String> {
    let mut demain = Vec::new();
    let mut aujourdhui = Vec::new();
    let mut retards = Vec::new();
    for p in prets.iter().filter(|p| chaine_de(p, "statut") != "rembourse") {
        let pseudo = sans_mise_en_forme(chaine_de(p, "pseudo"));
        let reste = milliers(nombre_de(p, "reste", 0.0) as i64);
        let echeance = date_iso(chaine_de(p, "date_rendu")).map(date_courte).unwrap_or_default();
        let restants = nombre_de(p, "jours_restants", -1.0) as i64;
        let retard = nombre_de(p, "jours_retard", 0.0) as i64;
        if restants == 1 && vrai(r.get("rappel_veille")) {
            demain.push(format!("• **{pseudo}** : {reste} perles, échéance demain ({echeance})"));
        } else if restants == 0 && retard == 0 && vrai(r.get("rappel_jour")) {
            aujourdhui.push(format!("• **{pseudo}** : {reste} perles, échéance aujourd'hui"));
        } else if retard > 0 && retard_rappele(retard) && vrai(r.get("rappel_retard")) {
            let jours = if retard > 1 { "jours" } else { "jour" };
            retards.push((retard, format!("• **{pseudo}** : {reste} perles, **{retard} {jours} de retard** (échéance {echeance})")));
        }
    }
    retards.sort_by(|a, b| b.0.cmp(&a.0));
    let mut sortie = Vec::new();
    for (titre, liste) in [
        ("⏰ À rendre aujourd'hui", aujourdhui),
        ("📅 À rendre demain", demain),
        ("⚠️ En retard", retards.into_iter().map(|(_, l)| l).collect()),
    ] {
        if !liste.is_empty() {
            sortie.push(format!("__{titre}__"));
            sortie.extend(liste);
        }
    }
    sortie
}

/// Message Discord du rappel. Seule la personne concernée peut être notifiée.
pub fn message(identifiant: &str, r: &Objet, lignes: &[String], jour: NaiveDate, essai: bool) -> Value {
    let discord_id = chaine_de(r, "discord_id");
    let qui = if discord_id.is_empty() { format!("**{}**", sans_mise_en_forme(identifiant)) } else { format!("<@{discord_id}>") };
    let tete = format!("{}{qui}, tes rappels du {} :", if essai { "🧪 **Essai** · " } else { "" }, date_courte(jour));
    // Un message Discord fait 2000 caractères au plus : au-delà, on résume.
    let mut corps = tete;
    let mut restants = lignes.len();
    for l in lignes {
        if corps.chars().count() + l.chars().count() + 60 > 1900 {
            corps.push_str(&format!("\n… et {restants} ligne(s) de plus sur le site."));
            break;
        }
        corps.push('\n');
        corps.push_str(l);
        restants -= 1;
    }
    let mentions: Vec<&str> = if discord_id.is_empty() { vec![] } else { vec![discord_id] };
    json!({"content": corps, "allowed_mentions": {"parse": [], "users": mentions}})
}

// ---------- Messages aux clients ----------

/// Mention Discord, ou nom en gras si on n'a pas l'identifiant.
pub fn qui(nom: &str, discord_id: &str) -> String {
    if discord_id.is_empty() { format!("**{}**", sans_mise_en_forme(nom)) } else { format!("<@{discord_id}>") }
}

/// Lignes du message d'un client. `prets` : états de SES prêts, chacun avec la façon de nommer son
/// prêteur (mention ou nom). `tout` = relance à la main : tous les prêts pas encore remboursés.
pub fn lignes_client(prets: &[(Objet, String)], tout: bool) -> Vec<String> {
    let mut lignes: Vec<(i64, String)> = Vec::new();
    for (p, preteur) in prets.iter().filter(|(p, _)| chaine_de(p, "statut") != "rembourse") {
        let reste = milliers(nombre_de(p, "reste", 0.0) as i64);
        let echeance = date_iso(chaine_de(p, "date_rendu")).map(date_courte).unwrap_or_default();
        let restants = nombre_de(p, "jours_restants", -1.0) as i64;
        let retard = nombre_de(p, "jours_retard", 0.0) as i64;
        let malus = nombre_de(p, "malus", 0.0);
        let ligne = if retard > 0 && (tout || retard_rappele(retard)) {
            let jours = if retard > 1 { "jours" } else { "jour" };
            let hausse = if malus > 0.0 { format!(", et le taux monte de {} % par jour de retard", crate::outils::court(malus)) } else { String::new() };
            format!("• ⚠️ **{reste} perles** à rendre à {preteur} : **{retard} {jours} de retard** (échéance {echeance}){hausse}")
        } else if retard == 0 && restants == 0 {
            format!("• ⏰ **{reste} perles** à rendre à {preteur} **aujourd'hui**")
        } else if restants == 1 {
            format!("• 📅 **{reste} perles** à rendre à {preteur} **demain** ({echeance})")
        } else if tout && restants > 1 {
            format!("• **{reste} perles** à rendre à {preteur} le {echeance} (dans {restants} jours)")
        } else {
            continue;
        };
        lignes.push((restants, ligne));
    }
    lignes.sort_by_key(|(restants, _)| *restants); // les plus en retard d'abord
    lignes.into_iter().map(|(_, l)| l).collect()
}

/// Message d'un client : seuls lui et ses prêteurs (s'ils ont donné leur identifiant) sont notifiés.
pub fn message_client(client_id: &str, preteurs: &[String], lignes: &[String], manuel: bool) -> Value {
    let titre = if manuel { "rappel de tes prêts en cours" } else { "rappel de Le-Continental" };
    let mut corps = format!("<@{client_id}>, {titre} :");
    for l in lignes {
        if corps.chars().count() + l.chars().count() > 1900 {
            corps.push_str("\n…");
            break;
        }
        corps.push('\n');
        corps.push_str(l);
    }
    let mut mentions = vec![client_id.to_string()];
    mentions.extend(preteurs.iter().filter(|p| !p.is_empty() && **p != client_id).cloned());
    mentions.dedup();
    json!({"content": corps, "allowed_mentions": {"parse": [], "users": mentions}})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pret(pseudo: &str, statut: &str, restants: i64, retard: i64, reste: i64) -> Objet {
        let Value::Object(p) = json!({"pseudo": pseudo, "statut": statut, "jours_restants": restants,
            "jours_retard": retard, "reste": reste, "date_rendu": "2026-12-21"}) else { panic!() };
        p
    }

    fn reglage() -> Objet {
        let mut r = Objet::new();
        par_defaut(&mut r);
        r.insert("rappels".into(), json!(true));
        r
    }

    #[test]
    fn retards_espaces() {
        let jours: Vec<i64> = (1..=30).filter(|&j| retard_rappele(j)).collect();
        assert_eq!(jours, vec![1, 3, 7, 14, 21, 28]);
    }

    #[test]
    fn lignes_par_genre() {
        let prets = [
            pret("Linven 🪐", "en_cours", 1, 0, 28750),
            pret("Kaelis", "en_cours", 0, 0, 9000),
            pret("Barbe_Noire", "en_retard", -3, 3, 66000),
            pret("Pas encore", "en_cours", 5, 0, 100),
            pret("Retard 2 j", "en_retard", -2, 2, 100),
            pret("Fini", "rembourse", 1, 0, 0),
        ];
        let l = lignes(&prets, &reglage());
        assert_eq!(l.len(), 6, "{l:?}");
        assert!(l[0].contains("aujourd'hui") && l[1].contains("Kaelis"));
        assert!(l[3].contains("Linven 🪐") && l[3].contains("28 750") && l[3].contains("21 déc."));
        assert!(l[5].contains("Barbe\\_Noire") && l[5].contains("3 jours de retard"));

        // Rappels de la veille coupés : Linven n'apparaît plus.
        let mut r = reglage();
        r.insert("rappel_veille".into(), json!(false));
        assert!(!lignes(&prets, &r).iter().any(|x| x.contains("Linven")));
    }

    #[test]
    fn mention_seulement_de_la_personne() {
        let mut r = reglage();
        let jour = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        let m = message("sayko", &r, &["• x".into()], jour, false);
        assert_eq!(m["content"], "**sayko**, tes rappels du 20 déc. :\n• x");
        assert_eq!(m["allowed_mentions"]["users"], json!([]));
        r.insert("discord_id".into(), json!("123456789012345678"));
        let m = message("sayko", &r, &["• x".into()], jour, false);
        assert!(m["content"].as_str().unwrap().starts_with("<@123456789012345678>"));
        assert_eq!(m["allowed_mentions"], json!({"parse": [], "users": ["123456789012345678"]}));
    }

    #[test]
    fn messages_client() {
        let prets = [
            (pret("Linven", "en_cours", 1, 0, 28750), qui("Sayko", "111111111111111111")),
            (pret("Linven", "en_retard", -3, 3, 66000), qui("Gose_Em", "")),
            (pret("Linven", "en_cours", 5, 0, 1000), qui("Sayko", "111111111111111111")),
            (pret("Linven", "en_retard", -2, 2, 500), qui("Sayko", "111111111111111111")),
        ];
        let auto = lignes_client(&prets, false);
        assert_eq!(auto.len(), 2, "{auto:?}");
        assert!(auto[0].contains("3 jours de retard") && auto[0].contains("**Gose\\_Em**"));
        assert!(auto[1].contains("<@111111111111111111> **demain**"));
        let tout = lignes_client(&prets, true);
        assert_eq!(tout.len(), 4, "relance : tous les prêts pas remboursés");
        let m = message_client("222222222222222222", &["111111111111111111".into(), String::new()], &auto, false);
        assert!(m["content"].as_str().unwrap().starts_with("<@222222222222222222>, rappel de Le-Continental :\n• ⚠️"));
        assert_eq!(m["allowed_mentions"]["users"], json!(["222222222222222222", "111111111111111111"]));
    }

    #[test]
    fn formulaire() {
        let Value::Object(d) = json!({"rappels": true, "discord_id": "<@!123456789012345678>", "rappel_veille": true,
            "rappel_heure": "9"}) else { panic!() };
        let r = lire_formulaire(&d).ok().unwrap();
        assert_eq!(r["discord_id"], "123456789012345678");
        assert_eq!(r["rappel_jour"], false);
        assert_eq!(r["rappel_heure"], 9);
        let Value::Object(faux) = json!({"discord_id": "abc", "rappel_heure": "9"}) else { panic!() };
        assert!(lire_formulaire(&faux).is_err());
        let Value::Object(heure) = json!({"discord_id": "", "rappel_heure": "24"}) else { panic!() };
        assert!(lire_formulaire(&heure).is_err());
    }
}
