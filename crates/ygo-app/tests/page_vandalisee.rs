// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Ce qu'une page de Yugipedia vandalisée peut faire à un classeur : rien.
//!
//! Les essais de l'audit du 2026-12-22 (défauts C4, C5 et C8), rejoués de bout
//! en bout. Aucun réseau : la réponse de Yugipedia est déposée dans le cache de
//! l'installation d'essai, comme si l'application venait de la lire.
//!
//! Un fichier de test à part, et un seul test : le cache est global au
//! processus.

#![allow(clippy::unwrap_used, clippy::panic)]

use ygo_app::numeros_absents::{completer, Bilan, Issue, Mode};
use ygo_core::paths::Paths;
use ygo_core::rarity::Priorites;
use ygo_sources::ClientHttp;

const CODE: &str = "TRIA";
const SET: &str = "Trial Set";
const PAGE: &str = "Set Card Lists:Trial Set (TCG-EN)";

/// L'adresse d'une requête à Yugipedia, telle que l'application l'écrit.
fn adresse(parametres: &[(&str, &str)]) -> String {
    let mut url = "https://yugipedia.com/api.php?format=json&formatversion=2".to_owned();
    for (cle, valeur) in parametres {
        url.push_str(&format!("&{cle}="));
        for octet in valeur.bytes() {
            if octet.is_ascii_alphanumeric() || b"-_.~".contains(&octet) {
                url.push(char::from(octet));
            } else {
                url.push_str(&format!("%{octet:02X}"));
            }
        }
    }
    url
}

/// Dépose la Set list du set dans le cache.
fn publier(lignes: &str) {
    let cache = ygo_sources::cache::actif().unwrap();
    cache.ecrire(
        &adresse(&[
            ("action", "query"),
            ("list", "prefixsearch"),
            ("pssearch", &format!("Set Card Lists:{SET}")),
            ("pslimit", "20"),
        ]),
        &serde_json::to_vec(&serde_json::json!({
            "query": { "prefixsearch": [{ "title": PAGE }] }
        }))
        .unwrap(),
    );
    let wikitexte = format!("{{{{Set list|region=EN|rarities=Ultra Rare|\n{lignes}\n}}}}");
    cache.ecrire(
        &adresse(&[
            ("action", "parse"),
            ("page", PAGE),
            ("prop", "wikitext|revid"),
            ("redirects", "true"),
        ]),
        &serde_json::to_vec(&serde_json::json!({
            "parse": { "title": PAGE, "revid": 1, "wikitext": wikitexte }
        }))
        .unwrap(),
    );
}

/// Une installation d'un classeur d'une ligne, possédée en trois exemplaires.
fn installation(paths: &Paths) {
    paths.creer_dossiers().unwrap();
    let base = ygo_db::connexion::ouvrir(paths.cardinfo_db()).unwrap();
    ygo_db::schema::creer_tout(&base, ygo_db::schema::DDL_CARDINFO).unwrap();
    base.execute(
        "INSERT INTO cards (uuid, ygoprodeck_id, card_type, atk, def, level, attribute, race) \
         VALUES ('dm', 46986414, 'monster', 2500, 2100, 7, 'DARK', 'Spellcaster')",
        [],
    )
    .unwrap();
    base.execute(
        "INSERT INTO card_texts (card_uuid, language, name) \
         VALUES ('dm', 'en', 'Dark Magician'), ('dm', 'fr', 'Magicien Sombre')",
        [],
    )
    .unwrap();
    for numero in ["TRIA-EN001", "TRIA-EN002", "TRIA-EN003"] {
        base.execute(
            "INSERT INTO set_prints (set_uuid, set_locale_id, card_uuid, set_code, rarity) \
             VALUES ('s', 1, 'dm', ?1, 'Ultra Rare')",
            [numero],
        )
        .unwrap();
    }

    let chemin = paths.classeur_db(CODE);
    let classeur = ygo_db::connexion::ouvrir(chemin).unwrap();
    ygo_db::schema::creer_tout(&classeur, ygo_db::schema::DDL_CLASSEUR).unwrap();
    classeur
        .execute(
            "INSERT INTO cards (card_uuid, set_code, rarity, set_name, name, name_fr, card_type, \
                 atk, def_val, level, attribute, race, possessed, quantite) \
             VALUES ('dm', 'TRIA-EN001', 'Ultra Rare', ?1, 'Dark Magician', 'Magicien Sombre', \
                 'monster', 2500, 2100, 7, 'DARK', 'Spellcaster', 1, 3)",
            [SET],
        )
        .unwrap();
}

/// (lignes du classeur, exemplaires possédés).
fn contenu(paths: &Paths) -> (i64, i64) {
    ygo_db::connexion::ouvrir_lecture_seule(paths.classeur_db(CODE))
        .unwrap()
        .query_row("SELECT COUNT(*), SUM(quantite) FROM cards", [], |l| {
            Ok((l.get(0)?, l.get(1)?))
        })
        .unwrap()
}

/// `n` numéros à la forme juste, qui n'existent pas : `TRIA-ENA000`…
fn inventes(n: usize) -> String {
    (0..n)
        .map(|i| {
            let lettre = ["A", "B", "C"].get(i / 1000).unwrap();
            format!(
                "TRIA-EN{lettre}{:03}; Dark Magician; Ultra Rare\n",
                i % 1000
            )
        })
        .collect()
}

#[tokio::test]
async fn une_page_vandalisee_ne_remplit_pas_un_classeur() {
    let tmp = tempfile::tempdir().unwrap();
    let paths = Paths::depuis_racine(tmp.path());
    installation(&paths);
    ygo_sources::cache::activer(&paths.cache_http());
    let client = ClientHttp::new().unwrap();
    let raretes = Priorites::depuis_paires([("Common", 1), ("Ultra Rare", 4)]);
    let passe = async |mode| -> Bilan {
        match completer(&paths, &client, CODE, &raretes, mode).await {
            Ok(Issue::Fait(b)) => b,
            autre => panic!("{autre:?}"),
        }
    };

    // C8 — 400 numéros inventés pour un classeur d'une ligne : la passe
    // automatique n'en ajoute aucun, et le dit.
    publier(&inventes(400));
    let b = passe(Mode::Prudent).await;
    assert_eq!((b.suspendus, b.absents, b.ajouts.len()), (400, 0, 0));
    assert_eq!(contenu(&paths), (1, 3));
    // À la demande, ce serait possible : un vrai set peut les avoir.
    let b = passe(Mode::Simulation).await;
    assert_eq!((b.suspendus, b.ajouts.len()), (0, 400));

    // L'essai de l'audit, 1 501 numéros : jamais, même à la demande.
    publier(&inventes(1501));
    for mode in [Mode::Prudent, Mode::Demande, Mode::Simulation] {
        let b = passe(mode).await;
        assert_eq!((b.suspendus, b.ajouts.len()), (1501, 0), "{mode:?}");
        assert_eq!(contenu(&paths), (1, 3), "{mode:?}");
    }

    // Ce qui n'a pas la forme d'un numéro du set n'est pas une carte.
    publier(
        "TRIA-EN N'IMPORTE QUOI ICI; Dark Magician; Ultra Rare\n\
         TRIA-EN0001; Dark Magician; Ultra Rare\n\
         TRIA-ENé12; Dark Magician; Ultra Rare\n\
         TRIA-EN001-2; Dark Magician; Ultra Rare\n\
         AUTR-EN002; Dark Magician; Ultra Rare",
    );
    let b = passe(Mode::Demande).await;
    assert_eq!((b.suspendus, b.absents), (0, 0));

    // C4 — un numéro de 70 000 chiffres fermait l'application.
    publier(&format!(
        "TRIA-EN001; Dark Magician; Ultra Rare\n\
         TRIA-EN{}; Dark Magician; Ultra Rare\n\
         ; Dark Magician; Ultra Rare",
        "9".repeat(70_000)
    ));
    let _ = completer(&paths, &client, CODE, &raretes, Mode::Prudent).await;
    assert_eq!(contenu(&paths), (1, 3));

    // Une page juste : ses deux cartes manquantes entrent, la possession ne
    // bouge pas.
    publier(
        "TRIA-EN001; Dark Magician; Ultra Rare\n\
         TRIA-EN002; Dark Magician; Ultra Rare\n\
         TRIA-EN003; Dark Magician; Ultra Rare",
    );
    let b = passe(Mode::Prudent).await;
    assert_eq!((b.suspendus, b.ajouts.len()), (0, 2));
    assert_eq!(contenu(&paths), (3, 3));
}

/// C5 — la petite page qui épuisait la mémoire : chaque ligne héritait d'une
/// longue liste de raretés. Refusée avant d'être recopiée.
#[test]
fn une_liste_de_raretes_demesuree_est_refusee() {
    let raretes = vec!["R"; 6000].join(",");
    let page = format!(
        "{{{{Set list|region=EN|rarities={raretes}|\n{}}}}}",
        "TRIA-EN001; Dark Magician\n".repeat(6000)
    );
    let depart = std::time::Instant::now();
    assert!(ygo_sources::yugipedia::analyser_set_list(&page).is_err());
    assert!(depart.elapsed().as_secs() < 5, "{:?}", depart.elapsed());
}
