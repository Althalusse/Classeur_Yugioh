// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Les copies que l'application fait d'elle-même avant de toucher aux
//! classeurs.
//!
//! # Pourquoi — audit du 2026-12-22
//!
//! La mise à jour de l'application et le contrôle complet sauvegardaient déjà
//! ([`crate::maj_appli::sauvegarder_dans`]). Trois autres gestes réécrivent les
//! classeurs sans rien garder : l'import d'un CSV, la mise à jour de la base et
//! le réalignement sur Yugipedia. Les deux derniers se font d'après des pages
//! que tout le monde peut modifier — une page vandalisée ajoutait des centaines
//! de lignes, et rien ne permettait de revenir en arrière.
//!
//! Chacun commence désormais par [`avant`] : `backups/avant_<quoi>_<date>/`,
//! avec les classeurs et les réglages.
//!
//! Pour revenir en arrière, application fermée : effacer le dossier du classeur
//! dans `bdd/classeur_creer/`, et mettre à sa place celui de la copie. Le
//! dossier entier, pas le seul `.db` : un `-wal` resté à côté y serait rejoué.
//!
//! # Ce qui est gardé
//!
//! Les [`GARDEES`] dernières de chaque sorte ; les plus anciennes sont
//! effacées. Seuls les dossiers nommés exactement comme ce module les nomme
//! sont concernés : les autres sauvegardes, et tout ce que l'utilisateur range
//! dans `backups/`, ne sont jamais touchés.

use std::path::PathBuf;

use ygo_core::paths::Paths;

use crate::error::Result;

/// Combien de copies de chaque sorte sont gardées.
pub const GARDEES: usize = 10;

/// Ce qui va réécrire les classeurs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Motif {
    /// L'import d'un CSV.
    Import,
    /// Les passes qui suivent une mise à jour de la base.
    MajBase,
    /// Le réalignement sur Yugipedia, au bouton ou au premier démarrage d'une
    /// nouvelle version.
    Realignement,
}

impl Motif {
    /// Le début du nom des dossiers de cette sorte.
    #[must_use]
    pub fn prefixe(self) -> &'static str {
        match self {
            Self::Import => "avant_import_",
            Self::MajBase => "avant_maj_base_",
            Self::Realignement => "avant_realignement_",
        }
    }
}

/// Copie les classeurs et les réglages avant de les réécrire. Rend le dossier.
///
/// # Errors
///
/// Si la copie échoue : l'appelant ne doit alors rien réécrire.
pub fn avant(paths: &Paths, motif: Motif) -> Result<PathBuf> {
    let base = format!(
        "{}{}",
        motif.prefixe(),
        crate::suppression::horodatage_maintenant()
    );
    // Deux copies dans la même seconde ne se mélangent pas.
    let nom = (1..100)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base}_{n}")
            }
        })
        .find(|nom| !paths.backups().join(nom).exists())
        .unwrap_or(base);
    let cible = crate::maj_appli::sauvegarder_dans(paths, &nom)?;
    tracing::info!(sauvegarde = %cible.display(), "classeurs sauvegardés");
    elaguer(paths, motif);
    Ok(cible)
}

/// Le nom d'un dossier que ce module a créé pour ce motif :
/// `avant_import_2026-12-22_153000`, suivi au besoin de `_2`.
fn est_une_copie(nom: &str, motif: Motif) -> bool {
    let Some(reste) = nom.strip_prefix(motif.prefixe()) else {
        return false;
    };
    let forme = |texte: &str, modele: &str| {
        texte.len() == modele.len()
            && texte.bytes().zip(modele.bytes()).all(|(o, m)| {
                if m == b'0' {
                    o.is_ascii_digit()
                } else {
                    o == m
                }
            })
    };
    let (date, rang) = match reste.get(..17) {
        Some(date) => (date, reste.get(17..).unwrap_or_default()),
        None => return false,
    };
    forme(date, "0000-00-00_000000")
        && (rang.is_empty()
            || rang
                .strip_prefix('_')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|o| o.is_ascii_digit())))
}

/// Efface les copies de cette sorte au-delà des [`GARDEES`] plus récentes.
/// Un échec ne coûte que de la place : il est journalisé.
fn elaguer(paths: &Paths, motif: Motif) {
    let Ok(entrees) = std::fs::read_dir(paths.backups()) else {
        return;
    };
    let mut copies: Vec<String> = entrees
        .flatten()
        // Un vrai dossier : un lien n'est pas suivi.
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|nom| est_une_copie(nom, motif))
        .collect();
    // La date est dans le nom : l'ordre des noms est celui du temps.
    copies.sort_unstable_by(|a, b| b.cmp(a));
    for ancienne in copies.iter().skip(GARDEES) {
        let dossier = paths.backups().join(ancienne);
        match std::fs::remove_dir_all(&dossier) {
            Ok(()) => tracing::info!(dossier = %dossier.display(), "ancienne copie effacée"),
            Err(e) => {
                tracing::warn!(dossier = %dossier.display(), erreur = %e, "ancienne copie non effacée");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    fn installation() -> (tempfile::TempDir, Paths) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::depuis_racine(tmp.path());
        std::fs::create_dir_all(paths.dossier_classeur("RA02")).unwrap();
        std::fs::write(paths.classeur_db("RA02"), b"base").unwrap();
        std::fs::write(paths.app_config(), b"{}").unwrap();
        (tmp, paths)
    }

    #[test]
    fn la_copie_porte_les_classeurs_et_les_reglages() {
        let (_tmp, paths) = installation();
        let une = avant(&paths, Motif::Import).unwrap();
        let deux = avant(&paths, Motif::Import).unwrap();
        assert_ne!(une, deux, "la seconde n'écrase pas la première");
        for copie in [&une, &deux] {
            assert_eq!(
                std::fs::read(copie.join("classeur_creer/RA02/RA02.db")).unwrap(),
                b"base"
            );
            assert!(copie.join("app_config.json").is_file());
            let nom = copie.file_name().unwrap().to_str().unwrap();
            assert!(est_une_copie(nom, Motif::Import), "{nom}");
            assert!(nom.chars().count() <= 70);
        }
    }

    /// Dix de chaque sorte, et rien d'autre n'est effacé.
    #[test]
    fn seules_les_plus_vieilles_copies_de_la_meme_sorte_partent() {
        let (_tmp, paths) = installation();
        let autres = [
            "avant_maj_2.0.20",
            "avant_controle_2026-11-28_003009",
            "avant_maj_base_2020-01-01_000000",
            "avant_import_mes_fichiers",
            "avant_import_2020-01-01",
            "avant_import_2020-01-01_000000_copie",
            "avant_import_20é0-01-01_000000",
            "mes sauvegardes",
        ];
        for nom in autres {
            std::fs::create_dir_all(paths.backups().join(nom)).unwrap();
        }
        for jour in 1..=12 {
            std::fs::create_dir_all(
                paths
                    .backups()
                    .join(format!("avant_import_2020-01-{jour:02}_120000")),
            )
            .unwrap();
        }
        avant(&paths, Motif::Import).unwrap();
        for nom in autres {
            assert!(paths.backups().join(nom).is_dir(), "{nom} a disparu");
        }
        let restantes: Vec<bool> = (1..=12)
            .map(|jour| {
                paths
                    .backups()
                    .join(format!("avant_import_2020-01-{jour:02}_120000"))
                    .is_dir()
            })
            .collect();
        assert_eq!(
            restantes,
            [false, false, false, true, true, true, true, true, true, true, true, true],
            "la nouvelle et les neuf dernières"
        );
    }
}
