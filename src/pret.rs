//! Règles de calcul d'un prêt (les mêmes que Black-Pearl).
//!
//! À rembourser = somme prêtée + taux % de la somme prêtée. Les montants sont entiers :
//! un montant avec des décimales est arrondi à l'unité supérieure (312,5 -> 313).

/// Taux total maximum atteint par le malus de retard (en %).
pub const PLAFOND: f64 = 15.0;

/// Arrondit à l'unité supérieure (le 1e-9 évite qu'un 100,0000000001 dû au calcul devienne 101).
pub fn entier_superieur(valeur: f64) -> i64 {
    (valeur - 1e-9).ceil() as i64
}

pub struct Calcul {
    pub capital: i64,
    pub interets: i64,
    pub a_rembourser: i64,
}

pub fn calculer_pret(capital: f64, taux: f64) -> Calcul {
    let capital = entier_superieur(capital);
    let interets = entier_superieur(capital as f64 * taux / 100.0);
    Calcul { capital, interets, a_rembourser: capital + interets }
}

/// Taux appliqué après `jours_retard` jours de retard.
///
/// Le malus s'ajoute au taux chaque jour de retard, sans que le total dépasse le plafond.
/// Ex : 10 % + 2 %/jour, plafond 15 % -> 12 % (1 j), 14 % (2 j), 15 % (3 j et plus).
/// Un taux de départ déjà au-dessus du plafond n'est pas baissé : il n'augmente juste plus.
pub fn taux_en_retard(taux: f64, malus_par_jour: f64, jours_retard: i64, plafond: f64) -> f64 {
    if jours_retard <= 0 || malus_par_jour <= 0.0 {
        return taux;
    }
    (taux + malus_par_jour * jours_retard as f64).min(taux.max(plafond))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrondi_a_l_unite_superieure() {
        assert_eq!(entier_superieur(312.5), 313);
        assert_eq!(entier_superieur(100.000_000_000_1), 100);
        let c = calculer_pret(1000.5, 12.5);
        assert_eq!((c.capital, c.interets, c.a_rembourser), (1001, 126, 1127));
    }

    #[test]
    fn malus_plafonne() {
        let t: Vec<f64> = (0..5).map(|j| taux_en_retard(10.0, 2.0, j, 15.0)).collect();
        assert_eq!(t, vec![10.0, 12.0, 14.0, 15.0, 15.0]);
        assert_eq!(taux_en_retard(20.0, 2.0, 3, 15.0), 20.0);
        assert_eq!(calculer_pret(5400.0, 15.0).a_rembourser, 6210);
    }
}
