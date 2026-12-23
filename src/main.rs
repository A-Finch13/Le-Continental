//! Le-Continental : enregistrement de prêts (serveur web avec comptes).
//!
//! Lancer le serveur :
//!     le-continental
//! Créer le compte admin, ou lui redonner un mot de passe :
//!     le-continental admin <identifiant>
//!
//! Données dans LC_DATA (défaut : ./data) : prets.json, comptes.json, reglages.json, badges.json, annonces.json,
//! corbeille.json, journal.jsonl, contacts.json, alias.json, rappels.json, session.key, et les copies de secours dans sauvegardes/.
//!
//! Variables d'environnement facultatives :
//!     LC_BIND        adresse:port d'écoute (défaut 127.0.0.1:8091)
//!     LC_DATA        dossier des données (défaut : data/ dans le dossier courant)
//!     LC_PROXY       1 = derrière un proxy local (Tailscale Funnel) : l'adresse du visiteur est lue
//!                    dans X-Forwarded-For et le cookie est marqué Secure en HTTPS
//!     LC_NO_BROWSER  1 = ne pas ouvrir le navigateur au démarrage
//!     LC_ACCES       fichier du journal d'accès (une ligne JSON par requête, lu par The Machine) ;
//!                    vide = pas de journal d'accès
//!     LC_BP_*        synchro automatique depuis Black-Pearl (voir synchro.rs)
//!     LC_DISCORD_*   sondages et rappels Discord (voir discord.rs ; LC_DISCORD_CLIENTS : salon des rappels aux clients)

mod acces;
mod clients;
mod comptes;
mod discord;
mod journal;
mod outils;
mod pret;
mod prets;
mod rappels;
mod reglages;
mod serveur;
mod synchro;
mod totp;

use std::env;
use std::path::PathBuf;
use std::process::exit;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

fn var(nom: &str) -> String {
    env::var(nom).unwrap_or_default()
}

fn dossier_donnees() -> PathBuf {
    let d = var("LC_DATA");
    PathBuf::from(if d.is_empty() { "data" } else { &d })
}

fn quitter(message: &str) -> ! {
    eprintln!("{message}");
    exit(1)
}

/// Crée le compte admin, ou redonne un mot de passe à un admin existant.
fn creer_admin(identifiant: &str) {
    let fichier = dossier_donnees().join("comptes.json");
    let existant = comptes::trouver_par_identifiant(&fichier, identifiant).unwrap_or_else(|_| quitter("comptes.json illisible."));
    if let Some(c) = &existant {
        if comptes::role(c) != "admin" {
            quitter(&format!("« {identifiant} » existe déjà et n'est pas admin."));
        }
    }
    let mot_de_passe = rpassword::prompt_password("Mot de passe de l'admin : ").unwrap_or_else(|_| quitter("Saisie impossible."));
    let encore = rpassword::prompt_password("Encore une fois : ").unwrap_or_else(|_| quitter("Saisie impossible."));
    if mot_de_passe != encore {
        quitter("Les deux mots de passe ne correspondent pas.");
    }
    let resultat = match &existant {
        Some(c) => comptes::definir_mot_de_passe(&fichier, outils::chaine_de(c, "id"), &mot_de_passe)
            .map(|_| format!("Mot de passe de l'admin « {} » changé.", outils::chaine_de(c, "identifiant"))),
        None => comptes::creer(&fichier, Some(&serde_json::json!(identifiant)), Some(&serde_json::json!(mot_de_passe)), "admin", false, "")
            .map(|_| format!("Compte admin « {identifiant} » créé.")),
    };
    match resultat {
        Ok(m) => println!("{m}"),
        Err(outils::Erreur::Saisie(m)) | Err(outils::Erreur::Fichier(m)) => quitter(&m),
        Err(outils::Erreur::Introuvable) => quitter("Compte introuvable."),
    }
}

fn a_un_admin(fichier: &std::path::Path) -> bool {
    comptes::charger(fichier).map(|l| l.iter().any(|c| comptes::role(c) == "admin")).unwrap_or(false)
}

fn ouvrir_navigateur(adresse: &str) {
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd").args(["/C", "start", "", adresse]).spawn();
    #[cfg(not(windows))]
    let _ = adresse;
}

fn main() {
    let arguments: Vec<String> = env::args().skip(1).collect();
    match arguments.first().map(String::as_str) {
        Some("admin") => {
            let [_, identifiant] = &arguments[..] else { quitter("Utilisation : le-continental admin <identifiant>") };
            return creer_admin(identifiant);
        }
        // Pour les scripts d'installation : code de sortie 0 s'il y a un compte admin.
        Some("a-un-admin") => exit(if a_un_admin(&dossier_donnees().join("comptes.json")) { 0 } else { 1 }),
        Some("--version") => return println!("le-continental {}", env!("CARGO_PKG_VERSION")),
        Some(autre) => quitter(&format!("Commande inconnue : {autre}. Commandes : admin <identifiant>, a-un-admin.")),
        None => {}
    }

    let dossier = dossier_donnees();
    let cle_session = comptes::cle_session(&dossier).unwrap_or_else(|e| quitter(&format!("Clé de session impossible : {e}")));
    let fichier_comptes = dossier.join("comptes.json");
    if !a_un_admin(&fichier_comptes) {
        println!("Aucun compte admin : crée-le d'abord avec");
        println!("    le-continental admin <identifiant>");
        exit(1);
    }

    clients::initialiser_alias(dossier.join("alias.json")).unwrap_or_else(|e| quitter(&format!("alias.json illisible : {e:?}")));
    let fichiers = (dossier.join("prets.json"), fichier_comptes.clone(), dossier.join("reglages.json"));
    let mut synchro = None;
    if !var("LC_BP_URL").is_empty() && var("LC_BP_SYNCHRO") != "0" {
        let intervalle = var("LC_BP_INTERVALLE").parse().unwrap_or(300);
        match synchro::Synchro::nouvelle(&var("LC_BP_URL"), var("LC_BP_MOT_DE_PASSE"), var("LC_BP_COMPTE"), intervalle, fichiers.clone()) {
            Ok(s) => {
                let s: &'static synchro::Synchro = Box::leak(Box::new(s));
                s.demarrer();
                println!("Synchro Black-Pearl : {}, toutes les {} s.", var("LC_BP_URL"), s.intervalle);
                synchro = Some(s);
            }
            Err(e) => println!("Synchro Black-Pearl désactivée : {e}"),
        }
    }

    let mut discord = None;
    if !var("LC_DISCORD_WEBHOOK").is_empty() {
        match discord::Discord::nouveau(&var("LC_DISCORD_WEBHOOK"), var("LC_DISCORD_VOTANTS").parse().unwrap_or(4), fichiers.0.clone(), dossier.join("badges.json"), dossier.join("annonces.json"))
            .and_then(|d| d.avec_salon_clients(&var("LC_DISCORD_CLIENTS"), var("LC_RAPPELS_CLIENTS_HEURE").parse().unwrap_or(10))) {
            Ok(d) => {
                let d: &'static discord::Discord = Box::leak(Box::new(d));
                d.demarrer();
                println!("Discord : sondage pour chaque client qui passe en validation, rappels des échéances.");
                discord = Some(d);
            }
            Err(e) => println!("Discord désactivé : {e}"),
        }
    }

    let config = Arc::new(serveur::Config {
        prets: fichiers.0,
        comptes: fichiers.1,
        reglages: fichiers.2,
        badges: dossier.join("badges.json"),
        journal: dossier.join("journal.jsonl"),
        acces: Some(var("LC_ACCES")).filter(|v| !v.is_empty()).map(PathBuf::from),
        cle_session,
        derriere_proxy: var("LC_PROXY") == "1",
        synchro,
        discord,
    });

    let bind = { let b = var("LC_BIND"); if b.is_empty() { "127.0.0.1:8091".to_string() } else { b } };
    let http = tiny_http::Server::http(&bind).unwrap_or_else(|e| quitter(&format!("Impossible d'écouter sur {bind} : {e}")));
    let (hote, port) = bind.rsplit_once(':').unwrap_or((&bind, ""));
    let affiche = if hote.is_empty() || hote == "0.0.0.0" { "127.0.0.1" } else { hote };
    let adresse = format!("http://{affiche}:{port}/");
    println!("Le-Continental : {adresse}  (Ctrl+C pour arrêter)");
    if (hote == "127.0.0.1" || hote == "localhost") && var("LC_NO_BROWSER") != "1" {
        ouvrir_navigateur(&adresse);
    }

    // Un fil léger par requête : la plupart durent quelques millisecondes. Au-delà de
    // REQUETES_MAX en même temps (connexions lentes en masse, par exemple), le serveur répond
    // « occupé » au lieu d'ouvrir des fils sans fin.
    static EN_COURS: AtomicUsize = AtomicUsize::new(0);
    const REQUETES_MAX: usize = 64;
    struct Fin;
    impl Drop for Fin {
        fn drop(&mut self) {
            EN_COURS.fetch_sub(1, Ordering::SeqCst);
        }
    }
    for requete in http.incoming_requests() {
        if EN_COURS.fetch_add(1, Ordering::SeqCst) >= REQUETES_MAX {
            EN_COURS.fetch_sub(1, Ordering::SeqCst);
            let _ = requete.respond(tiny_http::Response::from_string("Serveur occupé, réessaie dans un instant.")
                .with_status_code(503)
                .with_header(tiny_http::Header::from_bytes(&b"Retry-After"[..], &b"5"[..]).expect("en-tête")));
            continue;
        }
        let config = Arc::clone(&config);
        let lance = thread::Builder::new().stack_size(256 * 1024).spawn(move || {
            let _fin = Fin;
            serveur::traiter(&config, requete)
        });
        if lance.is_err() {
            EN_COURS.fetch_sub(1, Ordering::SeqCst);
        }
    }
}
