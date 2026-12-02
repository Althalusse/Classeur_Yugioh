// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Les sets OCG que la base n'a pas encore, proposés via Yugipedia.
//!
//! # Pourquoi — 2026-11-26
//!
//! `cardinfo.db` vient de YGOJSON, **figée au 2026-04-07**, et YGOPRODeck,
//! qui supplée pour le TCG ([`crate::sets_hors_base`]), ne connaît pas les
//! sets OCG. « Original Artwork Collection (OCG) Booster Box n'apparaît pas
//! dans la liste des classeurs » : `YAC1`, sorti le 2026-09-26, n'avait
//! aucune source qui le propose. Relevé du même jour : douze autres dans ce
//! cas — `WPP7`, `BETB`, `LPG2`, `26EP`, `UT01`, `26LP`, `DBGV`, `YAS1` à
//! `YAS3`, `IMPH`, `VP26`. Yugipedia les a tous : leur Set list OCG-JP pour
//! les bâtir (`creation::creer_depuis_yugipedia`), et la page « Set
//! chronology » pour savoir qu'ils existent
//! ([`ygo_sources::yugipedia::chronologie`]).
//!
//! # La logique des sets TCG hors base, telle quelle — 2026-11-27
//!
//! « Je ne comprends pas l'intérêt de devoir cliquer sur “Chercher sur
//! Yugipedia” », « ça aurait dû suivre la logique des précédentes
//! fonctions ». La 2.0.17 ajoutait une recherche à la main (un bouton, par nom
//! puis par code) à la chronologie relue à l'ouverture de l'écran : la
//! première supposait de savoir le set sorti, et toutes deux doublaient un
//! mécanisme qui existait déjà pour le TCG. Ce module reprend donc celui de
//! [`crate::sets_hors_base`], point par point :
//!
//! - un fichier, `bdd/sets_yugipedia.json`, **recalculé en entier**
//!   ([`rafraichir`]) pendant la MAJ BDD, et par l'écran de création quand il
//!   manque, date de plus d'une semaine — la durée de cache de la chronologie,
//!   [`PEREMPTION`] — ou est plus ancien que la base ([`a_rafraichir`]) ;
//! - l'écran le lit sans réseau ; ses sets y sont marqués « via Yugipedia »,
//!   comme les autres « via YGOPRODeck » ; aucun bouton ;
//! - au plus deux requêtes par recalcul : la chronologie, gardée une semaine
//!   dans le cache HTTP, puis les Set lists des sets retenus, cinquante par
//!   requête ([`ygo_sources::yugipedia::set_lists`]), gardées trente jours.
//!
//! Un set tout juste sorti apparaît quand la chronologie l'a — comme un set
//! TCG quand YGOPRODeck le liste.
//!
//! # Ce que ce module retient
//!
//! Les sets OCG de la chronologie ([`candidats`]) :
//!
//! - sortis depuis le gel de YGOJSON ([`DEPUIS`]), annoncés compris, à la
//!   précision de leur date — `October 2026` vaut pour tout le mois ;
//! - d'une abréviation simple, deux à six capitales ou chiffres, qu'**aucune
//!   autre** ligne ne porte : `BETB-S` (paquet bonus, lu avec son booster par
//!   `numeros_absents`), `26TP-2` (volume), `VJMP` ou `26YA` (séries de
//!   promotions sous un même préfixe) restent dehors ;
//! - dont le code — l'abréviation suivie de `-JP` — n'apparaît **nulle part**
//!   dans la base, ni en préfixe de locale ni en préfixe de numéro
//!   ([`codes_ocg_de_la_base`]) ;
//! - dont la Set list existe et porte ce code en majorité ([`retenir`],
//!   [`code_du_set`]).
//!
//! # Ce qui ne peut pas entrer en conflit
//!
//! Un code que la base porte n'est jamais repris d'ici, y compris quand la
//! base a été reconstruite après le calcul du fichier : le sélecteur filtre
//! une seconde fois. Une base illisible, ou une chronologie qui ne donne plus
//! aucun set OCG — page déplacée, structure changée —, n'écrit **pas** de
//! fichier : la liste se viderait.
//!
//! # Le code devient un nom de dossier
//!
//! `bdd/classeur_creer/<code>/` : un code venu d'une source que l'appli ne
//! contrôle pas n'est retenu qu'à la forme `XXXX-JP` — deux à six lettres
//! majuscules ou chiffres, un tiret, deux lettres ([`code_valide`]). Ni `..`
//! ni séparateur de chemin n'y entre, à l'écriture du fichier comme à sa
//! relecture.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use ygo_core::paths::Paths;
use ygo_sources::yugipedia::chronologie::SetChronologie;
use ygo_sources::yugipedia::EntreeSetList;
use ygo_sources::ClientHttp;

use crate::error::{AppError, Result};
use crate::sets_hors_base::DEPUIS;

/// Nom du fichier, dans `bdd/`.
pub const FICHIER: &str = "sets_yugipedia.json";

/// Âge au-delà duquel le fichier est recalculé — la durée de cache de la
/// chronologie, pour ne jamais demander plus souvent que le cache ne garde.
pub const PEREMPTION: Duration = ygo_sources::cache::DUREE_CHRONOLOGIE;

/// Préfixe des pages de Set list.
const PREFIXE_PAGE: &str = "Set Card Lists:";

/// Suffixe des pages lues ici : l'OCG japonais.
const SUFFIXE_PAGE: &str = " (OCG-JP)";

/// Un set retenu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetYugipedia {
    /// Code du classeur — `YAC1-JP`.
    pub code: String,
    /// Nom du set, tel que Yugipedia l'écrit — `Original Artwork Collection`.
    pub nom: String,
    /// La page lue — `Set Card Lists:Original Artwork Collection (OCG-JP)`.
    pub page: String,
    /// Numéros distincts de la page sous ce code.
    pub nb_cartes: usize,
    /// Sortie, à la précision de la chronologie — `2026-09-26`, `2026-10`.
    /// Vide dans un fichier écrit par la 2.0.17.
    #[serde(default)]
    pub sortie: String,
}

/// Le contenu du fichier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Fichier {
    /// Format du fichier.
    version: u32,
    /// La date de gel appliquée — absente d'un fichier de la 2.0.17, qui se
    /// lit encore mais se recalcule.
    #[serde(default)]
    depuis: String,
    /// Les sets retenus, triés par code.
    sets: Vec<SetYugipedia>,
}

/// Un set de la chronologie à proposer, avant lecture de sa Set list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidat {
    /// Code du classeur — `IMPH-JP`.
    pub code: String,
    /// Nom du set, titre de sa page — `Immortal Phoenix`.
    pub nom: String,
    /// Sortie, à la précision de la chronologie.
    pub sortie: String,
}

/// Chemin du fichier.
#[must_use]
pub fn chemin(paths: &Paths) -> PathBuf {
    paths.bdd().join(FICHIER)
}

/// Le code est-il un code de classeur OCG sûr — `XXXX-JP` ?
///
/// ```
/// use ygo_app::sets_yugipedia::code_valide;
/// assert!(code_valide("YAC1-JP"));
/// assert!(code_valide("LOCH-JP"));
/// assert!(!code_valide("YAC1"));
/// assert!(!code_valide("yac1-jp"));
/// assert!(!code_valide("../YAC1-JP"));
/// assert!(!code_valide("YAC1-JP001"));
/// ```
#[must_use]
pub fn code_valide(code: &str) -> bool {
    let Some((set, region)) = code.split_once('-') else {
        return false;
    };
    (2..=6).contains(&set.len())
        && set
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && region.len() == 2
        && region.bytes().all(|b| b.is_ascii_uppercase())
}

/// Le nom du set d'après le titre de sa page.
///
/// ```
/// use ygo_app::sets_yugipedia::nom_de_la_page;
/// assert_eq!(
///     nom_de_la_page("Set Card Lists:Original Artwork Collection (OCG-JP)"),
///     Some("Original Artwork Collection")
/// );
/// assert_eq!(nom_de_la_page("Set Card Lists:Rarity Collection 5 (TCG-EN)"), None);
/// ```
#[must_use]
pub fn nom_de_la_page(titre: &str) -> Option<&str> {
    titre
        .strip_prefix(PREFIXE_PAGE)?
        .strip_suffix(SUFFIXE_PAGE)
        .map(str::trim)
        .filter(|nom| !nom.is_empty())
}

/// Les sets OCG de la chronologie à proposer — fonction **pure**.
///
/// Retient une ligne sortie le jour de `depuis` ou après (à la précision de sa
/// date), d'abréviation simple et unique dans la chronologie, dont le code
/// n'est pas dans `exclus` — ceux que la base porte. Un code n'est rendu
/// qu'une fois, dans l'ordre de la page.
///
/// ```
/// use std::collections::HashSet;
/// use ygo_app::sets_yugipedia::candidats;
/// use ygo_sources::yugipedia::chronologie::SetChronologie;
/// let ligne = |abr: &str, nom: &str, sortie: &str| SetChronologie {
///     abreviation: abr.to_owned(),
///     nom: nom.to_owned(),
///     genre: String::new(),
///     sortie: Some(sortie.to_owned()),
/// };
/// let chronologie = vec![
///     ligne("IMPH", "Immortal Phoenix", "2026-10-31"),
///     ligne("IMPH-S", "Immortal Phoenix +1 Expansion Pack", "2026-10-31"),
///     ligne("RV01", "Revolution Booster", "2026-05-30"),
/// ];
/// let base: HashSet<String> = ["RV01-JP".to_owned()].into();
/// let retenus = candidats(&chronologie, &base, "2026-04-07");
/// assert_eq!(retenus.len(), 1);
/// assert_eq!(retenus[0].code, "IMPH-JP");
/// assert_eq!(retenus[0].sortie, "2026-10-31");
/// ```
#[must_use]
pub fn candidats(
    chronologie: &[SetChronologie],
    exclus: &HashSet<String>,
    depuis: &str,
) -> Vec<Candidat> {
    let mut occurrences: HashMap<String, usize> = HashMap::new();
    for ligne in chronologie {
        *occurrences
            .entry(ligne.abreviation.trim().to_uppercase())
            .or_default() += 1;
    }
    let mut vus = HashSet::new();
    let mut retenus = Vec::new();
    for ligne in chronologie {
        let abreviation = ligne.abreviation.trim().to_uppercase();
        let simple = (2..=6).contains(&abreviation.len())
            && abreviation.bytes().all(|o| o.is_ascii_alphanumeric());
        if !simple || occurrences.get(&abreviation).copied().unwrap_or(0) != 1 {
            continue;
        }
        let Some(sortie) = ligne.sortie.as_deref() else {
            continue;
        };
        // `2026-10` se compare au mois de `depuis`, `2026` à son année.
        let seuil = depuis.get(..sortie.len()).unwrap_or(depuis);
        if sortie < seuil {
            continue;
        }
        let code = format!("{abreviation}-JP");
        let nom = ligne.nom.trim();
        if nom.is_empty() || !code_valide(&code) || exclus.contains(&code) {
            continue;
        }
        if vus.insert(code.clone()) {
            retenus.push(Candidat {
                code,
                nom: nom.to_owned(),
                sortie: sortie.to_owned(),
            });
        }
    }
    retenus
}

/// Les titres de Set list possibles d'un set : son nom de page, et ce nom sans
/// la précision « (set) » que Yugipedia ajoute aux homonymes.
fn pages_possibles(nom: &str) -> Vec<String> {
    let mut titres = vec![format!("{PREFIXE_PAGE}{nom}{SUFFIXE_PAGE}")];
    if let Some(court) = nom.strip_suffix(" (set)") {
        titres.push(format!("{PREFIXE_PAGE}{court}{SUFFIXE_PAGE}"));
    }
    titres
}

/// Le code d'une Set list : le préfixe que porte la majorité de ses numéros
/// japonais (`YAC1-JP001`, `YAC1-JPMB28` → `YAC1-JP`), et le nombre de ses
/// numéros distincts — fonction **pure**. `None` sans numéro japonais, ou si
/// le préfixe n'est pas un code sûr ([`code_valide`]).
#[must_use]
pub fn code_du_set(entrees: &[EntreeSetList]) -> Option<(String, usize)> {
    let mut par_prefixe: BTreeMap<String, HashSet<String>> = BTreeMap::new();
    for e in entrees {
        let numero = e.numero.trim().to_uppercase();
        let prefixe = crate::numeros_absents::prefixe_numero(&numero);
        // Un numéro sans rien après sa région n'en est pas un.
        if !prefixe.ends_with("-JP") || numero.len() <= prefixe.len() {
            continue;
        }
        par_prefixe.entry(prefixe).or_default().insert(numero);
    }
    // Le plus de numéros ; à égalité, le premier dans l'ordre des codes.
    par_prefixe
        .into_iter()
        .max_by(|(pa, a), (pb, b)| a.len().cmp(&b.len()).then_with(|| pb.cmp(pa)))
        .map(|(prefixe, numeros)| (prefixe, numeros.len()))
        .filter(|(prefixe, _)| code_valide(prefixe))
}

/// Les sets retenus parmi les candidats, d'après leurs Set lists — fonction
/// **pure** : la page existe (sous le nom du set, ou sans « (set) ») et la
/// majorité de ses numéros porte le code du candidat. Triés par code.
#[must_use]
pub fn retenir(
    candidats: &[Candidat],
    lues: &HashMap<String, (String, Vec<EntreeSetList>)>,
) -> Vec<SetYugipedia> {
    let mut sets: Vec<SetYugipedia> = candidats
        .iter()
        .filter_map(|candidat| {
            let Some((page, entrees)) = pages_possibles(&candidat.nom)
                .iter()
                .find_map(|t| lues.get(t))
            else {
                tracing::debug!(code = %candidat.code, nom = %candidat.nom,
                    "set de la chronologie sans Set list OCG-JP");
                return None;
            };
            match code_du_set(entrees) {
                Some((code, nb_cartes)) if code == candidat.code => Some(SetYugipedia {
                    code,
                    nom: nom_de_la_page(page).unwrap_or(&candidat.nom).to_owned(),
                    page: page.clone(),
                    nb_cartes,
                    sortie: candidat.sortie.clone(),
                }),
                autre => {
                    tracing::debug!(code = %candidat.code, lu = ?autre,
                        "Set list d'un autre code : set écarté");
                    None
                }
            }
        })
        .collect();
    sets.sort_by(|a, b| a.code.cmp(&b.code));
    sets
}

/// Les codes OCG que la base porte, en préfixe de locale ou de numéro —
/// `RV01-JP`, ou `AW02-JP` pour `AW02-JPM01`.
///
/// Les deux sources, comme [`crate::sets_hors_base::codes_de_la_base`] : une
/// locale japonaise sans préfixe (« World Premiere Pack 2026 », coquille vide
/// de YGOJSON) ne compte pas ; des numéros, s'il y en a, comptent.
///
/// # Errors
///
/// Si la base ne se lit pas.
pub fn codes_ocg_de_la_base(conn: &Connection) -> Result<HashSet<String>> {
    const SQL: &str = "\
        SELECT UPPER(SUBSTR(prefix, 1, INSTR(UPPER(prefix), '-JP') + 2)) \
        FROM set_locales WHERE INSTR(UPPER(COALESCE(prefix, '')), '-JP') > 0 \
        UNION \
        SELECT UPPER(SUBSTR(set_code, 1, INSTR(UPPER(set_code), '-JP') + 2)) \
        FROM set_prints WHERE INSTR(UPPER(COALESCE(set_code, '')), '-JP') > 0";
    let mut requete = conn.prepare(SQL)?;
    let codes = requete
        .query_map([], |l| l.get::<_, String>(0))?
        .collect::<std::result::Result<HashSet<String>, _>>()?;
    Ok(codes)
}

/// Les candidats de la chronologie que la base n'a pas — sans réseau.
///
/// # Errors
///
/// Chronologie vide — page déplacée ou devenue illisible —, base illisible,
/// ou base sans aucun code OCG : rien ne doit alors être écrit, sans quoi la
/// liste se viderait ou proposerait des doublons.
pub fn candidats_hors_base(paths: &Paths, chronologie: &[SetChronologie]) -> Result<Vec<Candidat>> {
    if chronologie.is_empty() {
        return Err(AppError::Creation(
            "la chronologie Yugipedia ne donne aucun set OCG — liste précédente gardée".to_owned(),
        ));
    }
    let conn = ygo_db::connexion::ouvrir_lecture_seule(paths.cardinfo_db())
        .map_err(|e| AppError::Creation(format!("cardinfo.db illisible : {e}")))?;
    let codes = codes_ocg_de_la_base(&conn)?;
    if codes.is_empty() {
        return Err(AppError::Creation(
            "cardinfo.db ne déclare aucun set OCG — liste des sets OCG hors base non calculée"
                .to_owned(),
        ));
    }
    Ok(candidats(chronologie, &codes, DEPUIS))
}

/// Les sets retenus. Vide si le fichier manque ou ne se lit pas ; un code
/// qui n'a pas la forme attendue n'en sort jamais.
#[must_use]
pub fn lire(paths: &Paths) -> Vec<SetYugipedia> {
    std::fs::read(chemin(paths))
        .ok()
        .and_then(|octets| serde_json::from_slice::<Fichier>(&octets).ok())
        .filter(|f| f.version == 1)
        .map(|f| {
            f.sets
                .into_iter()
                .filter(|s| code_valide(&s.code))
                .collect()
        })
        .unwrap_or_default()
}

/// Le set retenu sous ce code, s'il l'est.
#[must_use]
pub fn trouver(paths: &Paths, code: &str) -> Option<SetYugipedia> {
    let code = code.trim().to_uppercase();
    lire(paths).into_iter().find(|s| s.code == code)
}

/// Le fichier est-il à recalculer : absent, illisible, d'un autre format ou
/// d'une autre date de gel, plus vieux que [`PEREMPTION`], ou plus ancien que
/// la base — la règle de [`crate::sets_hors_base::a_rafraichir`].
#[must_use]
pub fn a_rafraichir(paths: &Paths) -> bool {
    let fichier = chemin(paths);
    let Ok(meta) = std::fs::metadata(&fichier) else {
        return true;
    };
    let Ok(modifie) = meta.modified() else {
        return true;
    };
    let perime = SystemTime::now()
        .duration_since(modifie)
        .is_ok_and(|age| age > PEREMPTION);
    let base_plus_recente = std::fs::metadata(paths.cardinfo_db())
        .and_then(|m| m.modified())
        .is_ok_and(|base| base > modifie);
    let lisible = std::fs::read(&fichier)
        .ok()
        .and_then(|o| serde_json::from_slice::<Fichier>(&o).ok())
        .is_some_and(|f| f.version == 1 && f.depuis == DEPUIS);
    perime || base_plus_recente || !lisible
}

/// Écrit la liste entière, d'un renommage : jamais un fichier à moitié.
///
/// # Errors
///
/// Si un code n'a pas la forme attendue — rien n'est alors écrit —, ou si
/// `bdd/` n'accepte pas l'écriture.
pub fn ecrire(paths: &Paths, sets: &[SetYugipedia]) -> Result<()> {
    if let Some(refuse) = sets.iter().find(|s| !code_valide(&s.code)) {
        return Err(AppError::Creation(format!(
            "code de set refusé : « {} »",
            refuse.code
        )));
    }
    let dossier = paths.bdd();
    std::fs::create_dir_all(&dossier)?;
    let mut sets = sets.to_vec();
    sets.sort_by(|a, b| a.code.cmp(&b.code));
    let contenu = Fichier {
        version: 1,
        depuis: DEPUIS.to_owned(),
        sets,
    };
    let octets = serde_json::to_vec_pretty(&contenu)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dossier)?;
    std::io::Write::write_all(&mut tmp, &octets)?;
    tmp.persist(chemin(paths)).map_err(|e| e.error)?;
    Ok(())
}

/// Recalcule `bdd/sets_yugipedia.json` d'après la chronologie Yugipedia et
/// rend la liste écrite — l'équivalent de
/// [`crate::sets_hors_base::rafraichir`]. Deux requêtes au plus : la
/// chronologie (gardée une semaine), puis les Set lists des candidats d'un
/// coup (gardées trente jours).
///
/// # Errors
///
/// Chronologie muette ou illisible, base illisible ou sans code OCG, Set
/// lists non lues, fichier non écrit : la liste précédente reste.
pub async fn rafraichir(paths: &Paths, client: &ClientHttp) -> Result<Vec<SetYugipedia>> {
    let chronologie = ygo_sources::yugipedia::chronologie::lire(client)
        .await
        .map_err(|e| AppError::Creation(format!("chronologie Yugipedia : {e}")))?;
    // La base est lue et refermée avant toute autre attente réseau.
    let candidats = candidats_hors_base(paths, &chronologie)?;
    let lues = if candidats.is_empty() {
        HashMap::new()
    } else {
        let mut titres: Vec<String> = candidats
            .iter()
            .flat_map(|c| pages_possibles(&c.nom))
            .collect();
        titres.dedup();
        ygo_sources::yugipedia::set_lists(client, &titres)
            .await
            .map_err(|e| AppError::Creation(format!("Set lists Yugipedia : {e}")))?
    };
    let sets = retenir(&candidats, &lues);
    ecrire(paths, &sets)?;
    tracing::info!(
        sets = sets.len(),
        candidats = candidats.len(),
        chronologie = chronologie.len(),
        depuis = DEPUIS,
        "sets OCG hors base : liste recalculée d'après la chronologie Yugipedia"
    );
    Ok(sets)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    fn entree(numero: &str) -> EntreeSetList {
        EntreeSetList {
            numero: numero.to_owned(),
            nom: "Carte".to_owned(),
            raretes: vec!["Ultra Rare".to_owned()],
            ..EntreeSetList::default()
        }
    }

    fn set(code: &str, nom: &str) -> SetYugipedia {
        SetYugipedia {
            code: code.to_owned(),
            nom: nom.to_owned(),
            page: format!("Set Card Lists:{nom} (OCG-JP)"),
            nb_cartes: 100,
            sortie: "2026-09-26".to_owned(),
        }
    }

    fn ligne(abr: &str, nom: &str, sortie: Option<&str>) -> SetChronologie {
        SetChronologie {
            abreviation: abr.to_owned(),
            nom: nom.to_owned(),
            genre: "Booster pack".to_owned(),
            sortie: sortie.map(str::to_owned),
        }
    }

    fn candidat(code: &str, nom: &str) -> Candidat {
        Candidat {
            code: code.to_owned(),
            nom: nom.to_owned(),
            sortie: "2026-10".to_owned(),
        }
    }

    /// Une base minimale : `RV01-JP` en locale (en minuscules), `AW02-JPM01`
    /// en numéro seul, une coquille vide (locale japonaise sans préfixe) et
    /// un set TCG.
    fn installation() -> (tempfile::TempDir, Paths) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::depuis_racine(tmp.path());
        std::fs::create_dir_all(paths.bdd()).unwrap();
        let conn = Connection::open(paths.cardinfo_db()).unwrap();
        conn.execute_batch(
            "CREATE TABLE set_locales (id INTEGER PRIMARY KEY, set_uuid TEXT, \
                                       prefix TEXT, language TEXT);
             CREATE TABLE set_prints (id INTEGER PRIMARY KEY, set_locale_id INTEGER, \
                                      card_uuid TEXT, set_code TEXT);
             INSERT INTO set_locales VALUES (1, 'a', 'rv01-jp', 'jp');
             INSERT INTO set_locales VALUES (2, 'b', '', 'jp');
             INSERT INTO set_locales VALUES (3, 'c', NULL, 'jp');
             INSERT INTO set_locales VALUES (4, 'd', 'RA05-EN', 'en');
             INSERT INTO set_prints VALUES (1, 9, 'x', 'AW02-JPM01');
             INSERT INTO set_prints VALUES (2, 4, 'y', 'RA05-EN001');",
        )
        .unwrap();
        (tmp, paths)
    }

    /// YAC1 : les numéros MANGA-STYLE (`YAC1-JPMB28`) comptent sous le même
    /// code ; une carte promotionnelle d'un autre set, glissée dans la page,
    /// ne l'emporte pas ; deux tirages d'un numéro ne font qu'un numéro.
    #[test]
    fn le_code_est_celui_de_la_majorite_des_numeros() {
        let entrees = vec![
            entree("YAC1-JP001"),
            entree("YAC1-JP001"),
            entree("YAC1-JP002"),
            entree("yac1-jpmb28"),
            entree("YAS1-JP001"),
            entree(""),
            entree("YAC1-JP"),
        ];
        assert_eq!(code_du_set(&entrees), Some(("YAC1-JP".to_owned(), 3)));
    }

    /// Une page sans numéro japonais, ou dont le préfixe n'a pas la forme
    /// d'un code, ne donne rien.
    #[test]
    fn sans_numero_japonais_pas_de_code() {
        assert_eq!(code_du_set(&[entree("RA05-EN001")]), None);
        assert_eq!(
            code_du_set(&[entree("YAS1-JP0??")]),
            Some(("YAS1-JP".to_owned(), 1))
        );
        assert_eq!(code_du_set(&[entree("A-JP001")]), None);
        assert_eq!(code_du_set(&[]), None);
    }

    /// Le relevé du 2026-11-26, en petit : les sets récents d'abréviation
    /// simple sont proposés ; le paquet bonus, le volume, la série de
    /// promotions, le set de la base, le set d'avant le gel, celui sans date
    /// et celui sans abréviation restent dehors. Un mois seul compte pour
    /// tout le mois.
    #[test]
    fn la_chronologie_propose_les_sets_ocg_recents_absents() {
        let chronologie = vec![
            ligne(
                "LOCR",
                "Limit Over Collection: The Rivals",
                Some("2026-03-20"),
            ),
            ligne(
                "TH01",
                "Half Deck: Dragon-Type x Fusion Summon",
                Some("2026-04"),
            ),
            ligne("RV01", "Revolution Booster", Some("2026-05-30")),
            ligne(
                "VJMP",
                "V Jump July 2026 promotional card",
                Some("2026-05-21"),
            ),
            ligne(
                "VJMP",
                "V Jump August 2026 promotional card",
                Some("2026-06-20"),
            ),
            ligne("WPP7", "World Premiere Pack 2026", Some("2026-06-27")),
            ligne("26TP-2", "Tournament Pack 2026 Vol.2", Some("2026-07-01")),
            ligne("BETB", "Beyond the Brave", Some("2026-07-18")),
            ligne(
                "BETB-S",
                "Beyond the Brave +1 Expansion Pack",
                Some("2026-07-18"),
            ),
            ligne("YAC1", "Original Artwork Collection", Some("2026-09-26")),
            ligne("YAS1", "Original Artwork Duel Set: Yugi", Some("2026-10")),
            ligne("XYZ9", "Sans date", None),
            ligne("", "Sans abréviation", Some("2026-08-01")),
        ];
        let exclus: HashSet<String> = ["RV01-JP", "VJMP-JP"]
            .iter()
            .map(|c| (*c).to_owned())
            .collect();
        let codes: Vec<String> = candidats(&chronologie, &exclus, "2026-04-07")
            .into_iter()
            .map(|c| c.code)
            .collect();
        assert_eq!(
            codes,
            ["TH01-JP", "WPP7-JP", "BETB-JP", "YAC1-JP", "YAS1-JP"]
        );
    }

    /// Un homonyme porte « (set) » dans le titre de sa page ; sa Set list est
    /// cherchée aussi sans.
    #[test]
    fn un_homonyme_cherche_aussi_sa_set_list_sans_la_precision() {
        assert_eq!(
            pages_possibles("Terminal World (set)"),
            [
                "Set Card Lists:Terminal World (set) (OCG-JP)",
                "Set Card Lists:Terminal World (OCG-JP)"
            ]
        );
        assert_eq!(pages_possibles("Immortal Phoenix").len(), 1);
    }

    /// Les Set lists décident : un set dont la page manque, ou dont les
    /// numéros portent un autre code, n'est pas retenu ; un homonyme se
    /// trouve sans « (set) » ; la sortie suit ; le tri est par code.
    #[test]
    fn les_set_lists_decident_des_sets_retenus() {
        let candidats = vec![
            candidat("WPP7-JP", "World Premiere Pack 2026"),
            candidat("IMPH-JP", "Immortal Phoenix"),
            candidat("TW01-JP", "Terminal World (set)"),
            candidat("XXXX-JP", "Page absente"),
            candidat("ABCD-JP", "Autre code"),
        ];
        let page = |nom: &str| format!("Set Card Lists:{nom} (OCG-JP)");
        let mut lues = HashMap::new();
        for (nom, numeros) in [
            (
                "World Premiere Pack 2026",
                vec![entree("WPP7-JP001"), entree("WPP7-JP002")],
            ),
            ("Immortal Phoenix", vec![entree("IMPH-JP001")]),
            ("Terminal World", vec![entree("TW01-JP001")]),
            ("Autre code", vec![entree("EFGH-JP001")]),
        ] {
            lues.insert(page(nom), (page(nom), numeros));
        }
        let sets = retenir(&candidats, &lues);
        let resume: Vec<(&str, &str, usize, &str)> = sets
            .iter()
            .map(|s| {
                (
                    s.code.as_str(),
                    s.nom.as_str(),
                    s.nb_cartes,
                    s.sortie.as_str(),
                )
            })
            .collect();
        assert_eq!(
            resume,
            [
                ("IMPH-JP", "Immortal Phoenix", 1, "2026-10"),
                ("TW01-JP", "Terminal World", 1, "2026-10"),
                ("WPP7-JP", "World Premiere Pack 2026", 2, "2026-10"),
            ]
        );
    }

    /// Les codes OCG de la base viennent des préfixes de locale et des
    /// numéros ; une coquille vide et un set TCG n'en donnent pas.
    #[test]
    fn les_codes_ocg_de_la_base_viennent_des_locales_et_des_numeros() {
        let (_tmp, paths) = installation();
        let conn = Connection::open(paths.cardinfo_db()).unwrap();
        let codes = codes_ocg_de_la_base(&conn).unwrap();
        let attendus: HashSet<String> = ["RV01-JP", "AW02-JP"]
            .iter()
            .map(|c| (*c).to_owned())
            .collect();
        assert_eq!(codes, attendus);
    }

    /// Les candidats écartent ce que la base porte ; une chronologie vide ou
    /// une base absente ne donnent rien à écrire.
    #[test]
    fn les_candidats_ecartent_la_base_et_refusent_une_chronologie_vide() {
        let (_tmp, paths) = installation();
        let chronologie = vec![
            ligne("RV01", "Revolution Booster", Some("2026-05-30")),
            ligne("IMPH", "Immortal Phoenix", Some("2026-10-31")),
        ];
        let codes: Vec<String> = candidats_hors_base(&paths, &chronologie)
            .unwrap()
            .into_iter()
            .map(|c| c.code)
            .collect();
        assert_eq!(codes, ["IMPH-JP"]);
        assert!(candidats_hors_base(&paths, &[]).is_err());

        let absente = tempfile::tempdir().unwrap();
        let sans_base = Paths::depuis_racine(absente.path());
        assert!(candidats_hors_base(&sans_base, &chronologie).is_err());
    }

    /// Le fichier s'écrit en entier et se relit ; une nouvelle écriture le
    /// remplace ; un fichier frais ne se recalcule pas, un absent si.
    #[test]
    fn le_fichier_s_ecrit_en_entier_et_se_relit() {
        let (_tmp, paths) = installation();
        assert!(lire(&paths).is_empty());
        assert!(a_rafraichir(&paths), "un fichier absent est à calculer");
        ecrire(
            &paths,
            &[
                set("YAC1-JP", "Original Artwork Collection"),
                set("AAAA-JP", "Another Set"),
            ],
        )
        .unwrap();
        let codes: Vec<String> = lire(&paths).into_iter().map(|s| s.code).collect();
        assert_eq!(codes, ["AAAA-JP", "YAC1-JP"]);
        assert!(
            !a_rafraichir(&paths),
            "un fichier frais ne se recalcule pas"
        );
        assert_eq!(
            trouver(&paths, " yac1-jp ").unwrap().nom,
            "Original Artwork Collection"
        );

        ecrire(&paths, &[set("IMPH-JP", "Immortal Phoenix")]).unwrap();
        let codes: Vec<String> = lire(&paths).into_iter().map(|s| s.code).collect();
        assert_eq!(codes, ["IMPH-JP"], "le recalcul remplace la liste");
        assert!(trouver(&paths, "YAC1-JP").is_none());
    }

    /// Un fichier de la 2.0.17 — sans date de gel ni sortie — se lit encore
    /// (la création des classeurs déjà retenus continue) mais se recalcule.
    #[test]
    fn un_fichier_de_la_2_0_17_se_lit_et_se_recalcule() {
        let (_tmp, paths) = installation();
        std::fs::write(
            chemin(&paths),
            r#"{"version":1,"sets":[{"code":"YAC1-JP","nom":"Original Artwork Collection",
                "page":"Set Card Lists:Original Artwork Collection (OCG-JP)","nb_cartes":70}]}"#,
        )
        .unwrap();
        assert_eq!(trouver(&paths, "YAC1-JP").unwrap().nb_cartes, 70);
        assert!(a_rafraichir(&paths));
    }

    /// Un code hors forme n'est ni écrit, ni relu d'un fichier modifié à la
    /// main : il deviendrait un nom de dossier.
    #[test]
    fn un_code_hors_forme_n_entre_ni_ne_sort() {
        let (_tmp, paths) = installation();
        assert!(ecrire(
            &paths,
            &[set("YAC1-JP", "Original"), set("../X-JP", "Piège")]
        )
        .is_err());
        assert!(!chemin(&paths).exists(), "rien n'est écrit");
        std::fs::write(
            chemin(&paths),
            r#"{"version":1,"depuis":"2026-04-07","sets":[
                {"code":"..\\..\\X-JP","nom":"Piège","page":"p","nb_cartes":1},
                {"code":"YAC1-JP","nom":"Original Artwork Collection","page":"p","nb_cartes":100}
            ]}"#,
        )
        .unwrap();
        let codes: Vec<String> = lire(&paths).into_iter().map(|s| s.code).collect();
        assert_eq!(codes, vec!["YAC1-JP"]);
    }
}
