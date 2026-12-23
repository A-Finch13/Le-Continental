//! Serveur web : API JSON, connexion par cookie, fichiers de la page (intégrés au programme).

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response};

use crate::acces;
use crate::clients;
use crate::comptes::{self, Refus};
use crate::discord::Discord;
use crate::journal;
use crate::outils::{self, chaine_de, texte, vrai, Erreur, Objet};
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
    pub journal: PathBuf,
    /// Journal d'accès (LC_ACCES) : une ligne par requête, pour The Machine. None = désactivé.
    pub acces: Option<PathBuf>,
    pub cle_session: Vec<u8>,
    pub derriere_proxy: bool,
    pub synchro: Option<&'static Synchro>,
    pub discord: Option<&'static Discord>,
}

// ---------- Anti-devinette ----------

/// Limites d'essais, par adresse et par compte :
/// - connexion : après 5 échecs en 15 min, l'adresse attend 15 min ;
/// - connexion : après 10 échecs en 15 min sur un même identifiant (depuis n'importe quelles
///   adresses), cet identifiant attend 15 min ;
/// - demandes de compte : 3 par heure et par adresse.
#[derive(Clone, Copy)]
enum Limite {
    EchecAdresse,
    EchecCompte,
    Demande,
}

impl Limite {
    fn regle(self) -> (&'static str, usize, u64) {
        match self {
            Limite::EchecAdresse => ("ip", 5, 15 * 60),
            Limite::EchecCompte => ("compte", 10, 15 * 60),
            Limite::Demande => ("demande", 3, 3600),
        }
    }
}

static LIMITES: Mutex<Option<HashMap<String, Vec<Instant>>>> = Mutex::new(None);

fn bloque(limite: Limite, valeur: &str) -> bool {
    let (genre, maximum, fenetre) = limite.regle();
    let mut garde = LIMITES.lock().unwrap();
    let journal = garde.get_or_insert_with(HashMap::new);
    let cle = format!("{genre}:{valeur}");
    let Some(recents) = journal.get_mut(&cle) else { return false };
    recents.retain(|t| t.elapsed() < Duration::from_secs(fenetre));
    let n = recents.len();
    if n == 0 {
        journal.remove(&cle);
    }
    n >= maximum
}

fn noter(limite: Limite, valeur: &str) {
    let mut garde = LIMITES.lock().unwrap();
    let journal = garde.get_or_insert_with(HashMap::new);
    // De temps en temps, on oublie les vieux essais de toutes les adresses (la table ne grossit pas).
    if journal.len() > 1000 {
        journal.retain(|_, v| {
            v.retain(|t| t.elapsed() < Duration::from_secs(3600));
            !v.is_empty()
        });
    }
    journal.entry(format!("{}:{valeur}", limite.regle().0)).or_default().push(Instant::now());
}

// ---------- Réponses ----------

type Rep = Response<Cursor<Vec<u8>>>;

fn entete(nom: &str, valeur: &str) -> Header {
    Header::from_bytes(nom.as_bytes(), valeur.as_bytes()).expect("en-tête HTTP")
}

/// En-têtes de sécurité de toutes les réponses. HSTS : le navigateur ne passe plus jamais par HTTP
/// (ignoré quand la page est servie en HTTP, par exemple en local).
fn securiser(r: Rep) -> Rep {
    r.with_header(entete("X-Content-Type-Options", "nosniff"))
        .with_header(entete("X-Frame-Options", "DENY"))
        .with_header(entete(
            "Content-Security-Policy",
            "default-src 'self'; base-uri 'none'; form-action 'self'; object-src 'none'; frame-ancestors 'none'",
        ))
        .with_header(entete("Strict-Transport-Security", "max-age=31536000"))
        .with_header(entete("Referrer-Policy", "no-referrer"))
        .with_header(entete("Permissions-Policy", "camera=(), microphone=(), geolocation=(), payment=(), usb=()"))
        .with_header(entete("Cross-Origin-Opener-Policy", "same-origin"))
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

    /// Note une action dans le journal.
    fn noter(&self, compte: Option<&Objet>, action: &str, details: Value) {
        journal::noter(&self.cfg.journal, compte, &self.ip, action, details);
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
    // Pour le journal d'accès : relevé avant que la requête soit consommée par la réponse.
    let acces = cfg.acces.as_ref().map(|_| {
        (req.method().to_string(), req.url().to_string(), entete_de(&req, "User-Agent"), entete_de(&req, "Referer"))
    });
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
    if let (Some(fichier), Some((methode, url, agent, referent))) = (&cfg.acces, &acces) {
        acces::noter(fichier, &acces::Acces {
            ip: &ctx.ip,
            methode,
            chemin: url,
            statut: reponse.status_code().0,
            octets: reponse.data_length(),
            agent,
            referent,
        });
    }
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
            } else if comptes::VOIT_TOUT.contains(&comptes::role(&c)) {
                // Banquiers : seulement de quoi savoir si la relance des clients est possible.
                let rappels = ctx.cfg.discord.map(Discord::etat).map(|e| e["rappels_clients"].clone()).unwrap_or(json!(false));
                v["discord"] = json!({"rappels_clients": rappels});
            }
            v
        })),
        "/api/reglages" => {
            let mut r = reglages::charger(&ctx.cfg.reglages, chaine_de(&c, "id"));
            r.insert("discord_actif".into(), json!(ctx.cfg.discord.is_some())); // rappels possibles ?
            json_rep(200, &Value::Object(r), None)
        }
        "/api/synchro" => json_rep(200, &etat_synchro(ctx.cfg, &c), None),
        "/api/corbeille" => executer(200, prets::lister_corbeille(&ctx.cfg.prets, &c)),
        "/api/export.csv" => match prets::exporter_csv(&ctx.cfg.prets, &c) {
            Ok(csv) => {
                let nom = format!("le-continental-prets-{}.csv", outils::aujourdhui().format("%Y-%m-%d"));
                ctx.noter(Some(&c), "export.csv", json!({}));
                securiser(Response::from_data(csv.into_bytes())
                    .with_header(entete("Content-Type", "text/csv; charset=utf-8"))
                    .with_header(entete("Content-Disposition", &format!("attachment; filename=\"{nom}\"")))
                    .with_header(entete("Cache-Control", "no-store")))
            }
            Err(e) => executer(200, Err(e)),
        },
        "/api/journal" => {
            if comptes::role(&c) != "admin" {
                return erreur(403, "Réservé à l'admin.");
            }
            json_rep(200, &journal::lire(&ctx.cfg.journal), None)
        }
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
        "/api/deconnexion" => {
            if let Some(c) = ctx.compte() {
                ctx.noter(Some(&c), "deconnexion", json!({}));
            }
            return json_rep(200, &json!({"ok": true}), Some(ctx.cookie("", 0)));
        }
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
            ctx.noter(Some(&c), "compte.mot_de_passe", json!({}));
            return nouveau_jeton(ctx, &id_compte, json!({"ok": true}));
        }
        "/api/moi/sessions" => {
            if let Err(e) = comptes::deconnecter_partout(&cfg.comptes, &id_compte) {
                return executer(200, Err(e));
            }
            ctx.noter(Some(&c), "compte.sessions_fermees", json!({}));
            return nouveau_jeton(ctx, &id_compte, json!({"ok": true}));
        }
        "/api/moi/totp/preparer" => return executer(200, comptes::preparer_totp(&cfg.comptes, &id_compte)),
        "/api/moi/totp/activer" => {
            let r = comptes::activer_totp(&cfg.comptes, &id_compte, donnees.get("code"));
            if r.is_ok() {
                ctx.noter(Some(&c), "compte.totp_active", json!({}));
            }
            return executer(200, r);
        }
        "/api/moi/totp/desactiver" => {
            let r = comptes::desactiver_totp(&cfg.comptes, &id_compte, donnees.get("mot_de_passe"), donnees.get("code"));
            if r.is_ok() {
                ctx.noter(Some(&c), "compte.totp_retire", json!({}));
            }
            return executer(200, r);
        }
        "/api/moi/guide" => return executer(200, comptes::marquer_guide_fait(&cfg.comptes, &id_compte)),
        "/api/prets" => {
            let plafond = reglages::plafond(&cfg.reglages, &id_compte);
            let r = prets::ajouter(&cfg.prets, &donnees, &c, plafond);
            if let Ok(p) = &r {
                ctx.noter(Some(&c), "pret.ajout", resume_pret(p));
            }
            return executer(201, r);
        }
        "/api/reglages" => return executer(200, reglages::sauver(&cfg.reglages, &id_compte, &donnees)),
        "/api/reglages/rappels" => {
            let r = reglages::sauver_rappels(&cfg.reglages, &id_compte, &donnees);
            if let Ok(v) = &r {
                ctx.noter(Some(&c), "rappels.reglages", json!({"actifs": v["rappels"], "mention": v["discord_id"] != "", "heure": v["rappel_heure"]}));
            }
            return executer(200, r);
        }
        "/api/rappels/essai" => {
            let Some(d) = cfg.discord else { return erreur(400, "Discord n'est pas réglé sur le serveur : pas de rappels.") };
            return executer(200, d.essai_rappel(&c));
        }
        "/api/synchro" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            let Some(s) = cfg.synchro else { return erreur(400, "Synchro Black-Pearl non configurée.") };
            s.executer(true);
            ctx.noter(Some(&c), "synchro.manuelle", json!({}));
            return json_rep(200, &etat_synchro(cfg, &c), None);
        }
        "/api/import/black-pearl" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            let plafond = reglages::plafond(&cfg.reglages, &id_compte);
            let r = prets::importer_black_pearl(&cfg.prets, donnees.get("prets"), &c, plafond, false);
            if let Ok(v) = &r {
                ctx.noter(Some(&c), "import.black_pearl", v.clone());
            }
            return executer(200, r);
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
            let r = d.sondage_manuel(&donnees);
            if let Ok(v) = &r {
                ctx.noter(Some(&c), "client.sondage", v.clone());
            }
            return executer(200, r);
        }
        "/api/clients/discord" => {
            if !comptes::VOIT_TOUT.contains(&comptes::role(&c)) {
                return erreur(403, "Réservé à l'admin et aux banquiers.");
            }
            let r = clients::definir_discord(&cfg.badges, &donnees, &c);
            if let Ok(v) = &r {
                ctx.noter(Some(&c), "client.discord", json!({"pseudo": v["pseudo"], "lie": v["discord_id"] != ""}));
            }
            return executer(200, r);
        }
        "/api/clients/fusion" | "/api/clients/separer" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            let fusion = ctx.chemin == "/api/clients/fusion";
            let r = if fusion { clients::fusionner(&donnees, &c) } else { clients::separer(&donnees) };
            if let Ok(v) = &r {
                ctx.noter(Some(&c), if fusion { "client.fusion" } else { "client.separe" }, v.clone());
            }
            return executer(200, r);
        }
        "/api/clients/relance" => {
            if !comptes::VOIT_TOUT.contains(&comptes::role(&c)) {
                return erreur(403, "Réservé à l'admin et aux banquiers.");
            }
            let Some(d) = cfg.discord else { return erreur(400, "Discord n'est pas réglé sur le serveur.") };
            let r = d.relancer_client(&donnees);
            if let Ok(v) = &r {
                ctx.noter(Some(&c), "client.relance", v.clone());
            }
            return executer(200, r);
        }
        "/api/clients/badge" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            let r = clients::attribuer(&cfg.badges, &donnees, &c);
            if let Ok(v) = &r {
                ctx.noter(Some(&c), "client.badge", v.clone());
            }
            return executer(200, r);
        }
        "/api/comptes" => {
            if !admin {
                return erreur(403, "Réservé à l'admin.");
            }
            let role = texte(donnees.get("role"));
            if !comptes::ROLES_GERES.contains(&role.as_str()) {
                return erreur(400, "Rôle : banquier ou prêteur.");
            }
            let r = comptes::creer(&cfg.comptes, donnees.get("identifiant"), donnees.get("mot_de_passe"), &role, false, "");
            if let Ok(v) = &r {
                ctx.noter(Some(&c), "compte.creation", json!({"identifiant": v["identifiant"], "role": role}));
            }
            return executer(201, r);
        }
        _ => {}
    }
    if let Some((id, suite)) = route(&ctx.chemin, "/api/prets/") {
        return match suite {
            Some("rembourse") => {
                let rembourse = vrai(donnees.get("rembourse"));
                let r = prets::marquer_rembourse(&cfg.prets, id, rembourse, &c);
                if let Ok(p) = &r {
                    let action = if rembourse { "pret.rembourse" } else { "pret.remboursement_annule" };
                    ctx.noter(Some(&c), action, resume_pret(p));
                }
                executer(200, r)
            }
            Some("versement") => {
                let r = prets::ajouter_versement(&cfg.prets, id, &donnees, &c);
                if let Ok(p) = &r {
                    let mut details = resume_pret(p);
                    details["montant"] = donnees.get("montant").cloned().unwrap_or(Value::Null);
                    details["reste"] = p["reste"].clone();
                    ctx.noter(Some(&c), "pret.versement", details);
                }
                executer(200, r)
            }
            Some("versement-retirer") => {
                let numero = donnees.get("numero").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
                let r = prets::retirer_versement(&cfg.prets, id, numero, &c);
                if let Ok(p) = &r {
                    let mut details = resume_pret(p);
                    details["montant"] = p["versement_retire"]["montant"].clone();
                    ctx.noter(Some(&c), "pret.versement_retire", details);
                }
                executer(200, r)
            }
            Some("restaurer") => {
                let r = prets::restaurer(&cfg.prets, id, &c);
                if let Ok(p) = &r {
                    ctx.noter(Some(&c), "pret.restaure", resume_pret(&Value::Object(p.clone())));
                }
                executer(200, r.map(|_| json!({"ok": true})))
            }
            None => match prets::modifier(&cfg.prets, id, &donnees, &c) {
                Ok((p, changes)) => {
                    if !changes.is_empty() {
                        let mut details = resume_pret(&p);
                        details["changes"] = json!(changes);
                        ctx.noter(Some(&c), "pret.modifie", details);
                    }
                    json_rep(200, &p, None)
                }
                Err(e) => executer(200, Err(e)),
            },
            Some(_) => erreur(404, "Adresse inconnue."),
        };
    }
    if let Some((id, suite)) = route(&ctx.chemin, "/api/comptes/") {
        if !admin {
            return erreur(403, "Réservé à l'admin.");
        }
        let r = match suite {
            None => comptes::modifier_par_admin(&cfg.comptes, id, &donnees),
            Some("accepter") => comptes::accepter(&cfg.comptes, id, &texte(donnees.get("role"))),
            Some(_) => return erreur(404, "Adresse inconnue."),
        };
        if let Ok(v) = &r {
            // Ce qui a changé, sans jamais le mot de passe lui-même.
            let mut details = json!({"identifiant": v["identifiant"]});
            for cle in ["role", "actif"] {
                if let Some(x) = donnees.get(cle) {
                    details[cle] = x.clone();
                }
            }
            if vrai(donnees.get("mot_de_passe")) {
                details["mot_de_passe"] = json!("changé");
            }
            let action = if suite.is_some() { "compte.accepte" } else { "compte.modifie" };
            ctx.noter(Some(&c), action, details);
        }
        return executer(200, r);
    }
    erreur(404, "Adresse inconnue.")
}

fn connexion(ctx: &Contexte, d: &Objet) -> Rep {
    let identifiant = texte(d.get("identifiant")).trim().to_lowercase();
    if bloque(Limite::EchecAdresse, &ctx.ip) || bloque(Limite::EchecCompte, &identifiant) {
        return erreur(429, "Trop d'essais. Réessaie dans 15 minutes.");
    }
    let echec = |raison: &str| {
        noter(Limite::EchecAdresse, &ctx.ip);
        noter(Limite::EchecCompte, &identifiant);
        ctx.noter(None, "connexion.echec", json!({"identifiant": outils::tronquer(&identifiant, 40), "raison": raison}));
    };
    match comptes::authentifier(&ctx.cfg.comptes, d.get("identifiant"), d.get("mot_de_passe"), d.get("code")) {
        Err(Refus::EnAttente) => erreur(403, "Ta demande de compte attend encore la validation de l'admin."),
        Err(Refus::CodeRequis) => json_rep(401, &json!({"erreur": "Entre le code à 6 chiffres de ton appli d'authentification.", "code_requis": true}), None),
        Err(Refus::CodeFaux) => {
            echec("code");
            json_rep(401, &json!({"erreur": "Code incorrect ou déjà utilisé.", "code_requis": true}), None)
        }
        Ok(None) => {
            echec("mot_de_passe");
            erreur(401, "Identifiant ou mot de passe incorrect.")
        }
        Ok(Some(c)) => {
            ctx.noter(Some(&c), "connexion", json!({}));
            let jeton = comptes::creer_jeton(&ctx.cfg.cle_session, &c);
            json_rep(200, &comptes::public(&c), Some(ctx.cookie(&jeton, comptes::DUREE_S)))
        }
    }
}

/// Après un changement qui ferme les sessions du compte : celle-ci reçoit un jeton neuf.
fn nouveau_jeton(ctx: &Contexte, id_compte: &str, reponse: Value) -> Rep {
    match comptes::trouver(&ctx.cfg.comptes, id_compte) {
        Ok(Some(nouveau)) => {
            let jeton = comptes::creer_jeton(&ctx.cfg.cle_session, &nouveau);
            json_rep(200, &reponse, Some(ctx.cookie(&jeton, comptes::DUREE_S)))
        }
        _ => erreur(500, "Erreur du serveur."),
    }
}

/// Ce qu'on garde d'un prêt dans le journal.
fn resume_pret(p: &Value) -> Value {
    json!({"id": p["id"], "pseudo": p["pseudo"], "capital": p["capital"], "auteur": p["auteur_nom"]})
}

/// Demande de compte depuis la page de connexion : le compte attend l'accord de l'admin.
fn demande(ctx: &Contexte, d: &Objet) -> Rep {
    if bloque(Limite::Demande, &ctx.ip) {
        return erreur(429, "Trop de demandes depuis cette adresse. Réessaie plus tard.");
    }
    match comptes::demander(&ctx.cfg.comptes, d) {
        Ok(v) => {
            noter(Limite::Demande, &ctx.ip);
            ctx.noter(None, "compte.demande", json!({"identifiant": v["identifiant"], "role": v["role"]}));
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
        let r = prets::supprimer(&ctx.cfg.prets, id, &c);
        if let Ok(p) = &r {
            ctx.noter(Some(&c), "pret.supprime", resume_pret(&Value::Object(p.clone())));
        }
        return executer(200, r.and_then(|_| ok()));
    }
    if let Some((id, None)) = route(&ctx.chemin, "/api/comptes/") {
        if comptes::role(&c) != "admin" {
            return erreur(403, "Réservé à l'admin.");
        }
        let identifiant = comptes::trouver(&ctx.cfg.comptes, id).ok().flatten().map(|x| chaine_de(&x, "identifiant").to_string());
        let r = comptes::supprimer_par_admin(&ctx.cfg.comptes, id);
        if r.is_ok() {
            ctx.noter(Some(&c), "compte.supprime", json!({"identifiant": identifiant}));
        }
        return executer(200, r.and_then(|_| ok()));
    }
    erreur(404, "Adresse inconnue.")
}
