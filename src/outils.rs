//! Petits outils communs : lecture des saisies JSON, fichiers, dates, aléatoire.

use std::fs;
use std::io::Write;
use std::path::Path;

use chrono::{Local, NaiveDate};
use serde_json::{Map, Value};

pub type Objet = Map<String, Value>;

/// Erreur d'une action : saisie refusée (400), élément introuvable (404) ou problème de fichier (500).
#[derive(Debug)]
pub enum Erreur {
    Saisie(String),
    Introuvable,
    Fichier(String),
}

impl From<std::io::Error> for Erreur {
    fn from(e: std::io::Error) -> Self {
        Erreur::Fichier(e.to_string())
    }
}

impl From<serde_json::Error> for Erreur {
    fn from(e: serde_json::Error) -> Self {
        Erreur::Fichier(e.to_string())
    }
}

pub fn saisie<T>(message: impl Into<String>) -> Result<T, Erreur> {
    Err(Erreur::Saisie(message.into()))
}

/// Valeur JSON vue comme du texte (un nombre devient « 1000 », absent ou null devient vide).
pub fn texte(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(autre) => autre.to_string(),
    }
}

/// Vrai/faux à la façon de Python : null, false, 0, "" et les listes ou objets vides sont faux.
pub fn vrai(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

pub fn nombre_de(o: &Objet, cle: &str, defaut: f64) -> f64 {
    o.get(cle).and_then(Value::as_f64).unwrap_or(defaut)
}

pub fn chaine_de<'a>(o: &'a Objet, cle: &str) -> &'a str {
    o.get(cle).and_then(Value::as_str).unwrap_or("")
}

/// Les `n` premiers caractères (et non octets).
pub fn tronquer(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Nombre affiché sans « .0 » inutile (équivalent de {x:g} en Python pour nos bornes).
pub fn court(x: f64) -> String {
    if x.fract() == 0.0 && x.abs() < 1e15 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

/// Lit un nombre saisi : « 1 000,5 » est accepté. Vide = `defaut` s'il y en a un.
pub fn lire_nombre(o: &Objet, cle: &str) -> Result<Option<f64>, ()> {
    let t = texte(o.get(cle)).replace(',', ".").replace(' ', "");
    if t.is_empty() {
        return Ok(None);
    }
    match t.parse::<f64>() {
        Ok(x) if x.is_finite() => Ok(Some(x)),
        _ => Err(()),
    }
}

// ---------- Dates ----------

pub fn aujourdhui() -> NaiveDate {
    Local::now().date_naive()
}

pub fn maintenant() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// Date AAAA-MM-JJ stricte.
pub fn date_iso(s: &str) -> Option<NaiveDate> {
    if s.len() != 10 {
        return None;
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

pub fn jours_entre(debut: NaiveDate, fin: NaiveDate) -> i64 {
    (fin - debut).num_days()
}

// ---------- Aléatoire et hexadécimal ----------

pub fn octets_aleatoires(n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n];
    getrandom::getrandom(&mut v).expect("générateur aléatoire du système indisponible");
    v
}

/// Identifiant de 10 caractères hexadécimaux (comme uuid4().hex[:10]).
pub fn nouvel_id() -> String {
    hex(&octets_aleatoires(5))
}

pub fn hex(octets: &[u8]) -> String {
    octets.iter().map(|o| format!("{o:02x}")).collect()
}

pub fn depuis_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Comparaison en temps constant (pour les signatures et les mots de passe hachés).
pub fn egal_constant(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---------- Fichiers JSON ----------

pub fn lire_json(chemin: &Path) -> Result<Option<Value>, Erreur> {
    match fs::read(chemin) {
        Ok(octets) => Ok(Some(serde_json::from_slice(&octets)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Écrit d'un bloc (fichier temporaire puis renommage) : jamais de fichier à moitié écrit.
pub fn ecrire_json(chemin: &Path, valeur: &Value, prive: bool) -> Result<(), Erreur> {
    if let Some(dossier) = chemin.parent() {
        fs::create_dir_all(dossier)?;
    }
    let temporaire = chemin.with_extension("tmp");
    {
        let mut f = fs::File::create(&temporaire)?;
        f.write_all(serde_json::to_string_pretty(valeur)?.as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&temporaire, chemin)?;
    if prive {
        rendre_prive(chemin);
    }
    Ok(())
}

/// Copie le fichier dans data/sauvegardes/ avant de le modifier (garde les `garder` dernières copies
/// de ce fichier). Les copies d'un fichier privé (comptes) restent privées.
pub fn copie_de_secours(chemin: &Path, garder: usize) -> Result<(), Erreur> {
    if !chemin.exists() {
        return Ok(());
    }
    let dossier = chemin.with_file_name("sauvegardes");
    fs::create_dir_all(&dossier)?;
    let nom = chemin.file_stem().and_then(|s| s.to_str()).unwrap_or("donnees");
    let horodatage = Local::now().format("%Y-%m-%d_%H-%M-%S_%6f");
    let copie = dossier.join(format!("{nom}_{horodatage}.json"));
    fs::copy(chemin, &copie)?;
    rendre_prive(&copie);
    let prefixe = format!("{nom}_");
    let mut copies: Vec<_> = fs::read_dir(&dossier)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefixe) && n.ends_with(".json")))
        .collect();
    copies.sort();
    if copies.len() > garder {
        for ancienne in &copies[..copies.len() - garder] {
            let _ = fs::remove_file(ancienne);
        }
    }
    Ok(())
}

#[cfg(unix)]
pub fn rendre_prive(chemin: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(chemin, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
pub fn rendre_prive(_chemin: &Path) {}
