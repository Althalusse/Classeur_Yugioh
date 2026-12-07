// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Les numéros que la Set list ne donne pas encore, et que le classeur déduit.
//!
//! # Pourquoi — 2026-11-27
//!
//! `YAC1-JP` (Original Artwork Collection) compte cent cartes ; Yugipedia en
//! numérote soixante-dix. Les trente Manga-Style suivent dans la Set list,
//! sans numéro — et les boutiques les vendent déjà sous la suite logique
//! (`YAC1-JP073`, le Blue-Eyes White Dragon Manga-Style). La source les
//! numérote d'après leur place
//! ([`ygo_sources::yugipedia::structure::deduire_numeros`]) ; ce module garde
//! au classeur la trace de ce qui n'est qu'une déduction.
//!
//! # La marque
//!
//! Dans la table `meta` du classeur : `numero_deduit:<numéro>` = le nom que
//! la Set list donne à la carte. Posée quand le numéro entre au classeur
//! ([`crate::numeros_absents`]), lue pour l'affichage — `YAC1-JP071*`
//! ([`affiche`]) —, levée quand Yugipedia publie le vrai numéro. Le numéro
//! lui-même reste nu partout ailleurs : tri, export, Cardmarket.
//!
//! # La réconciliation — [`planifier`]
//!
//! À chaque réalignement — mise à jour de la base, premier démarrage d'une
//! nouvelle version, « Classeurs ↔ Yugipedia » —, chaque numéro marqué est
//! cherché dans la Set list **par le nom** retenu :
//!
//! - même numéro, désormais écrit par Yugipedia : la marque est levée ;
//! - autre numéro : les lignes changent de numéro et prennent sa place dans
//!   le classeur ; possession, quantités, état et choix d'image les suivent,
//!   ils sont attachés à la ligne. La marque suit si le nouveau numéro est
//!   encore déduit ;
//! - nom introuvable, ou porté par plusieurs numéros : rien ne bouge.
//!
//! Un changement qui réunirait deux cartes sous un même numéro est refusé :
//! le numéro visé est au classeur, et rien ne l'en fait partir.
//!
//! Une marque perdue — classeur refait d'un CSV — se repose d'elle-même : un
//! numéro que seule la déduction donne, inconnu de la base, et dont les
//! lignes portent le nom de la Set list.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension};
use ygo_sources::yugipedia::artwork::cle_comparaison;
use ygo_sources::yugipedia::EntreeSetList;

use crate::creation::cle_tri;
use crate::error::Result;

/// Le préfixe des clés `meta` qui marquent un numéro déduit.
pub const CLE: &str = "numero_deduit:";

/// Ce que l'écran ajoute à un numéro déduit.
pub const MARQUE: char = '*';

/// Le numéro tel que l'écran le montre : `YAC1-JP071*` s'il est déduit.
///
/// ```
/// use ygo_app::numeros_deduits::affiche;
/// assert_eq!(affiche("YAC1-JP071", true), "YAC1-JP071*");
/// assert_eq!(affiche("YAC1-JP070", false), "YAC1-JP070");
/// ```
#[must_use]
pub fn affiche(numero: &str, deduit: bool) -> String {
    if deduit {
        format!("{numero}{MARQUE}")
    } else {
        numero.to_owned()
    }
}

/// Les numéros que la Set list déduit, sous `prefixe` : numéro (majuscules)
/// → nom de la Set list — fonction **pure**.
#[must_use]
pub fn de_la_set_list(entrees: &[EntreeSetList], prefixe: &str) -> BTreeMap<String, String> {
    entrees
        .iter()
        .filter(|e| e.numero_deduit)
        .filter_map(|e| {
            let numero = e.numero.trim().to_uppercase();
            let nom = e.nom.trim();
            (numero.starts_with(prefixe) && !nom.is_empty()).then(|| (numero, nom.to_owned()))
        })
        .collect()
}

/// La table `meta` existe-t-elle ? Un classeur très ancien peut ne pas
/// l'avoir.
pub(crate) fn a_meta(conn: &Connection) -> Result<bool> {
    Ok(conn
        .prepare("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta'")?
        .exists([])?)
}

/// Les marques d'un classeur : numéro (majuscules) → nom de la Set list.
///
/// # Errors
///
/// Rend une erreur si la table `meta` est illisible.
pub fn lire(conn: &Connection) -> Result<BTreeMap<String, String>> {
    if !a_meta(conn)? {
        return Ok(BTreeMap::new());
    }
    let mut requete = conn.prepare("SELECT key, COALESCE(value,'') FROM meta WHERE key LIKE ?1")?;
    let lignes = requete
        .query_map([format!("{CLE}%")], |l| {
            Ok((l.get::<_, String>(0)?, l.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(lignes
        .into_iter()
        .filter_map(|(cle, nom)| {
            let numero = cle.strip_prefix(CLE)?.trim().to_uppercase();
            (!numero.is_empty()).then_some((numero, nom))
        })
        .collect())
}

/// Les numéros marqués d'un classeur — ce que l'affichage consulte. Vide si
/// la table `meta` est illisible : un astérisque de moins vaut mieux qu'un
/// classeur qui ne s'ouvre pas.
#[must_use]
pub fn marques(conn: &Connection) -> HashSet<String> {
    lire(conn)
        .map(|m| m.into_keys().collect())
        .unwrap_or_default()
}

/// Pose ces marques — la table `meta` est créée au besoin. Rend le nombre de
/// marques écrites.
///
/// # Errors
///
/// Rend une erreur si la table `meta` ne peut pas être écrite.
pub fn marquer(conn: &Connection, marques: &BTreeMap<String, String>) -> Result<usize> {
    if marques.is_empty() {
        return Ok(0);
    }
    if !a_meta(conn)? {
        conn.execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)")?;
    }
    let mut n = 0;
    for (numero, nom) in marques {
        n += conn.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            (format!("{CLE}{}", numero.trim().to_uppercase()), nom),
        )?;
    }
    Ok(n)
}

/// Un numéro du classeur, vu par la réconciliation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Numero {
    /// Les clés de nom de ses lignes ([`cle_comparaison`]).
    pub noms: BTreeSet<String>,
    /// La base (`set_prints`) connaît-elle ce numéro ?
    pub dans_la_base: bool,
}

/// Un numéro déduit qui change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renumerotation {
    /// Le numéro que les lignes portent.
    pub ancien: String,
    /// Celui qu'elles prennent.
    pub nouveau: String,
    /// Le nom de la carte dans la Set list.
    pub nom: String,
    /// Le nouveau numéro est-il encore une déduction ?
    pub deduit: bool,
}

/// Ce que la réconciliation fera.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Les numéros qui changent.
    pub renumerotes: Vec<Renumerotation>,
    /// Les numéros que Yugipedia écrit désormais : la marque est levée.
    pub confirmes: Vec<String>,
    /// Les marques reposées : `(numéro, nom)`.
    pub remarques: Vec<(String, String)>,
    /// Les marques d'un numéro qui n'est plus au classeur.
    pub orphelines: Vec<String>,
    /// Les changements refusés : `(ancien, nouveau)`.
    pub refuses: Vec<(String, String)>,
}

impl Plan {
    /// Rien à écrire ?
    #[must_use]
    pub fn vide(&self) -> bool {
        self.renumerotes.is_empty()
            && self.confirmes.is_empty()
            && self.remarques.is_empty()
            && self.orphelines.is_empty()
    }

    /// L'ancien numéro → le nouveau, pour ceux qui changent.
    #[must_use]
    pub fn correspondance(&self) -> HashMap<String, String> {
        self.renumerotes
            .iter()
            .map(|r| (r.ancien.clone(), r.nouveau.clone()))
            .collect()
    }
}

/// La réconciliation des numéros déduits d'un classeur avec la Set list du
/// jour — fonction **pure**. Cf. l'en-tête du module pour la règle.
///
/// `marques` : celles du classeur ([`lire`]) ; `classeur` : ses numéros
/// (majuscules) ; `prefixe` : celui de ses numéros (`YAC1-JP`).
#[must_use]
pub fn planifier(
    marques: &BTreeMap<String, String>,
    entrees: &[EntreeSetList],
    prefixe: &str,
    classeur: &BTreeMap<String, Numero>,
) -> Plan {
    // La Set list, par nom : les numéros qui le portent, et s'ils sont
    // déduits — un seul tirage écrit par Yugipedia suffit à ne plus l'être.
    let mut par_nom: HashMap<String, BTreeMap<String, bool>> = HashMap::new();
    for e in entrees {
        let numero = e.numero.trim().to_uppercase();
        let cle = cle_comparaison(&e.nom);
        if numero.is_empty() || !numero.starts_with(prefixe) || cle.is_empty() {
            continue;
        }
        let deduit = par_nom
            .entry(cle)
            .or_default()
            .entry(numero)
            .or_insert(e.numero_deduit);
        *deduit &= e.numero_deduit;
    }

    let mut plan = Plan::default();
    let mut voulues: Vec<Renumerotation> = Vec::new();
    for (numero, nom) in marques {
        if !classeur.contains_key(numero) {
            plan.orphelines.push(numero.clone());
            continue;
        }
        let Some(candidats) = par_nom.get(&cle_comparaison(nom)) else {
            continue;
        };
        let mut candidats = candidats.iter();
        let (Some((cible, deduit)), None) = (candidats.next(), candidats.next()) else {
            continue; // porté par plusieurs numéros : on ne choisit pas
        };
        if cible == numero {
            if !deduit {
                plan.confirmes.push(numero.clone());
            }
            continue;
        }
        voulues.push(Renumerotation {
            ancien: numero.clone(),
            nouveau: cible.clone(),
            nom: nom.clone(),
            deduit: *deduit,
        });
    }

    // Deux numéros vers un même : aucun ne bouge.
    let mut visees: HashMap<String, usize> = HashMap::new();
    for r in &voulues {
        *visees.entry(r.nouveau.clone()).or_default() += 1;
    }
    let (mut retenues, doublons): (Vec<Renumerotation>, Vec<Renumerotation>) = voulues
        .into_iter()
        .partition(|r| visees.get(&r.nouveau).copied() == Some(1));
    plan.refuses
        .extend(doublons.into_iter().map(|r| (r.ancien, r.nouveau)));
    // Un numéro visé déjà au classeur, et qui ne s'en va pas : refusé — et
    // ce refus peut en bloquer un autre, d'où la boucle.
    loop {
        let partants: HashSet<String> = retenues.iter().map(|r| r.ancien.clone()).collect();
        let (libres, bloquees): (Vec<Renumerotation>, Vec<Renumerotation>) = retenues
            .into_iter()
            .partition(|r| !classeur.contains_key(&r.nouveau) || partants.contains(&r.nouveau));
        retenues = libres;
        if bloquees.is_empty() {
            break;
        }
        plan.refuses
            .extend(bloquees.into_iter().map(|r| (r.ancien, r.nouveau)));
    }

    // Les marques perdues : un numéro que seule la déduction donne, inconnu
    // de la base, et dont les lignes portent le nom de la Set list.
    let partants: HashSet<&String> = retenues.iter().map(|r| &r.ancien).collect();
    let arrivants: HashSet<&String> = retenues.iter().map(|r| &r.nouveau).collect();
    for (numero, nom) in de_la_set_list(entrees, prefixe) {
        if marques.contains_key(&numero)
            || partants.contains(&numero)
            || arrivants.contains(&numero)
        {
            continue;
        }
        let Some(present) = classeur.get(&numero) else {
            continue;
        };
        if !present.dans_la_base && present.noms.contains(&cle_comparaison(&nom)) {
            plan.remarques.push((numero, nom));
        }
    }
    plan.renumerotes = retenues;
    plan
}

/// Libère un rang pour `numero`, entre ses voisins, et le rend — la règle de
/// `numeros_absents` pour un numéro ajouté, en ignorant les lignes `exclues`
/// (celles qui n'ont pas encore leur place).
///
/// Le rang est celui du premier numéro qui le suit ; tout ce qui est à ce
/// rang ou après recule d'un cran. Sans numéro suivant, le dernier plus un.
pub(crate) fn faire_place_sauf(
    conn: &Connection,
    numero: &str,
    exclues: &HashSet<i64>,
) -> Result<i64> {
    let lignes: Vec<(i64, String, i64)> = conn
        .prepare("SELECT rowid, COALESCE(set_code,''), COALESCE(sort_order,0) FROM cards")?
        .query_map([], |l| Ok((l.get(0)?, l.get(1)?, l.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let cle = cle_tri(numero);
    let restantes = || {
        lignes
            .iter()
            .filter(|(rowid, _, _)| !exclues.contains(rowid))
    };
    let suivant = restantes()
        .filter(|(_, code, _)| cle_tri(code) > cle)
        .map(|(_, _, rang)| *rang)
        .min();
    match suivant {
        Some(rang) => {
            conn.execute(
                "UPDATE cards SET sort_order = sort_order + 1 WHERE sort_order >= ?1",
                [rang],
            )?;
            Ok(rang)
        }
        None => Ok(restantes()
            .map(|(_, _, rang)| *rang)
            .max()
            .map_or(0, |m| m + 1)),
    }
}

/// Applique un plan, en une transaction. Rend le nombre de lignes qui ont
/// changé de numéro.
///
/// # Errors
///
/// Rend une erreur si l'écriture échoue — rien n'est alors écrit.
pub fn appliquer(conn: &mut Connection, plan: &Plan) -> Result<usize> {
    if plan.vide() {
        return Ok(0);
    }
    let a_meta = a_meta(conn)?;
    let tx = conn.transaction()?;
    // Les lignes de chaque numéro qui change, relevées avant tout changement.
    let mut groupes: Vec<(&Renumerotation, Vec<i64>)> = Vec::new();
    {
        let mut requete =
            tx.prepare("SELECT rowid FROM cards WHERE UPPER(TRIM(COALESCE(set_code,''))) = ?1")?;
        for r in &plan.renumerotes {
            let rowids = requete
                .query_map([&r.ancien], |l| l.get::<_, i64>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            groupes.push((r, rowids));
        }
    }
    let mut a_placer: HashSet<i64> = groupes
        .iter()
        .flat_map(|(_, r)| r.iter().copied())
        .collect();
    let mut lignes = 0;
    for (r, rowids) in &groupes {
        for rowid in rowids {
            lignes += tx.execute(
                "UPDATE cards SET set_code = ?1 WHERE rowid = ?2",
                (&r.nouveau, rowid),
            )?;
        }
    }
    // Leur place, numéro par numéro, comme un numéro qui entre au classeur :
    // les autres lignes gardent leur ordre exact, ex æquo compris.
    groupes.sort_by(|(a, _), (b, _)| cle_tri(&a.nouveau).cmp(&cle_tri(&b.nouveau)));
    for (r, rowids) in &groupes {
        let rang = faire_place_sauf(&tx, &r.nouveau, &a_placer)?;
        for rowid in rowids {
            tx.execute(
                "UPDATE cards SET sort_order = ?1 WHERE rowid = ?2",
                (rang, rowid),
            )?;
            a_placer.remove(rowid);
        }
    }
    // Les marques : les anciennes d'abord — un nouveau numéro peut être
    // l'ancien d'un autre.
    if !a_meta {
        tx.execute_batch("CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)")?;
    }
    let retirer = plan
        .renumerotes
        .iter()
        .map(|r| &r.ancien)
        .chain(&plan.confirmes)
        .chain(&plan.orphelines);
    for numero in retirer {
        tx.execute(
            "DELETE FROM meta WHERE key = ?1",
            [format!("{CLE}{numero}")],
        )?;
    }
    let poser = plan
        .renumerotes
        .iter()
        .filter(|r| r.deduit)
        .map(|r| (&r.nouveau, &r.nom))
        .chain(plan.remarques.iter().map(|(n, nom)| (n, nom)));
    for (numero, nom) in poser {
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            (format!("{CLE}{numero}"), nom),
        )?;
    }
    tx.commit()?;
    Ok(lignes)
}

/// Les numéros d'un classeur, vus par [`planifier`] : les noms de leurs
/// lignes, et si la base les connaît.
///
/// # Errors
///
/// Rend une erreur si `cardinfo.db` est illisible.
pub fn numeros_du_classeur(
    lignes: &[crate::artworks::LigneInventaire],
    cardinfo: &Connection,
) -> Result<BTreeMap<String, Numero>> {
    let mut numeros: BTreeMap<String, Numero> = BTreeMap::new();
    for l in lignes {
        let numero = l.set_code.trim().to_uppercase();
        if numero.is_empty() {
            continue;
        }
        let entree = numeros.entry(numero).or_default();
        let cle = cle_comparaison(&l.name);
        if !cle.is_empty() {
            entree.noms.insert(cle);
        }
    }
    let mut connu = cardinfo.prepare("SELECT 1 FROM set_prints WHERE set_code = ?1 LIMIT 1")?;
    for (numero, entree) in &mut numeros {
        entree.dans_la_base = connu.query_row([numero], |_| Ok(())).optional()?.is_some();
    }
    Ok(numeros)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    /// Une Set list : des numéros écrits, puis des numéros déduits.
    fn set_list(ecrits: &[(&str, &str)], deduits: &[(&str, &str)]) -> Vec<EntreeSetList> {
        let entree = |(numero, nom): &(&str, &str), deduit: bool| EntreeSetList {
            numero: (*numero).to_owned(),
            nom: (*nom).to_owned(),
            raretes: vec!["Ultra Rare".into(), "Secret Rare".into()],
            numero_deduit: deduit,
            ..EntreeSetList::default()
        };
        ecrits
            .iter()
            .map(|e| entree(e, false))
            .chain(deduits.iter().map(|e| entree(e, true)))
            .collect()
    }

    fn deja(m: &[(&str, &str)]) -> BTreeMap<String, String> {
        m.iter()
            .map(|(n, nom)| ((*n).to_owned(), (*nom).to_owned()))
            .collect()
    }

    /// Le classeur : ses numéros, chacun avec le nom de ses lignes.
    fn classeur(numeros: &[(&str, &str)]) -> BTreeMap<String, Numero> {
        numeros
            .iter()
            .map(|(n, nom)| {
                (
                    (*n).to_owned(),
                    Numero {
                        noms: BTreeSet::from([cle_comparaison(nom)]),
                        dans_la_base: false,
                    },
                )
            })
            .collect()
    }

    const DM: (&str, &str) = ("YAC1-JP071", "Dark Magician");
    const REBD: (&str, &str) = ("YAC1-JP072", "Red-Eyes Black Dragon");
    const BEWD: (&str, &str) = ("YAC1-JP073", "Blue-Eyes White Dragon");

    #[test]
    fn la_set_list_du_jour_donne_ses_deductions() {
        let e = set_list(&[("YAC1-JP070", "Max Metalmorph")], &[DM, REBD]);
        let d = de_la_set_list(&e, "YAC1-JP");
        assert_eq!(d.len(), 2);
        assert_eq!(d["YAC1-JP071"], "Dark Magician");
        assert!(
            de_la_set_list(&e, "YAC1-EN").is_empty(),
            "le préfixe du classeur seul"
        );
    }

    #[test]
    fn rien_ne_change_tant_que_la_set_list_n_a_pas_bouge() {
        let e = set_list(&[], &[DM, REBD, BEWD]);
        let plan = planifier(
            &deja(&[DM, REBD, BEWD]),
            &e,
            "YAC1-JP",
            &classeur(&[DM, REBD, BEWD]),
        );
        assert!(plan.vide(), "{plan:?}");
        assert!(plan.refuses.is_empty());
    }

    #[test]
    fn un_numero_publie_tel_quel_perd_sa_marque() {
        let e = set_list(&[DM], &[REBD]);
        let plan = planifier(&deja(&[DM, REBD]), &e, "YAC1-JP", &classeur(&[DM, REBD]));
        assert_eq!(plan.confirmes, vec!["YAC1-JP071".to_owned()]);
        assert!(plan.renumerotes.is_empty());
    }

    #[test]
    fn des_numeros_publies_dans_un_autre_ordre_s_echangent() {
        // Yugipedia publie Blue-Eyes en 071 et Dark Magician en 073.
        let e = set_list(&[("YAC1-JP071", BEWD.1), REBD, ("YAC1-JP073", DM.1)], &[]);
        let plan = planifier(
            &deja(&[DM, REBD, BEWD]),
            &e,
            "YAC1-JP",
            &classeur(&[DM, REBD, BEWD]),
        );
        let changes: Vec<(&str, &str, bool)> = plan
            .renumerotes
            .iter()
            .map(|r| (r.ancien.as_str(), r.nouveau.as_str(), r.deduit))
            .collect();
        assert_eq!(
            changes,
            vec![
                ("YAC1-JP071", "YAC1-JP073", false),
                ("YAC1-JP073", "YAC1-JP071", false),
            ]
        );
        assert_eq!(plan.confirmes, vec!["YAC1-JP072".to_owned()]);
        assert!(plan.refuses.is_empty());
    }

    #[test]
    fn une_carte_inseree_avant_decale_les_deductions() {
        // Un nouveau numéro écrit en 071 : les déductions passent à 072, 073.
        let e = set_list(
            &[("YAC1-JP071", "Nouvelle Carte")],
            &[("YAC1-JP072", DM.1), ("YAC1-JP073", REBD.1)],
        );
        let plan = planifier(&deja(&[DM, REBD]), &e, "YAC1-JP", &classeur(&[DM, REBD]));
        let changes: Vec<(&str, &str, bool)> = plan
            .renumerotes
            .iter()
            .map(|r| (r.ancien.as_str(), r.nouveau.as_str(), r.deduit))
            .collect();
        assert_eq!(
            changes,
            vec![
                ("YAC1-JP071", "YAC1-JP072", true),
                ("YAC1-JP072", "YAC1-JP073", true),
            ]
        );
    }

    #[test]
    fn deux_cartes_ne_se_rejoignent_jamais_sous_un_numero() {
        // Yugipedia donne 072 à Dark Magician, mais une autre carte porte 072
        // au classeur, et la Set list ne la déplace pas : refusé.
        let e = set_list(&[("YAC1-JP072", DM.1)], &[]);
        let c = classeur(&[DM, ("YAC1-JP072", "Autre Carte")]);
        let plan = planifier(&deja(&[DM]), &e, "YAC1-JP", &c);
        assert!(plan.renumerotes.is_empty());
        assert_eq!(
            plan.refuses,
            vec![("YAC1-JP071".to_owned(), "YAC1-JP072".to_owned())]
        );
        // Et par ricochet : 073 → 071 attendait que 071 se libère.
        let e = set_list(&[("YAC1-JP072", DM.1), ("YAC1-JP071", BEWD.1)], &[]);
        let c = classeur(&[DM, ("YAC1-JP072", "Autre Carte"), BEWD]);
        let plan = planifier(&deja(&[DM, BEWD]), &e, "YAC1-JP", &c);
        assert!(plan.renumerotes.is_empty(), "{plan:?}");
        assert_eq!(plan.refuses.len(), 2);
        // Un numéro libre, lui, se prend.
        let e = set_list(&[("YAC1-JP072", "Autre Carte")], &[("YAC1-JP073", DM.1)]);
        let c = classeur(&[DM, ("YAC1-JP072", "Autre Carte")]);
        let plan = planifier(&deja(&[DM]), &e, "YAC1-JP", &c);
        assert_eq!(plan.renumerotes.len(), 1);
        assert!(plan.refuses.is_empty());
        // Deux marques vers un même numéro : aucune ne bouge.
        let e = set_list(&[("YAC1-JP080", "Dark Magician")], &[]);
        let plan = planifier(
            &deja(&[DM, ("YAC1-JP072", "Dark Magician")]),
            &e,
            "YAC1-JP",
            &classeur(&[DM, ("YAC1-JP072", "Dark Magician")]),
        );
        assert!(plan.renumerotes.is_empty());
        assert_eq!(plan.refuses.len(), 2);
    }

    #[test]
    fn un_nom_introuvable_ou_ambigu_ne_bouge_pas() {
        let e = set_list(&[("YAC1-JP080", DM.1), ("YAC1-JP081", DM.1)], &[]);
        let plan = planifier(&deja(&[DM, REBD]), &e, "YAC1-JP", &classeur(&[DM, REBD]));
        assert!(plan.vide(), "{plan:?}");
    }

    #[test]
    fn une_marque_perdue_se_repose_et_une_marque_orpheline_s_efface() {
        let e = set_list(&[], &[DM, REBD]);
        let mut c = classeur(&[DM, REBD]);
        let plan = planifier(&deja(&[("YAC1-JP099", "Zoa")]), &e, "YAC1-JP", &c);
        assert_eq!(plan.orphelines, vec!["YAC1-JP099".to_owned()]);
        assert_eq!(
            plan.remarques,
            vec![
                ("YAC1-JP071".to_owned(), "Dark Magician".to_owned()),
                ("YAC1-JP072".to_owned(), "Red-Eyes Black Dragon".to_owned()),
            ]
        );
        // Pas si la base connaît le numéro, ni si les lignes portent un autre
        // nom.
        c.get_mut("YAC1-JP071").unwrap().dans_la_base = true;
        c.get_mut("YAC1-JP072").unwrap().noms = BTreeSet::from(["zoa".to_owned()]);
        let plan = planifier(&BTreeMap::new(), &e, "YAC1-JP", &c);
        assert!(plan.remarques.is_empty());
    }

    /// Un classeur réel, réduit : `JP070`, puis trois numéros déduits dont la
    /// ligne du milieu est possédée.
    fn base() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE cards (set_code TEXT, name TEXT, rarity TEXT, sort_order INTEGER, \
                                 quantite INTEGER, possessed INTEGER);
             CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT);
             INSERT INTO cards VALUES ('YAC1-JP070','Max Metalmorph','Super Rare',69,0,0);
             INSERT INTO cards VALUES ('YAC1-JP071','Dark Magician','Ultra Rare',70,0,0);
             INSERT INTO cards VALUES ('YAC1-JP071','Dark Magician','Ultra Rare',70,0,0);
             INSERT INTO cards VALUES ('YAC1-JP072','Red-Eyes Black Dragon','Ultra Rare',71,2,1);
             INSERT INTO cards VALUES ('YAC1-JP073','Blue-Eyes White Dragon','Ultra Rare',72,0,0);
             INSERT INTO meta VALUES ('numero_deduit:YAC1-JP071','Dark Magician');
             INSERT INTO meta VALUES ('numero_deduit:YAC1-JP072','Red-Eyes Black Dragon');
             INSERT INTO meta VALUES ('numero_deduit:YAC1-JP073','Blue-Eyes White Dragon');
             INSERT INTO meta VALUES ('colonnes','3');",
        )
        .unwrap();
        conn
    }

    fn etat(conn: &Connection) -> Vec<(String, String, i64, i64)> {
        conn.prepare(
            "SELECT set_code, name, sort_order, quantite FROM cards ORDER BY sort_order, rowid",
        )
        .unwrap()
        .query_map([], |l| Ok((l.get(0)?, l.get(1)?, l.get(2)?, l.get(3)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    #[test]
    fn l_echange_suit_les_lignes_et_leur_place() {
        let mut conn = base();
        let m = lire(&conn).unwrap();
        assert_eq!(m.len(), 3, "« colonnes » n'est pas une marque");
        let e = set_list(
            &[
                ("YAC1-JP070", "Max Metalmorph"),
                ("YAC1-JP071", BEWD.1),
                REBD,
                ("YAC1-JP073", DM.1),
            ],
            &[],
        );
        let c = classeur(&[("YAC1-JP070", "Max Metalmorph"), DM, REBD, BEWD]);
        let plan = planifier(&m, &e, "YAC1-JP", &c);
        assert_eq!(
            appliquer(&mut conn, &plan).unwrap(),
            3,
            "deux Dark Magician, un Blue-Eyes"
        );
        let lignes: Vec<(String, String, i64)> = etat(&conn)
            .into_iter()
            .map(|(n, nom, _, q)| (n, nom, q))
            .collect();
        assert_eq!(
            lignes,
            vec![
                ("YAC1-JP070".into(), "Max Metalmorph".into(), 0),
                ("YAC1-JP071".into(), "Blue-Eyes White Dragon".into(), 0),
                ("YAC1-JP072".into(), "Red-Eyes Black Dragon".into(), 2),
                ("YAC1-JP073".into(), "Dark Magician".into(), 0),
                ("YAC1-JP073".into(), "Dark Magician".into(), 0),
            ],
            "chacun à sa place, la possession suit la ligne"
        );
        let apres = etat(&conn);
        assert_eq!(apres[3].2, apres[4].2, "les deux versions restent ex æquo");
        assert!(lire(&conn).unwrap().is_empty(), "tout est confirmé");
        // Rejouer ne change plus rien.
        let m = lire(&conn).unwrap();
        let c = classeur(&[
            ("YAC1-JP070", "Max Metalmorph"),
            ("YAC1-JP071", BEWD.1),
            REBD,
            ("YAC1-JP073", DM.1),
        ]);
        assert!(planifier(&m, &e, "YAC1-JP", &c).vide());
    }

    #[test]
    fn un_decalage_garde_la_marque_et_libere_la_place_du_nouveau() {
        let mut conn = base();
        let m = lire(&conn).unwrap();
        // Une carte écrite en 071 ; les trois déductions reculent d'un cran.
        let e = set_list(
            &[
                ("YAC1-JP070", "Max Metalmorph"),
                ("YAC1-JP071", "Nouvelle Carte"),
            ],
            &[
                ("YAC1-JP072", DM.1),
                ("YAC1-JP073", REBD.1),
                ("YAC1-JP074", BEWD.1),
            ],
        );
        let c = classeur(&[("YAC1-JP070", "Max Metalmorph"), DM, REBD, BEWD]);
        let plan = planifier(&m, &e, "YAC1-JP", &c);
        assert_eq!(plan.renumerotes.len(), 3);
        appliquer(&mut conn, &plan).unwrap();
        let numeros: Vec<String> = etat(&conn).into_iter().map(|(n, ..)| n).collect();
        assert_eq!(
            numeros,
            vec![
                "YAC1-JP070",
                "YAC1-JP072",
                "YAC1-JP072",
                "YAC1-JP073",
                "YAC1-JP074"
            ]
        );
        let m = lire(&conn).unwrap();
        assert_eq!(
            m.keys().cloned().collect::<Vec<_>>(),
            vec!["YAC1-JP072", "YAC1-JP073", "YAC1-JP074"]
        );
        assert_eq!(m["YAC1-JP072"], "Dark Magician");
    }

    #[test]
    fn marquer_cree_la_table_au_besoin() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE cards (set_code TEXT)")
            .unwrap();
        assert!(lire(&conn).unwrap().is_empty());
        assert!(marques(&conn).is_empty());
        assert_eq!(marquer(&conn, &deja(&[DM])).unwrap(), 1);
        assert!(marques(&conn).contains("YAC1-JP071"));
    }
}
