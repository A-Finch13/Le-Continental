//! Sondages Discord pour le passage Fidèle / VIP.
//!
//! Quand un client passe « en validation », un sondage de 24 h (OUI / NON) est posté dans le salon
//! du webhook LC_DISCORD_WEBHOOK, une seule fois par niveau, en mentionnant les rôles de ROLES. Chaque minute, le serveur relit les
//! sondages en cours : dès que LC_DISCORD_VOTANTS personnes ont voté (4 par défaut) ou que le
//! sondage est terminé, la décision est appliquée sur le site : plus de OUI que de NON, le badge
//! est donné ; sinon (égalité comprise), le passage est refusé. Si l'admin a décidé entre-temps,
//! sa décision est gardée. Un sondage terminé sans aucun vote ne décide rien.
//!
//! Suivi dans data/annonces.json : { clé du client : { niveau : { message, statut, ... } } }.
//! Au premier démarrage (fichier absent), les clients déjà en validation sont notés sans sondage :
//! l'admin peut envoyer leur sondage à la main (Admin › Badges des clients).
//!
//! Discord demande HTTPS : l'envoi passe par curl (présent sur le serveur). L'adresse du webhook
//! lui est donnée par l'entrée standard, jamais en argument (elle serait visible par `ps`).

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::clients::{self, EnValidation};
use crate::outils::{self, saisie, Erreur, Objet};

const INTERVALLE: Duration = Duration::from_secs(60);

/// Rôles Discord mentionnés (et notifiés) en tête de chaque sondage : Banquier.
pub const ROLES: [&str; 1] = ["1580998315875770548"];

pub struct Discord {
    webhook: String,
    votants: u64,
    prets: PathBuf,
    badges: PathBuf,
    annonces: PathBuf,
    verrou: Mutex<()>,
    erreur: Mutex<Option<String>>,
}

pub fn question(pseudo: &str, niveau: &str) -> String {
    let nom = if niveau == "vip" { "client VIP" } else { "client fidèle" };
    format!("{pseudo} respecte les conditions de passage en tant que {nom}, validez-vous son passage en tant que {nom} ?")
}

/// 215000 -> « 215 000 ».
fn milliers(n: i64) -> String {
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

/// Texte au-dessus du sondage : le nombre de prêts et la somme totale empruntée.
pub fn details(pseudo: &str, prets: usize, emprunte: i64) -> String {
    format!("**{pseudo}** : {prets} prêt{} · {} perles empruntées au total", if prets > 1 { "s" } else { "" }, milliers(emprunte))
}

pub fn corps(client: &EnValidation) -> Value {
    let (pseudo, niveau) = (client.pseudo.as_str(), client.niveau);
    json!({
        "content": details(pseudo, client.prets, client.emprunte),
        "poll": {
            "question": {"text": question(pseudo, niveau)},
            "answers": [{"poll_media": {"text": "OUI"}}, {"poll_media": {"text": "NON"}}],
            "duration": 24,
            "allow_multiselect": false,
        },
        "allowed_mentions": {"parse": []},
    })
}

/// Ajoute la mention des rôles en tête du message ; seuls ces rôles peuvent être notifiés
/// (ni @everyone, ni un pseudo qui ressemblerait à une mention).
pub fn mentionner(corps: &mut Value) {
    let mentions: Vec<String> = ROLES.iter().map(|id| format!("<@&{id}>")).collect();
    let texte = corps["content"].as_str().unwrap_or("").to_string();
    corps["content"] = json!(format!("{}\n{texte}", mentions.join(" ")));
    corps["allowed_mentions"] = json!({"parse": [], "roles": ROLES});
}

/// Votes d'un sondage lu dans Discord : (OUI, NON, terminé).
pub fn votes(message: &Value) -> (u64, u64, bool) {
    let poll = &message["poll"];
    let id_de = |texte: &str| {
        poll["answers"].as_array().and_then(|l| {
            l.iter().find(|r| r["poll_media"]["text"] == texte).and_then(|r| r["answer_id"].as_u64())
        })
    };
    let compte = |id: Option<u64>| {
        poll["results"]["answer_counts"].as_array().and_then(|l| {
            l.iter().find(|c| id.is_some() && c["id"].as_u64() == id).and_then(|c| c["count"].as_u64())
        }).unwrap_or(0)
    };
    (compte(id_de("OUI")), compte(id_de("NON")), poll["results"]["is_finalized"] == true)
}

/// Décision une fois le sondage clos : Some(true) = OUI, Some(false) = NON, None = pas encore
/// (ou terminé sans aucun vote).
pub fn verdict(oui: u64, non: u64, termine: bool, votants: u64) -> Option<bool> {
    let total = oui + non;
    if total == 0 || (total < votants && !termine) {
        return None;
    }
    Some(oui > non)
}

/// Chaîne entre guillemets pour un fichier de configuration de curl.
fn chaine_curl(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

impl Discord {
    pub fn nouveau(webhook: &str, votants: u64, prets: PathBuf, badges: PathBuf, annonces: PathBuf) -> Result<Discord, String> {
        let webhook = webhook.trim().trim_end_matches('/');
        let valide = ["https://discord.com/api/webhooks/", "https://discordapp.com/api/webhooks/"]
            .iter()
            .any(|debut| webhook.starts_with(debut));
        if !valide || webhook.contains(['"', '\\', '\n', '?']) {
            return Err("LC_DISCORD_WEBHOOK n'est pas une adresse de webhook Discord".into());
        }
        Ok(Discord {
            webhook: webhook.to_string(),
            votants: votants.max(1),
            prets,
            badges,
            annonces,
            verrou: Mutex::new(()),
            erreur: Mutex::new(None),
        })
    }

    pub fn demarrer(&'static self) {
        thread::spawn(move || loop {
            let resultat = self.verifier();
            if let Err(e) = &resultat {
                eprintln!("Discord : {e}");
            }
            *self.erreur.lock().unwrap() = resultat.err();
            thread::sleep(INTERVALLE);
        });
    }

    /// État montré à l'admin.
    pub fn etat(&self) -> Value {
        json!({"actif": true, "votants": self.votants, "erreur": *self.erreur.lock().unwrap()})
    }

    fn charger_annonces(&self) -> Result<Objet, String> {
        match outils::lire_json(&self.annonces) {
            Ok(Some(Value::Object(o))) => Ok(clients::recle(o)),
            Ok(_) => Ok(Objet::new()),
            Err(e) => Err(format!("annonces.json illisible : {e:?}")),
        }
    }

    fn sauver_annonces(&self, annonces: &Objet) -> Result<(), String> {
        outils::ecrire_json(&self.annonces, &Value::Object(annonces.clone()), false)
            .map_err(|e| format!("annonces.json impossible à écrire : {e:?}"))
    }

    fn noter(&self, annonces: &mut Objet, client: &EnValidation, suivi: Value) -> Result<(), String> {
        let niveaux = annonces.entry(client.cle.clone()).or_insert_with(|| json!({}));
        niveaux[client.niveau] = suivi;
        self.sauver_annonces(annonces)
    }

    /// Envoie le sondage et note son message.
    fn lancer(&self, annonces: &mut Objet, client: &EnValidation) -> Result<(), String> {
        let message = self.envoyer(client)?;
        let id = message["id"].as_str().ok_or("Discord n'a pas renvoyé le message du sondage")?;
        self.noter(annonces, client, json!({
            "pseudo": client.pseudo, "message": id, "envoye_le": outils::maintenant(), "statut": "en_cours",
        }))
    }

    /// Chaque minute : relit les sondages en cours, applique les décisions, lance les nouveaux.
    fn verifier(&self) -> Result<(), String> {
        let _verrou = self.verrou.lock().unwrap();
        let premiere_fois = !self.annonces.exists();
        let mut annonces = self.charger_annonces()?;
        let liste = clients::en_validation_tous(&self.prets, &self.badges).map_err(|e| format!("{e:?}"))?;

        // Sondages en cours.
        let mut en_cours = Vec::new();
        for (cle, niveaux) in &annonces {
            for (niveau, suivi) in niveaux.as_object().into_iter().flatten() {
                if suivi["statut"] == "en_cours" {
                    if let Some(id) = suivi["message"].as_str() {
                        en_cours.push((cle.clone(), niveau.clone(), id.to_string()));
                    }
                }
            }
        }
        for (cle, niveau, id) in en_cours {
            let message = match self.lire(&id) {
                Ok(m) => m,
                Err(e) if e.contains("404") => {
                    annonces[&cle][&niveau]["statut"] = json!("supprime");
                    self.sauver_annonces(&annonces)?;
                    continue;
                }
                Err(e) => return Err(e),
            };
            let (oui, non, termine) = votes(&message);
            let suivi = &mut annonces[&cle][&niveau];
            suivi["oui"] = json!(oui);
            suivi["non"] = json!(non);
            let client = liste.iter().find(|c| c.cle == cle && c.niveau == niveau);
            let statut = match (verdict(oui, non, termine, self.votants), client) {
                (None, _) if termine => "sans_vote",
                (None, _) => continue,
                (Some(_), None) => "deja_decide", // l'admin a décidé entre-temps
                (Some(accepte), Some(c)) => {
                    let par = format!("vote Discord ({oui} OUI, {non} NON)");
                    let decision = if accepte {
                        clients::decider(&self.badges, &c.pseudo, Some(c.niveau), None, &par)
                    } else {
                        clients::decider(&self.badges, &c.pseudo, c.badge.as_deref(), Some(c.niveau), &par)
                    };
                    decision.map_err(|e| format!("{e:?}"))?;
                    crate::journal::noter(&self.prets.with_file_name("journal.jsonl"), None, "", "client.vote_discord",
                        json!({"pseudo": c.pseudo, "niveau": c.niveau, "accepte": accepte, "oui": oui, "non": non}));
                    if accepte { "accepte" } else { "refuse" }
                }
            };
            annonces[&cle][&niveau]["statut"] = json!(statut);
            self.sauver_annonces(&annonces)?;
        }

        // Nouveaux clients en validation.
        let liste = clients::en_validation_tous(&self.prets, &self.badges).map_err(|e| format!("{e:?}"))?;
        for client in &liste {
            if annonces.get(&client.cle).is_some_and(|n| n.get(client.niveau).is_some()) {
                continue;
            }
            if premiere_fois {
                self.noter(&mut annonces, client, json!({"pseudo": client.pseudo, "statut": "initial"}))?;
            } else {
                self.lancer(&mut annonces, client)?; // en cas d'échec : nouvel essai dans une minute
            }
        }
        if premiere_fois && !self.annonces.exists() {
            self.sauver_annonces(&annonces)?;
        }
        Ok(())
    }

    /// Sondage envoyé à la main par l'admin (client déjà en validation) : remplace le précédent.
    pub fn sondage_manuel(&self, d: &Objet) -> Result<Value, Erreur> {
        let cle = clients::cle(&outils::texte(d.get("pseudo")));
        let _verrou = self.verrou.lock().unwrap();
        let liste = clients::en_validation_tous(&self.prets, &self.badges)?;
        let Some(client) = liste.iter().find(|c| c.cle == cle) else {
            return saisie("Ce client n'est pas en validation.");
        };
        let mut annonces = self.charger_annonces().map_err(Erreur::Saisie)?;
        self.lancer(&mut annonces, client).map_err(Erreur::Saisie)?;
        Ok(json!({"pseudo": client.pseudo, "niveau": client.niveau}))
    }

    /// Lance curl avec sa configuration sur l'entrée standard ; renvoie ce que Discord répond.
    fn curl(&self, config: String) -> Result<Value, String> {
        let config = format!("{config}silent\nshow-error\nfail\nmax-time = 20\n");
        let mut curl = Command::new("curl")
            .args(["--config", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("curl introuvable : {e}"))?;
        curl.stdin.take().expect("entrée de curl").write_all(config.as_bytes()).map_err(|e| e.to_string())?;
        let sortie = curl.wait_with_output().map_err(|e| e.to_string())?;
        if !sortie.status.success() {
            return Err(String::from_utf8_lossy(&sortie.stderr).trim().to_string());
        }
        serde_json::from_slice(&sortie.stdout).map_err(|_| "réponse de Discord illisible".to_string())
    }

    fn poster(&self, corps: &Value) -> Result<Value, String> {
        let mut corps = corps.clone();
        mentionner(&mut corps);
        self.curl(format!(
            "url = {}\nheader = \"Content-Type: application/json\"\ndata-binary = {}\n",
            chaine_curl(&format!("{}?wait=true", self.webhook)),
            chaine_curl(&corps.to_string()),
        ))
    }

    fn envoyer(&self, client: &EnValidation) -> Result<Value, String> {
        self.poster(&corps(client)).map_err(|e| format!("envoi du sondage de {} refusé : {e}", client.pseudo))
    }

    /// Bouton « Tester Discord » : sondage d'essai d'une heure, au même format, sans suivi ni
    /// décision sur le site ; il est relu aussitôt pour vérifier que la lecture des votes marche.
    pub fn tester(&self) -> Result<Value, Erreur> {
        let essai = EnValidation {
            cle: String::new(), pseudo: "Client-Test".into(), niveau: "fidele", badge: None, prets: 5, emprunte: 60_000,
        };
        let mut corps = corps(&essai);
        corps["content"] = json!(format!("🧪 **Essai de Le-Continental, ignorez ce sondage** (aucun effet sur le site)\n{}", corps["content"].as_str().unwrap_or("")));
        corps["poll"]["duration"] = json!(1);
        let message = self.poster(&corps).map_err(|e| Erreur::Saisie(format!("Discord refuse l'envoi : {e}")))?;
        let id = message["id"].as_str().ok_or_else(|| Erreur::Saisie("Discord n'a pas renvoyé le message.".into()))?;
        let relu = self.lire(id).map_err(|e| Erreur::Saisie(format!("Sondage envoyé, mais relecture impossible : {e}")))?;
        if relu["poll"].is_null() {
            return saisie("Message envoyé, mais Discord n'a pas créé le sondage.");
        }
        Ok(json!({"ok": true}))
    }

    fn lire(&self, message: &str) -> Result<Value, String> {
        if !message.chars().all(|c| c.is_ascii_digit()) {
            return Err("identifiant de message invalide".into());
        }
        self.curl(format!("url = {}\n", chaine_curl(&format!("{}/messages/{message}", self.webhook))))
            .map_err(|e| format!("lecture du sondage {message} : {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sondage_oui_non_24h() {
        let client = EnValidation {
            cle: "barbe-noire".into(), pseudo: "Barbe-Noire".into(), niveau: "fidele", badge: None, prets: 6, emprunte: 75_000,
        };
        let c = corps(&client);
        assert_eq!(c["content"], "**Barbe-Noire** : 6 prêts · 75 000 perles empruntées au total");
        assert_eq!(milliers(1_215_000), "1 215 000");
        assert_eq!(milliers(950), "950");
        assert_eq!(c["poll"]["question"]["text"],
            "Barbe-Noire respecte les conditions de passage en tant que client fidèle, validez-vous son passage en tant que client fidèle ?");
        assert_eq!(c["poll"]["duration"], 24);
        assert_eq!(c["poll"]["answers"][1]["poll_media"]["text"], "NON");
        assert!(question("Vic", "vip").contains("en tant que client VIP, validez-vous son passage en tant que client VIP ?"));
    }

    #[test]
    fn roles_mentionnes() {
        let mut c = json!({"content": "**X** : 5 prêts"});
        mentionner(&mut c);
        assert_eq!(c["content"], "<@&1580998315875770548>\n**X** : 5 prêts");
        assert_eq!(c["allowed_mentions"], json!({"parse": [], "roles": ["1580998315875770548"]}));
    }

    #[test]
    fn lecture_des_votes() {
        let m = json!({"poll": {
            "answers": [{"answer_id": 1, "poll_media": {"text": "OUI"}}, {"answer_id": 2, "poll_media": {"text": "NON"}}],
            "results": {"is_finalized": false, "answer_counts": [{"id": 1, "count": 3, "me_voted": false}, {"id": 2, "count": 1, "me_voted": false}]},
        }});
        assert_eq!(votes(&m), (3, 1, false));
        assert_eq!(votes(&json!({"poll": {"answers": []}})), (0, 0, false));
    }

    #[test]
    fn decision_a_4_votes_ou_a_la_fin() {
        assert_eq!(verdict(2, 1, false, 4), None, "3 votes sur 4 : on attend");
        assert_eq!(verdict(3, 1, false, 4), Some(true));
        assert_eq!(verdict(2, 2, false, 4), Some(false), "égalité : refusé");
        assert_eq!(verdict(1, 0, true, 4), Some(true), "sondage terminé : la majorité décide");
        assert_eq!(verdict(0, 0, true, 4), None, "aucun vote : pas de décision");
    }

    #[test]
    fn guillemets_echappes_pour_curl() {
        assert_eq!(chaine_curl(r#"a"b\c"#), r#""a\"b\\c""#);
    }

    #[test]
    fn webhook_verifie() {
        let p = PathBuf::new;
        assert!(Discord::nouveau("https://discord.com/api/webhooks/1/abc", 4, p(), p(), p()).is_ok());
        assert!(Discord::nouveau("https://exemple.com/x", 4, p(), p(), p()).is_err());
    }
}
