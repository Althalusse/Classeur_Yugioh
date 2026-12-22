// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Les raretés retirées d'un classeur — 2026-12-07.
//!
//! « J'avais demandé à ce qu'on puisse retirer une rareté d'un classeur ou
//! totalement celle-ci (comme les Grand Master Rare) » : une rareté qu'on ne
//! collectionne pas n'a plus de case dans le classeur. Elle ne compte plus
//! dans ses pages ni dans ses feuilles, ni dans le total de sa tuile, ni dans
//! ses statistiques, ni dans ses listes d'envies Cardmarket, et « Tout
//! posséder » la laisse de côté.
//!
//! # Masquée, pas effacée
//!
//! Les lignes restent en base. Effacées, la Set list les rendrait au premier
//! réalignement — la passe artworks, les numéros absents et la galerie
//! recréent ce qu'elle liste —, et les remettre demanderait de tout
//! réaligner. Masquées, elles reviennent à l'instant où l'on remet la
//! rareté, avec leurs images.
//!
//! # Une possédée reste
//!
//! Une ligne de la rareté qu'on possède garde sa case : retirer une rareté ne
//! fait sortir aucune carte de la collection. L'inventaire, l'export et la
//! valeur, qui ne lisent que les possédées, ne changent donc pas.
//!
//! # Deux portées, une seule liste lue
//!
//! Chaque classeur porte sa liste dans `meta` ([`CLE`]) : c'est la seule que
//! la règle lit, et le classeur se suffit — il se déplace, va à la corbeille
//! et en revient avec elle. « De tous les classeurs » l'écrit dans chacun
//! ([`retirer_partout`]) et dans les Options (`raretes_retirees` de
//! `app_config.json`), d'où chaque classeur neuf la reçoit à sa création
//! ([`semer`]).
//!
//! # Un seul classeur : ouvert, ou depuis l'accueil
//!
//! Ouvert, son écran l'écrit par sa propre connexion ([`retirer`],
//! [`remettre`]). Depuis l'accueil, où il est fermé, le clic droit sur sa
//! tuile passe par son code (2026-12-22 : « uniquement sur le display que
//! j'ai choisi ») : [`choix_du_classeur`] dit ce qu'il peut retirer et
//! remettre, [`retirer_du_classeur`] et [`remettre_au_classeur`] le font.
//! Ni les autres classeurs ni les Options ne bougent.
//!
//! # Un seul endroit l'écrit
//!
//! [`condition`] : la clause SQL d'une ligne montrée. `classeur::charger` et
//! `classeur::nb_affichees` (cases, pages, feuilles), `accueil` (total de la
//! tuile), `statistiques`, `cardmarket::offres_du_classeur` (listes d'envies,
//! prix des lignes) et `possession` (« Tout posséder », état) la prennent
//! toutes ici.
//!
//! Les libellés se comparent sans égard à la casse, et le nom régional d'une
//! rareté vaut son jumeau (`Holographic Rare` ↔ `Ghost Rare`,
//! [`ygo_core::rarity::region::NOMS_REGIONAUX`]).

use std::collections::BTreeSet;
use std::path::Path;

use rusqlite::Connection;
use ygo_core::config::{normaliser_raretes_retirees, Config};
use ygo_core::paths::Paths;

use crate::error::{AppError, Result};

/// La clé de `meta` qui porte la liste d'un classeur — la même que dans
/// `app_config.json`.
pub const CLE: &str = "raretes_retirees";

/// Une ligne possédée, en SQL : elle garde sa case.
const POSSEDEE: &str = "(COALESCE(quantite, 0) > 0 OR COALESCE(possessed, 0) = 1)";

/// La liste d'un classeur. Vide si la clé manque ou ne se lit pas : un
/// classeur qui n'a rien retiré montre tout.
#[must_use]
pub fn du_classeur(conn: &Connection) -> Vec<String> {
    let texte: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [CLE], |l| l.get(0))
        .ok();
    let Some(texte) = texte else {
        return Vec::new();
    };
    let noms: Vec<String> = serde_json::from_str(&texte).unwrap_or_default();
    normaliser_raretes_retirees(noms.iter().map(String::as_str))
}

/// Écrit la liste d'un classeur, normalisée ; vide, la clé s'efface. Rend la
/// liste écrite.
///
/// # Errors
///
/// Si `meta` n'a pas pu être écrite.
pub fn definir(conn: &Connection, noms: &[String]) -> Result<Vec<String>> {
    let liste = normaliser_raretes_retirees(noms.iter().map(String::as_str));
    if !crate::numeros_deduits::a_meta(conn)? {
        if liste.is_empty() {
            return Ok(liste);
        }
        conn.execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)")?;
    }
    if liste.is_empty() {
        conn.execute("DELETE FROM meta WHERE key = ?1", [CLE])?;
    } else {
        conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            (CLE, serde_json::to_string(&liste)?),
        )?;
    }
    Ok(liste)
}

/// Retire une rareté d'un classeur. Rend `true` si sa liste a changé.
///
/// # Errors
///
/// Si `meta` n'a pas pu être écrite.
pub fn retirer(conn: &Connection, rarete: &str) -> Result<bool> {
    let rarete = rarete.trim();
    let mut liste = du_classeur(conn);
    if rarete.is_empty() || liste.iter().any(|n| n.eq_ignore_ascii_case(rarete)) {
        return Ok(false);
    }
    liste.push(rarete.to_owned());
    definir(conn, &liste)?;
    Ok(true)
}

/// Remet une rareté dans un classeur. Rend `true` si elle en était retirée.
///
/// # Errors
///
/// Si `meta` n'a pas pu être écrite.
pub fn remettre(conn: &Connection, rarete: &str) -> Result<bool> {
    let rarete = rarete.trim();
    let liste = du_classeur(conn);
    let reste: Vec<String> = liste
        .iter()
        .filter(|n| !n.eq_ignore_ascii_case(rarete))
        .cloned()
        .collect();
    if reste.len() == liste.len() {
        return Ok(false);
    }
    definir(conn, &reste)?;
    Ok(true)
}

/// Retire une rareté d'**un seul** classeur, fermé, par son code. Rend
/// `true` si sa liste a changé.
///
/// # Errors
///
/// Si le classeur n'existe pas, ou n'a pas pu être écrit.
pub fn retirer_du_classeur(paths: &Paths, code: &str, rarete: &str) -> Result<bool> {
    retirer(&ouvrir_existant(paths, code)?, rarete)
}

/// Remet une rareté dans **un seul** classeur, fermé, par son code. Rend
/// `true` si elle en était retirée.
///
/// # Errors
///
/// Comme [`retirer_du_classeur`].
pub fn remettre_au_classeur(paths: &Paths, code: &str, rarete: &str) -> Result<bool> {
    remettre(&ouvrir_existant(paths, code)?, rarete)
}

/// Un classeur, en écriture. Absent, c'est une erreur :
/// `connexion::ouvrir` créerait un classeur vide à sa place.
fn ouvrir_existant(paths: &Paths, code: &str) -> Result<Connection> {
    let chemin = paths.classeur_db(code);
    if !chemin.is_file() {
        return Err(AppError::Creation("classeur introuvable".to_owned()));
    }
    Ok(ygo_db::connexion::ouvrir(chemin)?)
}

/// Les formes comparées d'une liste : chaque libellé et son jumeau
/// régional, en minuscules ASCII — celles que rend `LOWER()` en SQLite.
fn formes(noms: &[String]) -> BTreeSet<String> {
    let mut formes = BTreeSet::new();
    for nom in noms {
        let nom = nom.trim();
        if nom.is_empty() {
            continue;
        }
        formes.insert(nom.to_ascii_lowercase());
        for (ocg, tcg) in ygo_core::rarity::region::NOMS_REGIONAUX {
            if nom.eq_ignore_ascii_case(ocg) {
                formes.insert(tcg.to_ascii_lowercase());
            } else if nom.eq_ignore_ascii_case(tcg) {
                formes.insert(ocg.to_ascii_lowercase());
            }
        }
    }
    formes
}

/// La liste SQL des formes, `'a', 'b'`, apostrophes doublées
/// (`Collector's Rare`).
fn liste_sql(formes: &BTreeSet<String>) -> String {
    formes
        .iter()
        .map(|f| format!("'{}'", f.replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(", ")
}

/// La clause SQL d'une ligne **montrée**, pour une liste donnée : `1` quand
/// rien n'est retiré, sinon « sa rareté n'est pas retirée, ou elle est
/// possédée ».
///
/// ```
/// use ygo_app::raretes_retirees::clause_visible;
///
/// assert_eq!(clause_visible(&[]), "1");
/// let clause = clause_visible(&["Collector's Rare".to_owned()]);
/// assert!(clause.contains("NOT IN ('collector''s rare')"));
/// // Le nom régional vaut son jumeau.
/// assert!(clause_visible(&["Ghost Rare".to_owned()]).contains("'holographic rare'"));
/// ```
#[must_use]
pub fn clause_visible(noms: &[String]) -> String {
    let formes = formes(noms);
    if formes.is_empty() {
        return "1".to_owned();
    }
    format!(
        "(LOWER(TRIM(COALESCE(rarity, ''))) NOT IN ({}) OR {POSSEDEE})",
        liste_sql(&formes)
    )
}

/// La clause d'une ligne montrée dans **ce** classeur — cf. l'en-tête du
/// module pour qui la prend.
#[must_use]
pub fn condition(conn: &Connection) -> String {
    clause_visible(&du_classeur(conn))
}

/// Une rareté retirée d'un classeur, et ce que cela fait à ses lignes — ou,
/// dans [`Choix::a_retirer`], ce que son retrait leur ferait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retiree {
    /// Le libellé, tel que la liste l'écrit.
    pub nom: String,
    /// Les lignes qui n'ont plus de case.
    pub masquees: usize,
    /// Les lignes gardées parce que possédées.
    pub gardees: usize,
    /// Retirée aussi de tous les classeurs, dans les Options ?
    pub partout: bool,
}

/// Les raretés retirées d'un classeur, avec leurs comptes : ce que l'écran
/// du classeur en dit. `globales` : la liste des Options.
///
/// # Errors
///
/// Si la table `cards` est illisible.
pub fn bilan(conn: &Connection, globales: &[String]) -> Result<Vec<Retiree>> {
    du_classeur(conn)
        .into_iter()
        .map(|nom| peser(conn, nom, globales))
        .collect()
}

/// Les lignes d'une rareté : celles que son retrait masque, celles qu'il
/// laisse.
fn peser(conn: &Connection, nom: String, globales: &[String]) -> Result<Retiree> {
    let sql = format!(
        "SELECT COALESCE(SUM(NOT {POSSEDEE}), 0), COALESCE(SUM({POSSEDEE}), 0) \
         FROM cards WHERE LOWER(TRIM(COALESCE(rarity, ''))) IN ({})",
        liste_sql(&formes(std::slice::from_ref(&nom)))
    );
    let (masquees, gardees): (i64, i64) =
        conn.query_row(&sql, [], |l| Ok((l.get(0)?, l.get(1)?)))?;
    Ok(Retiree {
        partout: globales.iter().any(|g| g.eq_ignore_ascii_case(&nom)),
        nom,
        masquees: usize::try_from(masquees).unwrap_or(0),
        gardees: usize::try_from(gardees).unwrap_or(0),
    })
}

/// Ce qu'un classeur peut retirer, et ce qu'il peut remettre — le menu de sa
/// tuile, à l'accueil (2026-12-22).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choix {
    /// Les raretés qu'il montre, dans l'ordre des statistiques.
    pub a_retirer: Vec<Retiree>,
    /// Les raretés retirées qui touchent une de ses lignes. Retirée de tous
    /// les classeurs, la Grand Master Rare n'a rien à dire à un set qui n'en
    /// a pas.
    pub a_remettre: Vec<Retiree>,
}

/// Le [`Choix`] d'un classeur. `globales` : la liste des Options.
///
/// Une rareté retirée dont il reste des possédées se remet, elle ne se
/// retire pas une seconde fois.
///
/// # Errors
///
/// Si la table `cards` est illisible.
pub fn choix(conn: &Connection, globales: &[String]) -> Result<Choix> {
    let deja = formes(&du_classeur(conn));
    let mut a_retirer = libelles(conn)?
        .into_iter()
        .filter(|nom| !deja.contains(&nom.to_ascii_lowercase()))
        .map(|nom| peser(conn, nom, globales))
        .collect::<Result<Vec<_>>>()?;
    a_retirer.sort_by_key(|r| crate::statistiques::rang_rarete(&r.nom));
    let mut a_remettre = bilan(conn, globales)?;
    a_remettre.retain(|r| r.masquees + r.gardees > 0);
    Ok(Choix {
        a_retirer,
        a_remettre,
    })
}

/// Le [`Choix`] d'un classeur fermé, par son code. Un classeur illisible n'a
/// rien à proposer.
#[must_use]
pub fn choix_du_classeur(paths: &Paths, code: &str) -> Choix {
    let globales = Config::charger(paths.app_config()).raretes_retirees();
    ygo_db::connexion::ouvrir_lecture_seule(paths.classeur_db(code))
        .ok()
        .and_then(|conn| choix(&conn, &globales).ok())
        .unwrap_or_default()
}

/// Les raretés d'un classeur, sans doublon (casse ignorée) et triées.
fn libelles(conn: &Connection) -> Result<Vec<String>> {
    let mut requete = conn.prepare(
        "SELECT DISTINCT TRIM(rarity) FROM cards WHERE COALESCE(TRIM(rarity), '') <> ''",
    )?;
    let noms = requete
        .query_map([], |l| l.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(normaliser_raretes_retirees(noms.iter().map(String::as_str)))
}

/// Ce qu'un retrait — ou une remise — dans tous les classeurs a fait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Partout {
    /// Les classeurs dont la liste a changé.
    pub classeurs: usize,
    /// Les classeurs qu'on n'a pas pu écrire, avec la raison.
    pub echecs: Vec<String>,
}

/// Retire une rareté de **tous** les classeurs, et des Options pour ceux
/// qu'on créera.
///
/// `ouvert` : le classeur dont l'écran tient la connexion en écriture —
/// écrit par elle (règle R3, un écrivain par base).
///
/// # Errors
///
/// Si `app_config.json` n'a pas pu être écrit. Un classeur illisible ne
/// bloque pas les autres : il est nommé dans [`Partout::echecs`].
pub fn retirer_partout(
    paths: &Paths,
    rarete: &str,
    ouvert: Option<(&str, &Connection)>,
) -> Result<Partout> {
    partout(paths, rarete, ouvert, true)
}

/// Remet une rareté dans **tous** les classeurs, et la sort des Options.
///
/// # Errors
///
/// Comme [`retirer_partout`].
pub fn remettre_partout(
    paths: &Paths,
    rarete: &str,
    ouvert: Option<(&str, &Connection)>,
) -> Result<Partout> {
    partout(paths, rarete, ouvert, false)
}

/// Le corps commun de [`retirer_partout`] et [`remettre_partout`].
fn partout(
    paths: &Paths,
    rarete: &str,
    ouvert: Option<(&str, &Connection)>,
    retrait: bool,
) -> Result<Partout> {
    let rarete = rarete.trim();
    if rarete.is_empty() {
        return Ok(Partout::default());
    }
    let config = Config::charger(paths.app_config());
    let mut globales = config.raretes_retirees();
    if retrait {
        globales.push(rarete.to_owned());
    } else {
        globales.retain(|g| !g.eq_ignore_ascii_case(rarete));
    }
    config.definir_raretes_retirees(&globales)?;

    let basculer = |conn: &Connection| {
        if retrait {
            retirer(conn, rarete)
        } else {
            remettre(conn, rarete)
        }
    };
    let mut bilan = Partout::default();
    for code in paths.classeurs_existants() {
        let resultat = match ouvert {
            Some((ouvert, conn)) if ouvert.eq_ignore_ascii_case(&code) => basculer(conn),
            _ => ygo_db::connexion::ouvrir(paths.classeur_db(&code))
                .map_err(crate::AppError::from)
                .and_then(|conn| basculer(&conn)),
        };
        match resultat {
            Ok(true) => bilan.classeurs += 1,
            Ok(false) => {}
            Err(e) => {
                tracing::warn!(classeur = %code, erreur = %e, "raretés retirées non écrites");
                bilan.echecs.push(format!("{code} : {e}"));
            }
        }
    }
    Ok(bilan)
}

/// Ce qu'un classeur neuf reçoit : les raretés retirées de tous les
/// classeurs. Rien à écrire quand les Options n'en retirent aucune.
///
/// # Errors
///
/// Si le classeur n'a pas pu être écrit.
pub fn semer(paths: &Paths, chemin_db: &Path) -> Result<()> {
    let globales = Config::charger(paths.app_config()).raretes_retirees();
    if globales.is_empty() {
        return Ok(());
    }
    let conn = ygo_db::connexion::ouvrir(chemin_db)?;
    definir(&conn, &globales)?;
    Ok(())
}

/// Les raretés présentes dans les classeurs, sans doublon et triées : ce que
/// les Options proposent de retirer partout — les raretés venues de
/// Yugipedia (`Grand Master Rare`) n'étant pas toutes dans la liste des
/// priorités. Un classeur illisible est passé.
#[must_use]
pub fn presentes(paths: &Paths) -> Vec<String> {
    let mut noms: Vec<String> = Vec::new();
    for code in paths.classeurs_existants() {
        let Ok(conn) = ygo_db::connexion::ouvrir_lecture_seule(paths.classeur_db(&code)) else {
            continue;
        };
        noms.extend(libelles(&conn).unwrap_or_default());
    }
    normaliser_raretes_retirees(noms.iter().map(String::as_str))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// Un classeur de quelques lignes : (rareté, quantité).
    fn classeur(lignes: &[(&str, i64)]) -> Connection {
        let conn = ygo_db::connexion::en_memoire().unwrap();
        ygo_db::schema::creer_tout(&conn, ygo_db::schema::DDL_CLASSEUR).unwrap();
        for (i, (rarete, quantite)) in lignes.iter().enumerate() {
            conn.execute(
                "INSERT INTO cards (set_code, rarity, name, card_image_id, possessed, quantite, \
                                    sort_order) VALUES (?1, ?2, 'Carte', 1, ?3, ?4, ?5)",
                (
                    format!("LOCH-JP{:03}", i + 1),
                    rarete,
                    i64::from(*quantite > 0),
                    quantite,
                    i64::try_from(i).unwrap(),
                ),
            )
            .unwrap();
        }
        conn
    }

    /// Une installation : un classeur d'une Grand Master Rare par code.
    fn installation(codes: &[&str]) -> (tempfile::TempDir, Paths) {
        let dossier = tempfile::tempdir().unwrap();
        let paths = Paths::depuis_racine(dossier.path());
        for code in codes {
            let chemin = paths.classeur_db(code);
            std::fs::create_dir_all(chemin.parent().unwrap()).unwrap();
            let conn = Connection::open(&chemin).unwrap();
            ygo_db::schema::creer_tout(&conn, ygo_db::schema::DDL_CLASSEUR).unwrap();
            conn.execute(
                "INSERT INTO cards (set_code, rarity, card_image_id) \
                 VALUES ('X-JP001', 'Grand Master Rare', 1)",
                (),
            )
            .unwrap();
        }
        (dossier, paths)
    }

    fn montrees(conn: &Connection) -> Vec<String> {
        let sql = format!(
            "SELECT rarity FROM cards WHERE {} ORDER BY rowid",
            condition(conn)
        );
        let mut q = conn.prepare(&sql).unwrap();
        q.query_map([], |l| l.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn retirer_masque_la_rarete_sauf_les_possedees() {
        let conn = classeur(&[
            ("Ultra Rare", 0),
            ("Grand Master Rare", 0),
            ("grand master rare ", 0),
            ("Grand Master Rare", 1),
            ("Secret Rare", 2),
        ]);
        assert_eq!(montrees(&conn).len(), 5, "rien de retiré : tout est montré");
        assert!(retirer(&conn, "Grand Master Rare").unwrap());
        assert!(
            !retirer(&conn, " grand master RARE").unwrap(),
            "déjà retirée"
        );
        assert_eq!(
            montrees(&conn),
            ["Ultra Rare", "Grand Master Rare", "Secret Rare"],
            "la possédée garde sa case"
        );
        assert_eq!(
            bilan(&conn, &[]).unwrap(),
            [Retiree {
                nom: "Grand Master Rare".to_owned(),
                masquees: 2,
                gardees: 1,
                partout: false,
            }]
        );
        assert!(remettre(&conn, "GRAND MASTER RARE").unwrap());
        assert!(!remettre(&conn, "Grand Master Rare").unwrap());
        assert_eq!(montrees(&conn).len(), 5, "remise : tout revient");
        assert!(du_classeur(&conn).is_empty());
        let cle: i64 = conn
            .query_row("SELECT COUNT(*) FROM meta WHERE key = ?1", [CLE], |l| {
                l.get(0)
            })
            .unwrap();
        assert_eq!(cle, 0, "une liste vide efface sa clé");
    }

    #[test]
    fn le_nom_regional_vaut_son_jumeau() {
        let conn = classeur(&[("Holographic Rare", 0), ("Ghost Rare", 0), ("Rare", 0)]);
        retirer(&conn, "Ghost Rare").unwrap();
        assert_eq!(montrees(&conn), ["Rare"]);
    }

    #[test]
    fn une_liste_illisible_ne_retire_rien() {
        let conn = classeur(&[("Rare", 0)]);
        conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, 'pas du JSON')",
            [CLE],
        )
        .unwrap();
        assert!(du_classeur(&conn).is_empty());
        assert_eq!(condition(&conn), "1");
        // Et la première écriture la remplace.
        assert!(retirer(&conn, "Rare").unwrap());
        assert_eq!(du_classeur(&conn), ["Rare"]);
    }

    #[test]
    fn un_classeur_sans_meta_la_recoit_a_la_premiere_ecriture() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE cards (rarity TEXT, possessed INTEGER, quantite INTEGER)")
            .unwrap();
        assert!(du_classeur(&conn).is_empty());
        assert!(
            definir(&conn, &[]).unwrap().is_empty(),
            "rien à écrire, rien de créé"
        );
        assert!(!crate::numeros_deduits::a_meta(&conn).unwrap());
        assert!(retirer(&conn, "Rare").unwrap());
        assert_eq!(du_classeur(&conn), ["Rare"]);
    }

    /// Le menu d'une tuile : les raretés du classeur, dans l'ordre des
    /// statistiques et avec leurs comptes, puis celles à remettre.
    #[test]
    fn le_choix_separe_ce_qui_se_retire_et_ce_qui_se_remet() {
        fn lignes(raretes: &[Retiree]) -> Vec<(&str, usize, usize)> {
            raretes
                .iter()
                .map(|r| (r.nom.as_str(), r.masquees, r.gardees))
                .collect()
        }
        let conn = classeur(&[
            ("Grand Master Rare", 0),
            ("Ultra Rare", 0),
            ("ultra rare ", 0),
            ("Common", 0),
            ("Grand Master Rare", 1),
            ("", 0),
        ]);
        let avant = choix(&conn, &[]).unwrap();
        assert_eq!(
            lignes(&avant.a_retirer),
            [
                ("Common", 1, 0),
                ("Ultra Rare", 2, 0),
                ("Grand Master Rare", 1, 1)
            ]
        );
        assert!(avant.a_remettre.is_empty());

        retirer(&conn, "Grand Master Rare").unwrap();
        // Retirée partout, mais absente de ce classeur : rien à remettre.
        retirer(&conn, "Starlight Rare").unwrap();
        let apres = choix(&conn, &["Starlight Rare".to_owned()]).unwrap();
        assert_eq!(
            lignes(&apres.a_retirer),
            [("Common", 1, 0), ("Ultra Rare", 2, 0)],
            "la possédée gardée ne la fait pas reproposer au retrait"
        );
        assert_eq!(lignes(&apres.a_remettre), [("Grand Master Rare", 1, 1)]);
    }

    /// « Uniquement sur le display que j'ai choisi » : ni l'autre classeur ni
    /// les Options ne bougent.
    #[test]
    fn un_seul_classeur_par_son_code() {
        let (_dossier, paths) = installation(&["LOCH-JP", "LOCR-JP"]);
        let liste = |code: &str| du_classeur(&Connection::open(paths.classeur_db(code)).unwrap());

        assert!(retirer_du_classeur(&paths, "LOCH-JP", "Grand Master Rare").unwrap());
        assert!(!retirer_du_classeur(&paths, "LOCH-JP", "Grand Master Rare").unwrap());
        assert_eq!(liste("LOCH-JP"), ["Grand Master Rare"]);
        assert!(liste("LOCR-JP").is_empty());
        assert!(Config::charger(paths.app_config())
            .raretes_retirees()
            .is_empty());
        assert_eq!(choix_du_classeur(&paths, "LOCH-JP").a_remettre.len(), 1);
        assert_eq!(choix_du_classeur(&paths, "LOCR-JP").a_retirer.len(), 1);

        assert!(remettre_au_classeur(&paths, "LOCH-JP", "Grand Master Rare").unwrap());
        assert!(liste("LOCH-JP").is_empty());

        // Un classeur qui n'existe plus ne renaît pas vide.
        assert!(retirer_du_classeur(&paths, "MAMO", "Grand Master Rare").is_err());
        assert!(!paths.dossier_classeur("MAMO").exists());
        assert_eq!(choix_du_classeur(&paths, "MAMO"), Choix::default());
    }

    /// « De tous les classeurs » : chaque classeur, les Options, et le
    /// classeur créé ensuite ; puis tout se remet.
    #[test]
    fn partout_puis_un_classeur_neuf() {
        let (_dossier, paths) = installation(&["LOCH-JP", "LOCR-JP"]);
        // LOCH-JP est ouvert : il passe par sa connexion.
        let ouvert = Connection::open(paths.classeur_db("LOCH-JP")).unwrap();
        let fait =
            retirer_partout(&paths, "Grand Master Rare", Some(("LOCH-JP", &ouvert))).unwrap();
        assert_eq!(fait.classeurs, 2);
        assert!(fait.echecs.is_empty());
        assert_eq!(
            Config::charger(paths.app_config()).raretes_retirees(),
            ["Grand Master Rare"]
        );
        assert_eq!(du_classeur(&ouvert), ["Grand Master Rare"]);
        let locr = Connection::open(paths.classeur_db("LOCR-JP")).unwrap();
        assert_eq!(du_classeur(&locr), ["Grand Master Rare"]);
        assert!(bilan(&locr, &["grand master rare".to_owned()]).unwrap()[0].partout);
        assert_eq!(presentes(&paths), ["Grand Master Rare"]);

        // Un classeur neuf reçoit la liste des Options.
        let neuf = paths.classeur_db("MAMO");
        std::fs::create_dir_all(neuf.parent().unwrap()).unwrap();
        ygo_db::schema::creer_tout(
            &Connection::open(&neuf).unwrap(),
            ygo_db::schema::DDL_CLASSEUR,
        )
        .unwrap();
        semer(&paths, &neuf).unwrap();
        assert_eq!(
            du_classeur(&Connection::open(&neuf).unwrap()),
            ["Grand Master Rare"]
        );

        // Remise partout : les trois classeurs, et les Options.
        let remis = remettre_partout(&paths, "grand master rare", None).unwrap();
        assert_eq!(remis.classeurs, 3);
        assert!(Config::charger(paths.app_config())
            .raretes_retirees()
            .is_empty());
        assert!(du_classeur(&locr).is_empty());
        assert!(du_classeur(&ouvert).is_empty());
    }
}
