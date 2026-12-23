//! Synchronisation automatique depuis Black-Pearl.
//!
//! Toutes les LC_BP_INTERVALLE secondes, Le-Continental se connecte à Black-Pearl (sur le même
//! serveur), télécharge son export JSON (/api/export.json) et le range sous un compte de
//! Le-Continental (LC_BP_COMPTE, ou le compte admin) : prêts ajoutés, mis à jour, et retirés
//! s'ils ont été supprimés dans Black-Pearl. Aucun prêt ne remonte vers Black-Pearl.
//!
//! Badges : le statut des clients est le même des deux côtés, et c'est Le-Continental qui le calcule
//! (il voit les prêts de tous). Après les prêts, il reprend les décisions prises dans Black-Pearl
//! (/api/badges/decisions), puis lui envoie le statut de chaque client (/api/badges/continental).
//!
//! Réglages (variables d'environnement) :
//!   LC_BP_URL          adresse de Black-Pearl (ex : http://127.0.0.1:8790) ; vide = pas de synchro
//!   LC_BP_MOT_DE_PASSE mot de passe de Black-Pearl (BP_PASSWORD), s'il en a un
//!   LC_BP_COMPTE       identifiant du compte qui reçoit les prêts (défaut : le compte admin)
//!   LC_BP_INTERVALLE   secondes entre deux synchros (défaut 300, minimum 30)

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::clients;
use crate::comptes;
use crate::outils::{self, chaine_de, Erreur, Objet};
use crate::prets;
use crate::reglages;

const NOM_COOKIE_BP: &str = "bp_session";
const TAILLE_MAX: usize = 50 * 1024 * 1024;

enum Echec {
    MotDePasse,
    Reseau(String),
    Autre(String),
}

pub struct Synchro {
    hote: String,
    port: u16,
    mot_de_passe: String,
    identifiant_compte: String,
    pub intervalle: u64,
    fichiers: (PathBuf, PathBuf, PathBuf), // prêts, comptes, réglages
    cookie: Mutex<Option<String>>,
    en_pause: Mutex<bool>, // mot de passe refusé : on n'insiste pas (Black-Pearl bloquerait l'adresse)
    passage: Mutex<()>,
    pub etat: Mutex<Value>,
}

struct Reponse {
    statut: u16,
    cookie: String,
    corps: Vec<u8>,
}

impl Synchro {
    pub fn nouvelle(url: &str, mot_de_passe: String, identifiant_compte: String, intervalle: u64,
                    fichiers: (PathBuf, PathBuf, PathBuf)) -> Result<Synchro, String> {
        let reste = url.strip_prefix("http://").ok_or("LC_BP_URL : adresse http://hôte:port attendue.")?;
        let hote_port = reste.split('/').next().unwrap_or("");
        let (hote, port) = match hote_port.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse::<u16>().map_err(|_| "LC_BP_URL : port invalide.")?),
            None => (hote_port.to_string(), 80),
        };
        if hote.is_empty() {
            return Err("LC_BP_URL : adresse http://hôte:port attendue.".into());
        }
        let intervalle = intervalle.max(30);
        Ok(Synchro {
            hote, port, mot_de_passe, identifiant_compte, intervalle, fichiers,
            cookie: Mutex::new(None),
            en_pause: Mutex::new(false),
            passage: Mutex::new(()),
            etat: Mutex::new(json!({"active": true, "derniere": null, "ok": null, "message": "Pas encore lancée.",
                                    "resultat": null, "intervalle": intervalle, "compte": null})),
        })
    }

    // ---------- Mini client HTTP/1.0 (Black-Pearl répond en HTTP/1.0, sans découpage) ----------

    fn requete(&self, methode: &str, chemin: &str, entetes: &[(&str, &str)], corps: &[u8]) -> Result<Reponse, Echec> {
        let reseau = |e: std::io::Error| Echec::Reseau(format!("{:?}", e.kind()));
        let adresse = (self.hote.as_str(), self.port).to_socket_addrs().map_err(reseau)?
            .next().ok_or_else(|| Echec::Reseau("adresse introuvable".into()))?;
        let mut flux = TcpStream::connect_timeout(&adresse, Duration::from_secs(10)).map_err(reseau)?;
        flux.set_read_timeout(Some(Duration::from_secs(30))).map_err(reseau)?;
        let mut demande = format!("{methode} {chemin} HTTP/1.0\r\nHost: {}:{}\r\nContent-Length: {}\r\n",
                                  self.hote, self.port, corps.len());
        for (k, v) in entetes {
            demande.push_str(&format!("{k}: {v}\r\n"));
        }
        demande.push_str("\r\n");
        flux.write_all(demande.as_bytes()).map_err(reseau)?;
        flux.write_all(corps).map_err(reseau)?;
        let mut brut = Vec::new();
        flux.take(TAILLE_MAX as u64).read_to_end(&mut brut).map_err(reseau)?;

        let fin_entetes = brut.windows(4).position(|w| w == b"\r\n\r\n")
            .ok_or_else(|| Echec::Autre("réponse de Black-Pearl illisible".into()))?;
        let entetes_texte = String::from_utf8_lossy(&brut[..fin_entetes]).to_string();
        let mut lignes = entetes_texte.split("\r\n");
        let statut = lignes.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|s| s.parse().ok())
            .ok_or_else(|| Echec::Autre("réponse de Black-Pearl illisible".into()))?;
        let cookie = lignes
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case("set-cookie"))
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default();
        Ok(Reponse { statut, cookie, corps: brut[fin_entetes + 4..].to_vec() })
    }

    fn connexion(&self) -> Result<String, Echec> {
        if self.mot_de_passe.is_empty() {
            return Ok(String::new()); // Black-Pearl sans mot de passe
        }
        let corps = format!("mot_de_passe={}", encoder_formulaire(&self.mot_de_passe));
        let r = self.requete("POST", "/login", &[("Content-Type", "application/x-www-form-urlencoded")], corps.as_bytes())?;
        let premier = r.cookie.split(';').next().unwrap_or("");
        match comptes::lire_cookie(premier, NOM_COOKIE_BP) {
            Some(jeton) if !jeton.is_empty() => Ok(format!("{NOM_COOKIE_BP}={jeton}")),
            _ => Err(Echec::MotDePasse),
        }
    }

    /// Requête avec la session de Black-Pearl (reconnexion une fois si elle a expiré).
    fn avec_session(&self, methode: &str, chemin: &str, corps: &[u8]) -> Result<Reponse, Echec> {
        for essai in 0..2 {
            let cookie = {
                let mut garde = self.cookie.lock().unwrap();
                if garde.is_none() {
                    *garde = Some(self.connexion()?);
                }
                garde.clone().unwrap_or_default()
            };
            let mut entetes: Vec<(&str, &str)> = vec![("Content-Type", "application/json")];
            if !cookie.is_empty() {
                entetes.push(("Cookie", cookie.as_str()));
            }
            let r = self.requete(methode, chemin, &entetes, corps)?;
            if r.statut == 401 && essai == 0 {
                *self.cookie.lock().unwrap() = None; // session expirée : on se reconnecte une fois
                continue;
            }
            return Ok(r);
        }
        Err(Echec::Autre("Black-Pearl refuse la session.".into()))
    }

    fn export(&self) -> Result<Value, Echec> {
        let r = self.avec_session("GET", "/api/export.json", b"")?;
        if r.statut != 200 {
            return Err(Echec::Autre(format!("Black-Pearl a répondu {}.", r.statut)));
        }
        let liste: Value = serde_json::from_slice(&r.corps).map_err(|_| Echec::Autre("Export de Black-Pearl illisible.".into()))?;
        if !liste.is_array() {
            return Err(Echec::Autre("Export de Black-Pearl inattendu.".into()));
        }
        Ok(liste)
    }

    /// Met les badges en commun : reprend les décisions de Black-Pearl, puis lui envoie le statut des clients.
    fn partager_badges(&self) -> Result<(), String> {
        let lisible = |e: Echec| match e {
            Echec::MotDePasse => "mot de passe refusé".to_string(),
            Echec::Reseau(m) | Echec::Autre(m) => m,
        };
        let r = self.avec_session("GET", "/api/badges/decisions", b"").map_err(lisible)?;
        if r.statut == 404 {
            return Ok(()); // Black-Pearl d'avant le statut commun
        }
        let recu: Value = serde_json::from_slice(&r.corps).unwrap_or(Value::Null);
        let decisions = recu["decisions"].as_array().filter(|_| r.statut == 200)
            .ok_or_else(|| format!("décisions illisibles (réponse {})", r.statut))?;
        let badges = self.fichiers.0.with_file_name("badges.json");
        let compte = self.compte().map_err(lisible)?;
        let mut traitees = Vec::new();
        for d in decisions.iter().filter_map(Value::as_object) {
            match clients::reprendre_decision(&badges, d, &compte) {
                Ok(Some(v)) => crate::journal::noter(&self.fichiers.0.with_file_name("journal.jsonl"), Some(&compte), "", "client.badge", v),
                Ok(None) => {}
                Err(Erreur::Saisie(m)) => eprintln!("Décision de Black-Pearl ignorée : {m}"),
                Err(e) => return Err(format!("{e:?}")),
            }
            traitees.push(json!({"pseudo": d.get("pseudo"), "le": d.get("le")}));
        }
        let mut envoi = clients::pour_black_pearl(&self.fichiers.0, &badges).map_err(|e| format!("{e:?}"))?;
        envoi["traitees"] = json!(traitees);
        let r = self.avec_session("POST", "/api/badges/continental", envoi.to_string().as_bytes()).map_err(lisible)?;
        if r.statut == 200 { Ok(()) } else { Err(format!("Black-Pearl a répondu {}", r.statut)) }
    }

    // ---------- Synchro ----------

    fn compte(&self) -> Result<Objet, Echec> {
        let tous = comptes::charger(&self.fichiers.1).map_err(|_| Echec::Autre("comptes illisibles".into()))?;
        if !self.identifiant_compte.is_empty() {
            let bas = self.identifiant_compte.to_lowercase();
            tous.into_iter().find(|c| chaine_de(c, "identifiant").to_lowercase() == bas)
                .ok_or_else(|| Echec::Autre(format!("Compte « {} » (LC_BP_COMPTE) introuvable.", self.identifiant_compte)))
        } else {
            tous.into_iter().find(|c| comptes::role(c) == "admin")
                .ok_or_else(|| Echec::Autre("Aucun compte admin pour recevoir les prêts.".into()))
        }
    }

    fn un_passage(&self) -> Result<(Value, usize), Echec> {
        let compte = self.compte()?;
        self.etat.lock().unwrap()["compte"] = json!(chaine_de(&compte, "identifiant"));
        let liste = self.export()?;
        let total = liste.as_array().map(Vec::len).unwrap_or(0);
        let plafond = reglages::plafond(&self.fichiers.2, chaine_de(&compte, "id"));
        match prets::importer_black_pearl(&self.fichiers.0, Some(&liste), &compte, plafond, true) {
            Ok(r) => {
                // Chaque prêt supprimé dans Black-Pearl est noté dans le journal du site.
                for p in r["retires"].as_array().into_iter().flatten() {
                    crate::journal::noter(&self.fichiers.0.with_file_name("journal.jsonl"), None, "", "synchro.supprime", p.clone());
                }
                Ok((r, total))
            }
            Err(Erreur::Saisie(m)) | Err(Erreur::Fichier(m)) => Err(Echec::Autre(m)),
            Err(Erreur::Introuvable) => Err(Echec::Autre("introuvable".into())),
        }
    }

    /// Une synchro. forcer = true (bouton) réessaie même après un mot de passe refusé.
    pub fn executer(&self, forcer: bool) -> Value {
        let _passage = self.passage.lock().unwrap();
        if *self.en_pause.lock().unwrap() && !forcer {
            return self.etat.lock().unwrap().clone();
        }
        let resultat = self.un_passage();
        // Un échec du partage des badges n'annule pas la synchro des prêts, déjà faite.
        let badges = if resultat.is_ok() { self.partager_badges() } else { Ok(()) };
        let mut etat = self.etat.lock().unwrap();
        match resultat {
            Ok((mut r, total)) => {
                *self.en_pause.lock().unwrap() = false;
                r["total"] = json!(total);
                etat["ok"] = json!(true);
                etat["resultat"] = r;
                etat["message"] = json!(match badges {
                    Ok(()) => format!("{total} prêt(s) dans Black-Pearl."),
                    Err(m) => {
                        eprintln!("Badges Black-Pearl : {m}");
                        format!("{total} prêt(s) dans Black-Pearl. Badges non partagés : {m}.")
                    }
                });
            }
            Err(e) => {
                let message = match e {
                    Echec::MotDePasse => {
                        *self.en_pause.lock().unwrap() = true;
                        "Black-Pearl refuse le mot de passe (LC_BP_MOT_DE_PASSE). Synchro en pause jusqu'au prochain essai manuel.".to_string()
                    }
                    Echec::Reseau(genre) => format!("Black-Pearl injoignable ({genre})."),
                    Echec::Autre(m) => m,
                };
                eprintln!("Synchro Black-Pearl : {message}");
                etat["ok"] = json!(false);
                etat["message"] = json!(message);
            }
        }
        etat["derniere"] = json!(outils::maintenant());
        etat.clone()
    }

    /// Attend la prochaine synchro : la fin de l'intervalle, ou plus tôt si on clique sur
    /// « Synchroniser » dans Black-Pearl (requête gardée ouverte environ 20 s, puis refaite).
    fn attendre_la_suite(&self) {
        let fin = Instant::now() + Duration::from_secs(self.intervalle);
        loop {
            let reste = fin.saturating_duration_since(Instant::now());
            if reste.is_zero() {
                return;
            }
            // Mot de passe refusé : ne pas insister (Black-Pearl bloquerait l'adresse).
            if *self.en_pause.lock().unwrap() {
                return thread::sleep(reste);
            }
            let debut = Instant::now();
            match self.avec_session("GET", "/api/synchro/attente", b"") {
                Ok(r) if r.statut == 200 => {
                    let v: Value = serde_json::from_slice(&r.corps).unwrap_or(Value::Null);
                    if v["demande"] == json!(true) {
                        return;
                    }
                    // Garde-fou : jamais plus d'une requête par seconde si la réponse est immédiate.
                    if debut.elapsed() < Duration::from_secs(1) {
                        thread::sleep(Duration::from_secs(1));
                    }
                }
                Err(Echec::Reseau(_)) => thread::sleep(reste.min(Duration::from_secs(10))), // Black-Pearl redémarre ?
                _ => return thread::sleep(reste), // Black-Pearl sans ce bouton, ou mot de passe refusé
            }
        }
    }

    pub fn demarrer(&'static self) {
        thread::Builder::new()
            .name("synchro-black-pearl".into())
            .spawn(move || {
                thread::sleep(Duration::from_secs(5)); // laisse le serveur démarrer
                loop {
                    self.executer(false);
                    self.attendre_la_suite();
                }
            })
            .expect("fil de la synchro");
    }
}

fn encoder_formulaire(s: &str) -> String {
    s.bytes().map(|o| match o {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (o as char).to_string(),
        b' ' => "+".to_string(),
        _ => format!("%{o:02X}"),
    }).collect()
}
