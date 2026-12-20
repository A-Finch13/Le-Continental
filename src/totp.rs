//! Double authentification : codes à 6 chiffres qui changent toutes les 30 secondes (TOTP, RFC 6238),
//! donnés par une appli comme Google Authenticator, Aegis ou 2FAS.
//!
//! La clé secrète (20 octets) est gardée dans comptes.json, en base32 comme les applis l'attendent.
//! Un code est accepté pendant la période en cours et la précédente ou la suivante (horloges
//! décalées), et une seule fois (le dernier pas utilisé est gardé).

use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use sha1::Sha1;

use crate::outils;

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const PERIODE: u64 = 30;

pub fn base32(octets: &[u8]) -> String {
    let mut sortie = String::new();
    let (mut tampon, mut bits) = (0u32, 0);
    for &o in octets {
        tampon = (tampon << 8) | o as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            sortie.push(ALPHABET[((tampon >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        sortie.push(ALPHABET[((tampon << (5 - bits)) & 31) as usize] as char);
    }
    sortie
}

pub fn depuis_base32(texte: &str) -> Option<Vec<u8>> {
    let mut sortie = Vec::new();
    let (mut tampon, mut bits) = (0u32, 0);
    for c in texte.chars().filter(|c| !c.is_whitespace() && *c != '=') {
        let v = ALPHABET.iter().position(|&a| a as char == c.to_ascii_uppercase())? as u32;
        tampon = (tampon << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            sortie.push((tampon >> bits) as u8);
        }
    }
    Some(sortie)
}

/// Nouvelle clé secrète, en base32.
pub fn nouvelle_cle() -> String {
    base32(&outils::octets_aleatoires(20))
}

fn pas_actuel() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) / PERIODE
}

pub fn code(cle: &[u8], pas: u64) -> u32 {
    let mut mac = Hmac::<Sha1>::new_from_slice(cle).expect("clé HMAC");
    mac.update(&pas.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let debut = (h[19] & 0x0f) as usize;
    let n = u32::from_be_bytes([h[debut] & 0x7f, h[debut + 1], h[debut + 2], h[debut + 3]]);
    n % 1_000_000
}

/// Le pas du code s'il est bon et plus récent que `dernier` (un code ne sert qu'une fois).
pub fn verifier(cle_base32: &str, saisi: &str, dernier: u64) -> Option<u64> {
    let saisi: String = saisi.chars().filter(|c| !c.is_whitespace()).collect();
    if saisi.len() != 6 || !saisi.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let saisi: u32 = saisi.parse().ok()?;
    let cle = depuis_base32(cle_base32)?;
    let maintenant = pas_actuel();
    (maintenant.saturating_sub(1)..=maintenant + 1)
        .find(|&pas| pas > dernier && outils::egal_constant(&code(&cle, pas).to_be_bytes(), &saisi.to_be_bytes()))
}

/// Lien otpauth:// : ouvert sur le téléphone, il ajoute le compte dans l'appli d'authentification.
pub fn lien(cle_base32: &str, identifiant: &str) -> String {
    let encoder = |s: &str| -> String {
        s.bytes().map(|o| match o {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (o as char).to_string(),
            _ => format!("%{o:02X}"),
        }).collect()
    };
    format!("otpauth://totp/Le-Continental:{}?secret={cle_base32}&issuer=Le-Continental&digits=6&period=30", encoder(identifiant))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vecteur_rfc_6238() {
        // RFC 6238, annexe B (SHA1, clé « 12345678901234567890 ») : T = 59 s -> 94287082 (8 chiffres).
        assert_eq!(code(b"12345678901234567890", 59 / 30), 94287082 % 1_000_000);
        assert_eq!(code(b"12345678901234567890", 1111111109 / 30), 7081804 % 1_000_000);
    }

    #[test]
    fn base32_aller_retour() {
        let cle = outils::octets_aleatoires(20);
        assert_eq!(depuis_base32(&base32(&cle)).unwrap(), cle);
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
    }

    #[test]
    fn code_une_seule_fois() {
        let cle = nouvelle_cle();
        let bon = format!("{:06}", code(&depuis_base32(&cle).unwrap(), pas_actuel()));
        let pas = verifier(&cle, &bon, 0).expect("code accepté");
        assert!(verifier(&cle, &bon, pas).is_none(), "déjà utilisé");
        assert!(verifier(&cle, "12345", 0).is_none());
    }
}
