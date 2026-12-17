//! Serveur web : API JSON, connexion par cookie, fichiers de la page (intégrés au programme).

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response};

use crate::clients;
use crate::comptes::{self, DemandeEnAttente};
use crate::discord::Discord;
use crate::outils::{chaine_de, texte, vrai, Erreur, Objet};
use crate::prets;
use crate::reglages;
use crate::synchro::Synchro;

const TAILLE_MAX_JSON: usize = 100_000;
const TAILLE_MAX_IMPORT: usize = 5 * 1024 * 1024; // un export de Black-Pearl peut contenir des milliers de prêts

/// Pages accessibles sans être connecté.
/// Fichiers servis sans connexion : la page de connexion, et ce qu'il faut pour installer l'app web
/// (manifeste, icônes, service worker, page « Hors ligne »), que le navigateur demande sans cookie.
const LIBRES: [&str; 14] = [
    "/login.html", "/login.js", "/style.css",
    "/manifest.webmanifest", "/sw.js", "/pwa.js", "/hors-ligne.html", "/hors-ligne.js",
    "/icone.svg", "/icone-180.png", "/icone-192.png", "/icone-512.png", "/favicon.ico", "/apple-touch-icon.png",
];

pub struct Config {
    pub prets: PathBuf,
    pub comptes: PathBuf,
    pub reglages: PathBuf,
    pub badges: PathBuf,
    pub cle_session: Vec<u8>,
    pub derriere_proxy: bool,
    pub synchro: Option<&'static Synchro>,
    pub discord: Option<&'static Discord>,
}

// ---------- Anti-devinette ----------

/// Après 5 échecs de connexion en 15 min, une adresse attend 15 min ; 3 demandes de compte par heure.
struct Limites {
    echecs: HashMap<String, Vec<Instant>>,
    demandes: HashMap<String, Vec<Instant>>,
}

static LIMITES: Mutex<Option<Limites>> = Mutex::new(None);

fn bloque(demandes: bool, ip: &str) -> bool {
    let (maximum, fenetre) = if demandes { (3, 3600) } else { (5, 15 * 60) };
    let mut garde = LIMITES.lock().unwrap();
    let l = garde.get_or_insert_with(|| Limites { echecs: HashMap::new(), demandes: HashMap::new() });
    let journal = if demandes { &mut l.demandes } else { &mut l.echecs };
    let recents = journal.entry(ip.to_string()).or_default();
    recents.retain(|t| t.elapsed() < Duration::from_secs(fenetre));
    let n = recents.len();
    if n == 0 {
        journal.remove(ip);
    }
    n >= maximum
}

fn noter(demandes: bool, ip: &str) {
    let mut garde = LIMITES.lock().unwrap();
    let l = garde.get_or_insert_with(|| Limites { echecs: HashMap::new(), demandes: HashMap::new() });
    let journal = if demandes { &mut l.demandes } else { &mut l.echecs };
    journal.entry(ip.to_string()).or_default().push(Instant::now());
}

// ---------- Réponses ----------

type Rep = Response<Cursor<Vec<u8>>>;

fn entete(nom: &str, valeur: &str) -> Header {
    Header::from_bytes(nom.as_bytes(), valeur.as_bytes()).expect("en-tête HTTP")
}

fn securiser(r: Rep) -> Rep {
    r.with_header(entete("X-Content-Type-Options", "nosniff"))
        .with_header(entete("X-Frame-Options", "DENY"))
        .with_header(entete("Content-Security-Policy", "default-src 'self'; frame-ancestors 'none'"))
}

fn json_rep(code: u16, valeur: &Value, cookie: Option<String>) -> Rep {
    let mut r = Response::from_data(serde_json::to_vec(valeur).unwrap_or_default())
        .with_status_code(code)
        .with_header(entete("Content-Type", "application/json; charset=utf-8"))
        .with_header(entete("Cache-Control", "no-store"));
    if let Some(c) = cookie {
        r = r.with_header(entete("Set-Cookie", &c));
    }
    securiser(r)
}

fn erreur(code: u16, message: &str) -> Rep {
    json_rep(code, &json!({"erreur": message}), None)
}

fn rediriger(cible: &str) -> Rep {
    securiser(Response::from_data(Vec::new()).with_status_code(302).with_header(entete("Location", cible)))
}

fn executer(code: u16, resultat: Result<Value, Erreur>) -> Rep {
    match resultat {
        Ok(v) => json_rep(code, &v, None),
        Err(Erreur::Saisie(m)) => erreur(400, &m),
        Err(Erreur::Introuvable) => erreur(404, "Introuvable."),
        Err(Erreur::Fichier(m)) => {
            eprintln!("Erreur de fichier : {m}");
            erreur(500, "Erreur du serveur (fichier de données).")
        }
    }
}

fn ok() -> Result<Value, Erreur> {
    Ok(json!({"ok": true}))
}

// ---------- Fichiers de la page ----------

fn fichier_web(chemin: &str) -> Option<(&'static [u8], &'static str)> {
    Some(match chemin {
        "/" | "/index.html" => (include_bytes!("../assets/web/index.html"), "text/html; charset=utf-8"),
        "/login.html" => (include_bytes!("../assets/web/login.html"), "text/html; charset=utf-8"),
        "/app.js" => (include_bytes!("../assets/web/app.js"), "text/javascript; charset=utf-8"),
        "/login.js" => (include_bytes!("../assets/web/login.js"), "text/javascript; charset=utf-8"),
        "/style.css" => (include_bytes!("../assets/web/style.css"), "text/css; charset=utf-8"),
        // App web (installable sur l'écran d'accueil)
        "/manifest.webmanifest" => (include_bytes!("../assets/web/manifest.webmanifest"), "application/manifest+json; charset=utf-8"),
        "/sw.js" => (include_bytes!("../assets/web/sw.js"), "text/javascript; charset=utf-8"),
        "/pwa.js" => (include_bytes!("../assets/web/pwa.js"), "text/javascript; charset=utf-8"),
        "/hors-ligne.html" => (include_bytes!("../assets/web/hors-ligne.html"), "text/html; charset=utf-8"),
        "/hors-ligne.js" => (include_bytes!("../assets/web/hors-ligne.js"), "text/javascript; charset=utf-8"),
        "/icone.svg" => (include_bytes!("../assets/web/icone.svg"), "image/svg+xml"),
        "/icone-180.png" | "/apple-touch-icon.png" => (include_bytes!("../assets/web/icone-180.png"), "image/png"),
        "/icone-192.png" | "/favicon.ico" => (include_bytes!("../assets/web/icone-192.png"), "image/png"),
        "/icone-512.png" => (include_bytes!("../assets/web/icone-512.png"), "image/png"),
        _ => return None,
    })
}

fn servir_fichier(chemin: &str) -> Rep {
    match fichier_web(chemin) {
        Some((octets, type_mime)) => securiser(
            Response::from_data(octets.to_vec())
                .with_header(entete("Content-Type", type_mime))
                .with_header(entete("Cache-Control", "no-cache")), // revalidé à chaque chargement
        ),
        None => securiser(Response::from_data(b"Introuvable.".to_vec()).with_status_code(404)
            .with_header(entete("Content-Type", "text/plain; charset=utf-8"))),
    }
}

// ---------- Requête ----------

struct Contexte<'a> {
    cfg: &'a Config,
    chemin: String,
    ip: String,
    cookie_https: bool,
    entete_cookie: String,
    content_type: String,
}

impl Contexte<'_> {
    fn cookie(&self, valeur: &str, duree: u64) -> String {
        let securise = if self.cookie_https { "; Secure" } else { "" };
        format!("{}={valeur}; Path=/; Max-Age={duree}; HttpOnly; SameSite=Strict{securise}", comptes::NOM_COOKIE)
    }

    fn compte(&self) -> Option<Objet> {
        let jeton = comptes::lire_cookie(&self.entete_cookie, comptes::NOM_COOKIE)?;
        comptes::compte_du_jeton(&self.cfg.comptes, &self.cfg.cle_session, jeton)
    }

    /// Compte connecté ; sinon répond 401 (API) ou renvoie vers la connexion (pages).
    fn connecte(&self) -> Result<Objet, Rep> {
        self.compte().ok_or_else(|| {
            if self.chemin.starts_with("/api/") {
                erreur(401, "Connexion nécessaire.")
            } else {
                rediriger("/login.html")
            }
        })
    }
}

fn entete_de(req: &Request, nom: &str) -> String {
    req.headers().iter().find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(nom)).map(|h| h.value.as_str().to_string()).unwrap_or_default()
}

pub fn traiter(cfg: &Config, mut req: Request) {
    let chemin = req.url().split('?').next().unwrap_or("/").to_string();
    let pair = req.remote_addr().map(|a| a.ip().to_string()).unwrap_or_default();
    let depuis_proxy = cfg.derriere_proxy && (pair == "127.0.0.1" || pair == "::1");
    // Derrière le proxy local (Tailscale Funnel), l'adresse du visiteur est la DERNIÈRE de
    // X-Forwarded-For : celle que le proxy a ajoutée lui-même (les précédentes peuvent être inventées).
    let ip = if depuis_proxy {
        entete_de(&req, "X-Forwarded-For").split(',').map(str::trim).filter(|s| !s.is_empty()).last()
            .map(str::to_string).unwrap_or(pair)
    } else {
        pair
    };
    let ctx = Contexte {
        cfg,
        cookie_https: depuis_proxy && entete_de(&req, "X-Forwarded-Proto") == "https",
        entete_cookie: entete_de(&req, "Cookie"),
        content_type: entete_de(&req, "Content-Type"),
        chemin,
        ip,
    };
    let reponse = match req.method() {
        Method::Get => get(&ctx),
        Method::Post => {
            let maximum = if ctx.chemin == "/api/import/black-pearl" { TAILLE_MAX_IMPORT } else { TAILLE_MAX_JSON };
            let corps = lire_corps(&mut req, maximum);
            post(&ctx, corps)
        }
        Method::Delete => delete(&ctx),
        _ => erreur(405, "Méthode non prise en charge."),
    };
    let _ = req.respond(reponse);
}

fn lire_corps(req: &mut Request, maximum: usize) -> Option<Vec<u8>> {
    if req.body_length().unwrap_or(0) > maximum {
        return None;
    }
    let mut corps = Vec::new();
    req.as_reader().take(maximum as u64 + 1).read_to_end(&mut corps).ok()?;
    (corps.len() <= maximum).then_some(corps)
}

// ---------- GET ----------

fn get(ctx: &Contexte) -> Rep {
    if LIBRES.contains(&ctx.chemin.as_str()) {
        return servir_fichier(&ctx.chemin);
    }
    let c = match ctx.connecte() {
        Ok(c) => c,
        Err(r) => return r,
    };
    match ctx.chemin.as_str() {
        "/api/moi" => json_rep(200, &comptes::public(&c), None),
        "/api/prets" => executer(200, prets::lister(&ctx.cfg.prets, &c)),
        "/api/clients" => executer(200, clients::lister(&ctx.cfg.prets, &ctx.cfg.badges, &c).map(|mut v| {
            if comptes::role(&c) == "admin" {
                v["discord"] = ctx.cfg.discord.map_or(json!({"actif": false}), Discord::etat);
            }
            v
        })),
        "/api/reglages" => json_rep(200, &Value::Object(reglages::charger(&ctx.cfg.reglages, chaine_de(&c, "id"))), None),
        "/api/synchro" => json_rep(200, &etat_synchro(ctx.cfg, &c), None),
        "/api/comptes" => {
            if comptes::role(&c) != "admin" {
                return erreur(403, "Réservé à l'admin.");
            }
            executer(200, comptes::charger(&ctx.cfg.comptes).map(|l| Value::Array(l.iter().map(comptes::public).collect())))
        }
        autre if autre.starts_with("/api/") => erreur(404, "Adresse inconnue."),
        autre => servir_fichier(autre),
    }
}

/// État de la synchro : montré à l'admin seulement (les autres ne connaissent pas Black-Pearl).
fn etat_synchro(cfg: &Config, c: &Objet) -> Value {
    let Some(s) = cfg.synchro else { return json!({"active": false}) };
    if comptes::role(c) != "admin" {
        return json!({"active": false});
    }
    let mut etat = s.etat.lock().unwrap().clone();
    etat["peut_lancer"] = json!(true);
    etat
}

// ---------- POST ----------

/// /api/<nom>/<id>[/<suite>] -> (id, suite)
fn route<'a>(chemin: &'a str, prefixe: &str) -> Option<(&'a str, Option<&'a str>)> {
    let reste = chemin.strip_prefix(prefixe)?;
    let (id, suite) = match reste.split_once('/') {
        Some((id, s)) => (id, Some(s)),
        None => (reste, None),
    };
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).then_some((id, suite))
}

fn post(ctx: &Contexte, corps: Option<Vec<u8>>) -> Rep {
    // Refuse ce qui n'est pas du JSON : un formulaire d'un autre site ne peut pas en envoyer.
    if ctx.content_type.split(';').next().unwrap_or("").trim() != "application/json" {
        return erreur(415, "JSON attendu.");
    }
    let donnees: Objet = match corps.and_then(|c| {
        if c.is_empty() { Some(Value::Object(Objet::new())) } else { serde_json::from_slice::<Value>(&c).ok() }
    }) {
        Some(Value::Object(o)) => o,
        _ => return erreur(400, "Données illisibles ou fichier trop gros (5 Mo maximum)."),
    };
    let cfg = ctx.cfg;

    match ctx.chemin.as_str() {
        "/api/connexion" => return connexion(ctx, &donnees),
        "/api/deconnexion" => return json_rep(200, &json!({"ok": true}), Some(ctx.cookie("", 0))),
        "/api/demande" => return demande(ctx, &donnees),
        _ => {}
    }
    let c = match ctx.connecte() {
        Ok(c) => c,
        Err(r) => return r,
    };
    let id_compte = chaine_de(&c, "id").to_string();
    let admin = comptes::role(&c) == "admin";

    match ctx.chemin.as_str() {
        "/api/moi/mot-de-passe" => {
            match comptes::changer_mot_de_passe(&cfg.comptes, &id_compte, donnees.get("actuel"), donnees.get("nouveau")) {
                Ok(()) => {}
                Err(Erreur::Saisie(m)) => return erreur(400, &m),
                Err(e) => return executer(200, Err(e)),
            }
            // Les autres sessions sont fermées ; celle-ci reçoit un jeton neuf.
            return match comptes::trouver(&cfg.comptes, &id_compte) {
                Ok(Some(nouveau)) => {
                    let jeton = comptes::creer_jeton(&cfg.cle_session, &nouveau);
                    json_rep(200, &json!({"ok": true}), Some(ctx.cookie(&jeton, comptes::DUREE_S)))
                }
                _ => erreur(500, "Erreur du serveur."),
            };
        }
        "/api/moi/guide" => return executer(200, comptes::marquer_guide_fait(&cfg.comptes, &id_compte)),
        "/api/prets" => {
            let plafond = reglages::plafond(&cfg.reglages, &id_compte);
            return executer(201, prets::ajouter(&cfg.prets, &donnees, &c, plafond));
        }
        "/api/reglages" => return executer(200, reglages::sauver(&cfg.reglages, &id_compte, &donnees)),
        "/api/synchro" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            let Some(s) = cfg.synchro else { return erreur(400, "Synchro Black-Pearl non configurée.") };
            s.executer(true);
            return json_rep(200, &etat_synchro(cfg, &c), None);
        }
        "/api/import/black-pearl" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            let plafond = reglages::plafond(&cfg.reglages, &id_compte);
            return executer(200, prets::importer_black_pearl(&cfg.prets, donnees.get("prets"), &c, plafond, false));
        }
        "/api/discord/test" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            let Some(d) = cfg.discord else { return erreur(400, "Discord n'est pas réglé sur le serveur (LC_DISCORD_WEBHOOK).") };
            return executer(200, d.tester());
        }
        "/api/clients/sondage" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            let Some(d) = cfg.discord else { return erreur(400, "Discord non configuré (LC_DISCORD_WEBHOOK).") };
            return executer(200, d.sondage_manuel(&donnees));
        }
        "/api/clients/badge" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            return executer(200, clients::attribuer(&cfg.badges, &donnees, &c));
        }
        "/api/comptes" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            let role = texte(donnees.get("role"));
            if !comptes::ROLES_GERES.contains(&role.as_str()) {
                return erreur(400, "Rôle : banquier ou prêteur.");
            }
            return executer(201, comptes::creer(&cfg.comptes, donnees.get("identifiant"), donnees.get("mot_de_passe"), &role, false, ""));
        }
        _ => {}
    }
    if let Some((id, Some("rembourse"))) = route(&ctx.chemin, "/api/prets/") {
        return executer(200, prets::marquer_rembourse(&cfg.prets, id, vrai(donnees.get("rembourse")), &c));
    }
    if let Some((id, suite)) = route(&ctx.chemin, "/api/comptes/") {
        if !admin {
            return erreur(403, "Réservé à l'admin.");
        }
        return match suite {
            None => executer(200, comptes::modifier_par_admin(&cfg.comptes, id, &donnees)),
            Some("accepter") => executer(200, comptes::accepter(&cfg.comptes, id, &texte(donnees.get("role")))),
            Some(_) => erreur(404, "Adresse inconnue."),
        };
    }
    erreur(404, "Adresse inconnue.")
}

fn connexion(ctx: &Contexte, d: &Objet) -> Rep {
    if bloque(false, &ctx.ip) {
        return erreur(429, "Trop d'essais. Réessaie dans 15 minutes.");
    }
    match comptes::authentifier(&ctx.cfg.comptes, d.get("identifiant"), d.get("mot_de_passe")) {
        Err(DemandeEnAttente) => erreur(403, "Ta demande de compte attend encore la validation de l'admin."),
        Ok(None) => {
            noter(false, &ctx.ip);
            erreur(401, "Identifiant ou mot de passe incorrect.")
        }
        Ok(Some(c)) => {
            let jeton = comptes::creer_jeton(&ctx.cfg.cle_session, &c);
            json_rep(200, &comptes::public(&c), Some(ctx.cookie(&jeton, comptes::DUREE_S)))
        }
    }
}

/// Demande de compte depuis la page de connexion : le compte attend l'accord de l'admin.
fn demande(ctx: &Contexte, d: &Objet) -> Rep {
    if bloque(true, &ctx.ip) {
        return erreur(429, "Trop de demandes depuis cette adresse. Réessaie plus tard.");
    }
    match comptes::demander(&ctx.cfg.comptes, d) {
        Ok(_) => {
            noter(true, &ctx.ip);
            json_rep(201, &json!({"ok": true}), None)
        }
        Err(e) => executer(200, Err(e)),
    }
}

// ---------- DELETE ----------

fn delete(ctx: &Contexte) -> Rep {
    let c = match ctx.connecte() {
        Ok(c) => c,
        Err(r) => return r,
    };
    if let Some((id, None)) = route(&ctx.chemin, "/api/prets/") {
        return executer(200, prets::supprimer(&ctx.cfg.prets, id, &c).and_then(|_| ok()));
    }
    if let Some((id, None)) = route(&ctx.chemin, "/api/comptes/") {
        if comptes::role(&c) != "admin" {
            return erreur(403, "Réservé à l'admin.");
        }
        return executer(200, comptes::supprimer_par_admin(&ctx.cfg.comptes, id).and_then(|_| ok()));
    }
    erreur(404, "Adresse inconnue.")
}
