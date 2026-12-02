// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! La chronologie des sets de Yugipedia — la page « Set chronology ».
//!
//! # Pourquoi — 2026-11-26
//!
//! `cardinfo.db` vient de YGOJSON, figée au 2026-04-07, et YGOPRODeck ne
//! connaît que le TCG : un set OCG sorti depuis n'avait aucune source qui le
//! **propose**. Relevé du 2026-11-26 : douze sets dans ce cas en plus de
//! `YAC1` — `WPP7`, `BETB`, `LPG2`, `26EP`, `UT01`, `26LP`, `DBGV`, `YAS1` à
//! `YAS3`, `IMPH`, `VP26`. Cette page les liste tous, OCG, TCG et Rush Duel,
//! avec leur abréviation, leur nom, leur genre et leur date : une requête
//! suffit pour les proposer, comme YGOPRODeck le fait pour le TCG
//! (`ygo_app::sets_yugipedia::rafraichir`).
//!
//! Elle est gardée **une semaine** dans le cache HTTP
//! ([`crate::cache::DUREE_CHRONOLOGIE`]), et non trente jours comme les
//! autres réponses : les sets s'y ajoutent au fil des annonces.
//!
//! # La structure lue — relevée le 2026-11-26
//!
//! `<h2 id="OCG">` ouvre la partie OCG, `<h2 id="TCG">` la ferme. Une table par
//! série (quatorze), colonnes « Abbr. | Name | Type | Release date | Notes » —
//! les premières séries n'ont pas d'« Abbr. » —, sans cellule fusionnée. Une
//! ligne :
//!
//! ```text
//! <td>CORI</td>
//! <td><a href="/wiki/Chaos_Origins" title="Chaos Origins">Chaos Origins</a></td>
//! <td><a href="/wiki/Core_Booster" title="Core Booster">Core Booster</a></td>
//! <td>25 April 2026</td>
//! <td></td>
//! ```
//!
//! Une ligne dont le nombre de cellules ne suit pas l'en-tête est laissée de
//! côté, jamais devinée. Si la structure change, la lecture ne rend rien, et
//! la liste des sets OCG hors base n'est pas réécrite : la précédente reste.

use super::html;

/// Le titre de la page.
pub const PAGE: &str = "Set chronology";

/// Une ligne de la chronologie.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetChronologie {
    /// Abréviation — `IMPH`, `BETB-S` pour un paquet bonus, `26TP-2` pour un
    /// volume ; vide quand la série n'en donne pas.
    pub abreviation: String,
    /// Nom du set : le titre de sa page, tel que la ligne le lie.
    pub nom: String,
    /// Genre — « Core Booster », « Collector's Set »…
    pub genre: String,
    /// Sortie : `AAAA-MM-JJ`, `AAAA-MM` quand seul le mois est connu, `AAAA`
    /// pour l'année seule ; `None` sans date lisible.
    pub sortie: Option<String>,
}

/// Les sets OCG de la chronologie, dans l'ordre de la page — fonction
/// **pure**.
///
/// ```
/// use ygo_sources::yugipedia::chronologie::sets_ocg;
/// let page = r#"<h2 id="OCG">OCG</h2><table class="wikitable"><tbody><tr>
/// <th scope="col">Abbr.</th><th scope="col">Name</th><th scope="col">Type</th>
/// <th scope="col">Release date</th><th scope="col">Notes</th></tr>
/// <tr><td>IMPH</td><td><a href="/wiki/Immortal_Phoenix" title="Immortal Phoenix">Immortal Phoenix</a></td>
/// <td>Core Booster</td><td>31 October 2026</td><td></td></tr></tbody></table>
/// <h2 id="TCG">TCG</h2><table><tr><th>Abbr.</th><th>Name</th><th>Type</th><th>Release date</th></tr>
/// <tr><td>X</td><td>Un set TCG</td><td>Booster</td><td>1 May 2026</td></tr></table>"#;
/// let sets = sets_ocg(page);
/// assert_eq!(sets.len(), 1, "la partie TCG n'est pas lue");
/// assert_eq!(sets[0].abreviation, "IMPH");
/// assert_eq!(sets[0].nom, "Immortal Phoenix");
/// assert_eq!(sets[0].sortie.as_deref(), Some("2026-10-31"));
/// ```
#[must_use]
pub fn sets_ocg(page: &str) -> Vec<SetChronologie> {
    let Some((_, apres)) = page.split_once("id=\"OCG\"") else {
        return Vec::new();
    };
    let partie = apres.split("id=\"TCG\"").next().unwrap_or(apres);
    let mut sets = Vec::new();
    for table in html::blocs(partie, "table") {
        let table = table.split("</table>").next().unwrap_or(table);
        let lignes = html::blocs(table, "tr");
        let Some(entete) = lignes.first() else {
            continue;
        };
        let colonnes: Vec<String> = html::cellules(entete, "th")
            .into_iter()
            .map(html::texte)
            .collect();
        let position = |nom: &str| colonnes.iter().position(|c| c.eq_ignore_ascii_case(nom));
        let (Some(i_nom), Some(i_date)) = (position("Name"), position("Release date")) else {
            continue;
        };
        let i_abreviation = position("Abbr.");
        let i_genre = position("Type");
        for ligne in lignes.iter().skip(1) {
            let cellules = html::cellules(ligne, "td");
            if cellules.len() != colonnes.len() {
                continue;
            }
            let texte_de = |i: Option<usize>| {
                i.and_then(|i| cellules.get(i))
                    .map(|c| html::texte(c))
                    .unwrap_or_default()
            };
            let nom = cellules
                .get(i_nom)
                .and_then(|c| html::attribut(c, "title"))
                .map(|t| {
                    t.trim_end_matches(" (page does not exist)")
                        .trim()
                        .to_owned()
                })
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| texte_de(Some(i_nom)));
            if nom.is_empty() {
                continue;
            }
            sets.push(SetChronologie {
                abreviation: texte_de(i_abreviation),
                nom,
                genre: texte_de(i_genre),
                sortie: date_de_sortie(&texte_de(Some(i_date))),
            });
        }
    }
    sets
}

/// Une date de la chronologie, en `AAAA-MM-JJ` — ou `AAAA-MM`, ou `AAAA`, à la
/// précision donnée — fonction **pure**.
///
/// ```
/// use ygo_sources::yugipedia::chronologie::date_de_sortie;
/// assert_eq!(date_de_sortie("25 April 2026").as_deref(), Some("2026-04-25"));
/// assert_eq!(date_de_sortie("April 25, 2026").as_deref(), Some("2026-04-25"));
/// assert_eq!(date_de_sortie("October 2026").as_deref(), Some("2026-10"));
/// assert_eq!(date_de_sortie("2027").as_deref(), Some("2027"));
/// assert_eq!(date_de_sortie("TBA"), None);
/// ```
#[must_use]
pub fn date_de_sortie(texte: &str) -> Option<String> {
    let mots: Vec<&str> = texte
        .split_whitespace()
        .map(|m| m.trim_end_matches(','))
        .collect();
    let annee = |m: &str| m.parse::<u16>().ok().filter(|a| (1990..=2100).contains(a));
    let jour = |m: &str| m.parse::<u8>().ok().filter(|j| (1..=31).contains(j));
    match mots.as_slice() {
        [premier, second, an] => {
            let (j, m) = match (jour(premier), mois(second)) {
                (Some(j), Some(m)) => (j, m),
                _ => (jour(second)?, mois(premier)?),
            };
            Some(format!("{:04}-{m:02}-{j:02}", annee(an)?))
        }
        [m, an] => Some(format!("{:04}-{:02}", annee(an)?, mois(m)?)),
        [an] => annee(an).map(|a| format!("{a:04}")),
        _ => None,
    }
}

/// Le numéro d'un mois écrit en anglais.
fn mois(nom: &str) -> Option<u8> {
    const MOIS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    MOIS.iter()
        .position(|m| m.eq_ignore_ascii_case(nom))
        .and_then(|i| u8::try_from(i + 1).ok())
}

/// Les sets OCG de la chronologie, lus sur Yugipedia (cache d'une semaine).
/// Vide si la page n'existe plus.
///
/// # Errors
///
/// Si Yugipedia ne répond pas, ou d'une réponse illisible.
pub async fn lire(client: &crate::http::ClientHttp) -> crate::error::Result<Vec<SetChronologie>> {
    Ok(super::artwork::html_page(client, PAGE)
        .await?
        .map(|page| sets_ocg(&page))
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    /// Des lignes telles que la page les rend le 2026-11-26 — retours à la
    /// ligne, lien vers le genre, cellule de notes vide —, une première série
    /// sans « Abbr. », une ligne hors forme, et la partie TCG qui suit.
    #[test]
    fn la_chronologie_rendue_donne_ses_sets_ocg() {
        let page = "<div class=\"mw-heading mw-heading2\"><h2 id=\"OCG\"><i>OCG</i></h2></div>\n\
            <table class=\"wikitable sortable card-list\">\n\n<tbody><tr>\n<th scope=\"col\">Name\n</th>\n\
            <th scope=\"col\">Type\n</th>\n<th scope=\"col\">Release date\n</th>\n<th scope=\"col\">Notes\n</th></tr>\n\
            <tr>\n<td><a href=\"/wiki/Vol.1\" title=\"Vol.1\">Vol.1</a></td>\n<td>Booster pack</td>\n\
            <td>4 February 1999</td>\n<td>\n</td></tr>\n</tbody></table>\n\
            <table class=\"wikitable sortable card-list\">\n\n<tbody><tr>\n<th scope=\"col\">Abbr.\n</th>\n\
            <th scope=\"col\">Name\n</th>\n<th scope=\"col\">Type\n</th>\n<th scope=\"col\">Release date\n</th>\n\
            <th scope=\"col\">Notes\n</th></tr>\n\
            <tr>\n<td>YAS1</td>\n<td><a href=\"/wiki/Original_Artwork_Duel_Set:_Yugi\" \
            title=\"Original Artwork Duel Set: Yugi\">Original Artwork Duel Set: Yugi</a></td>\n\
            <td><a href=\"/wiki/Collector%27s_Set\" title=\"Collector&#039;s Set\">Collector's Set</a></td>\n\
            <td>October 2026</td>\n<td>\n</td></tr>\n\
            <tr>\n<td>IMPH-S</td>\n<td><a href=\"/wiki/Immortal_Phoenix_%2B1_Expansion_Pack\" \
            title=\"Immortal Phoenix +1 Expansion Pack\">Immortal Phoenix +1 Expansion Pack</a></td>\n\
            <td><a href=\"/wiki/%2B1_Bonus_Pack\" title=\"+1 Bonus Pack\">+1 Bonus Pack</a></td>\n\
            <td>31 October 2026</td>\n<td>\n</td></tr>\n\
            <tr>\n<td>CASSE</td>\n<td>trois cellules seulement</td>\n<td>1 May 2026</td></tr>\n\
            </tbody></table>\n\
            <div class=\"mw-heading mw-heading2\"><h2 id=\"TCG\"><i>TCG</i></h2></div>\n\
            <table><tbody><tr><th>Abbr.</th><th>Name</th><th>Type</th><th>Release date</th><th>Notes</th></tr>\n\
            <tr><td>IMPH</td><td>Immortal Phoenix</td><td>Core Booster</td><td>1 January 2027</td><td></td></tr>\n\
            </tbody></table>";
        let sets = sets_ocg(page);
        let resume: Vec<(String, String, String, Option<String>)> = sets
            .into_iter()
            .map(|s| (s.abreviation, s.nom, s.genre, s.sortie))
            .collect();
        assert_eq!(
            resume,
            vec![
                (
                    String::new(),
                    "Vol.1".to_owned(),
                    "Booster pack".to_owned(),
                    Some("1999-02-04".to_owned())
                ),
                (
                    "YAS1".to_owned(),
                    "Original Artwork Duel Set: Yugi".to_owned(),
                    "Collector's Set".to_owned(),
                    Some("2026-10".to_owned())
                ),
                (
                    "IMPH-S".to_owned(),
                    "Immortal Phoenix +1 Expansion Pack".to_owned(),
                    "+1 Bonus Pack".to_owned(),
                    Some("2026-10-31".to_owned())
                ),
            ]
        );
    }

    /// Sans partie OCG reconnaissable, rien — jamais une ligne du TCG.
    #[test]
    fn une_page_sans_partie_ocg_ne_donne_rien() {
        assert!(sets_ocg(
            "<h2 id=\"TCG\">TCG</h2><table><tr><th>Name</th>\
             <th>Release date</th></tr><tr><td>X</td><td>1 May 2026</td></tr></table>"
        )
        .is_empty());
        assert!(sets_ocg("").is_empty());
    }

    #[test]
    fn une_date_hors_forme_ne_donne_rien() {
        assert_eq!(date_de_sortie("32 April 2026"), None);
        assert_eq!(date_de_sortie("25 Avril 2026"), None);
        assert_eq!(date_de_sortie("25 April 26"), None);
        assert_eq!(date_de_sortie(""), None);
    }
}
