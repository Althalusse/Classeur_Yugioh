// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Les sets OCG que ni la base ni YGOPRODeck ne connaissent, trouvés sur
//! Yugipedia — et que la création bâtit depuis leur Set list.
//!
//! # Pourquoi — 2026-11-26
//!
//! `cardinfo.db` vient de YGOJSON, figée au 2026-04-07, et le repli
//! [`crate::sets_hors_base`] ne connaît que les sets **TCG** d'YGOPRODeck. Un
//! set OCG sorti depuis n'avait donc aucune source : « Original Artwork
//! Collection » (`YAC1`, sorti au Japon le 2026-09-26) n'était ni proposé ni
//! créable — la création d'un classeur OCG absent de la base s'arrête
//! (`creation::decider` → `Impossible`).
//!
//! Yugipedia, lui, a sa Set list. Et l'application savait déjà en tirer des
//! lignes : [`crate::numeros_absents`] ajoute à un classeur les numéros que la
//! base n'a pas — carte de la base retrouvée par son nom, sinon faite de sa
//! fiche Yugipedia (rejoué sur CORI-JP le 2026-10-15 : 32 numéros sur 32). Un
//! classeur bâti entièrement ainsi n'est qu'un classeur dont **tous** les
//! numéros manquent à la base.
//!
//! # Ce que ce module fait
//!
//! Aucune liste des sets OCG n'est à interroger : l'utilisateur nomme le set,
//! par son code (`YAC1`) ou par son nom anglais, comme Yugipedia l'écrit.
//! [`chercher`] trouve sa page « Set Card Lists:… (OCG-JP) », lit le code de
//! ses numéros (`YAC1-JP`) et retient le set dans `bdd/sets_yugipedia.json`.
//! Le sélecteur le montre alors, marqué « via Yugipedia », et
//! [`crate::creation::creer`] le bâtit.
//!
//! # Un code se lit sur la page d'un numéro — 2026-11-26
//!
//! Le premier essai cherchait seulement par le nom : « yac1 » ne donnait rien,
//! aucune page de Set list ne s'appelant ainsi. Yugipedia ne relie pas un code
//! à son set, mais chaque numéro de carte mène à la fiche de la carte, qui
//! liste ses tirages : « YAC1-JP001 » mène à *Exodia the Obliterator*, dont le
//! tableau « OCG sets » porte la ligne `2026-09-26 | YAC1-JP001 | Original
//! Artwork Collection | … | Ultra Rare` ([`numero_du_code`],
//! [`set_du_numero_html`]). Ce tableau est rendu par le wiki, pas écrit dans le
//! wikitext de la fiche : c'est le HTML de la page qui est lu (vérifié le
//! 2026-11-26 sur la page servie).
//!
//! Seulement l'OCG japonais : un set TCG absent de la base passe par
//! YGOPRODeck, qui le connaît.
//!
//! # Proposés d'office, d'après la chronologie — 2026-11-26
//!
//! La recherche à la main supposait qu'on sache le set sorti. Relevé du
//! 2026-11-26 : douze sets OCG dans le cas de YAC1 — `WPP7`, `BETB`, `LPG2`,
//! `26EP`, `UT01`, `26LP`, `DBGV`, `YAS1` à `YAS3`, `IMPH`, `VP26` —, que
//! personne n'aurait vus. À la demande de l'utilisateur (« ok vas-y »),
//! [`actualiser`] lit la page « Set chronology » de Yugipedia
//! ([`ygo_sources::yugipedia::chronologie`], gardée une semaine dans le
//! cache) et retient d'office, à l'ouverture de « Nouveau classeur », ses
//! sets OCG ([`candidats`]) :
//!
//! - sortis depuis le gel de YGOJSON ([`crate::sets_hors_base::DEPUIS`]) —
//!   annoncés compris ; à la précision donnée, `October 2026` comptant pour
//!   tout le mois ;
//! - d'une abréviation simple, deux à six capitales ou chiffres, qui n'est
//!   portée par **aucune autre** ligne : `BETB-S` (paquet bonus, lu avec son
//!   booster par `numeros_absents`), `26TP-2` (volume), `VJMP` ou `26YA`
//!   (séries de promotions sous un même préfixe) restent dehors ;
//! - dont le code — l'abréviation suivie de `-JP` — n'est proposé ni par la
//!   base ni par YGOPRODeck, ni déjà retenu.
//!
//! Leurs Set lists se lisent ensuite d'un coup (cinquante par requête,
//! [`ygo_sources::yugipedia::set_lists`]) : un set n'est retenu que si sa page
//! existe et que la majorité de ses numéros portent bien ce code. Deux
//! requêtes la première fois, puis plus rien tant que la chronologie est
//! fraîche — la recherche à la main reste pour un set que la page n'a pas
//! encore (`RV02`, sorti le 2026-11-21, n'y était pas le 2026-11-26).
//!
//! # Ce qu'un code peut contenir
//!
//! Le code devient un nom de dossier, et il vient d'une page qu'on ne
//! contrôle pas : il n'est retenu qu'à la forme `XXXX-JP` — deux à six
//! lettres majuscules ou chiffres, un tiret, deux lettres ([`code_valide`]).
//! Ni `..` ni séparateur de chemin n'y entre, à la lecture du fichier comme à
//! la création.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use ygo_core::paths::Paths;
use ygo_sources::yugipedia::EntreeSetList;
use ygo_sources::ClientHttp;

use crate::error::{AppError, Result};

/// Nom du fichier, dans `bdd/`.
pub const FICHIER: &str = "sets_yugipedia.json";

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
}

/// Le contenu du fichier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Fichier {
    /// Format du fichier.
    version: u32,
    /// Les sets retenus, triés par code.
    sets: Vec<SetYugipedia>,
}

/// Ce qu'a donné une recherche.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recherche {
    /// Le set est trouvé, et retenu.
    Trouve(SetYugipedia),
    /// Son code est déjà proposé par la base : rien n'est retenu.
    DejaDansLaBase(String),
    /// Aucune Set list OCG japonaise ne porte ce nom.
    PageIntrouvable,
    /// Plusieurs sets commencent ainsi, aucun ne porte exactement ce nom : les
    /// voici, pour que l'utilisateur choisisse.
    Plusieurs(Vec<String>),
    /// La page ne donne aucun numéro japonais exploitable.
    SansNumero(String),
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

/// La page à lire pour ce nom, parmi les titres que Yugipedia rend —
/// fonction **pure**.
///
/// Le nom exact d'abord, sans égard à la casse ; à défaut, la seule page
/// OCG-JP qui commence ainsi. Plusieurs pages et aucune exacte : `Err` rend
/// leurs noms — « Original Artwork » ouvre aussi bien la Collection que les
/// Duel Sets, et choisir à la place de l'utilisateur bâtirait le mauvais
/// classeur. `Err` vide : aucune page.
///
/// ```
/// use ygo_app::sets_yugipedia::choisir_page;
/// let titres = vec![
///     "Set Card Lists:Original Artwork Collection (OCG-JP)".to_owned(),
///     "Set Card Lists:Original Artwork Duel Set: Yugi (OCG-JP)".to_owned(),
/// ];
/// assert_eq!(
///     choisir_page(&titres, "original artwork collection"),
///     Ok((titres[0].clone(), "Original Artwork Collection".to_owned()))
/// );
/// assert_eq!(
///     choisir_page(&titres, "Original Artwork"),
///     Err(vec![
///         "Original Artwork Collection".to_owned(),
///         "Original Artwork Duel Set: Yugi".to_owned(),
///     ])
/// );
/// ```
///
/// # Errors
///
/// Les noms des pages candidates quand aucune ne s'impose.
pub fn choisir_page(
    titres: &[String],
    nom: &str,
) -> std::result::Result<(String, String), Vec<String>> {
    let pages: Vec<(&String, &str)> = titres
        .iter()
        .filter_map(|t| nom_de_la_page(t).map(|n| (t, n)))
        .collect();
    let exacte = pages
        .iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(nom.trim()));
    match (exacte, pages.as_slice()) {
        (Some((titre, n)), _) | (None, [(titre, n)]) => Ok(((*titre).clone(), (*n).to_owned())),
        _ => Err(pages.iter().map(|(_, n)| (*n).to_owned()).collect()),
    }
}

/// Le numéro de carte dont la fiche dira le set d'un code tapé —
/// `yac1` → `YAC1-JP001` ; `None` si la saisie n'a pas la forme d'un code.
///
/// ```
/// use ygo_app::sets_yugipedia::numero_du_code;
/// assert_eq!(numero_du_code(" yac1 ").as_deref(), Some("YAC1-JP001"));
/// assert_eq!(numero_du_code("YAC1-JP").as_deref(), Some("YAC1-JP001"));
/// assert_eq!(numero_du_code("yac1-jpmb28").as_deref(), Some("YAC1-JPMB28"));
/// assert_eq!(numero_du_code("Original Artwork Collection"), None);
/// assert_eq!(numero_du_code("RA05-EN001"), None);
/// ```
#[must_use]
pub fn numero_du_code(saisie: &str) -> Option<String> {
    let saisie = saisie.trim().to_uppercase();
    let (set, suite) = match saisie.split_once('-') {
        Some((set, suite)) => (set, Some(suite)),
        None => (saisie.as_str(), None),
    };
    let set_valide = (2..=6).contains(&set.len())
        && set
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    if !set_valide {
        return None;
    }
    match suite {
        None | Some("JP") => Some(format!("{set}-JP001")),
        Some(numero)
            if numero.len() > 2
                && numero.starts_with("JP")
                && numero.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            Some(format!("{set}-{numero}"))
        }
        Some(_) => None,
    }
}

/// Le set d'un numéro, lu dans le HTML rendu de la fiche de sa carte : la
/// ligne du tableau des tirages (« Sortie | Numéro | Set | … ») dont une
/// cellule est le numéro ; le set est la cellule suivante — fonction **pure**.
///
/// ```
/// use ygo_app::sets_yugipedia::set_du_numero_html;
/// let html = r#"<table><tr><th>Release</th><th>Number</th><th>Set</th></tr>
/// <tr><td>2026-09-26</td><td><a href="/wiki/YAC1-JP001" title="YAC1-JP001">YAC1-JP001</a></td>
/// <td><i><a href="/wiki/X" title="X">THE CHRONICLES DECK: A &amp; B</a></i></td></tr></table>"#;
/// assert_eq!(
///     set_du_numero_html(html, "yac1-jp001").as_deref(),
///     Some("THE CHRONICLES DECK: A & B")
/// );
/// assert_eq!(set_du_numero_html(html, "YAC1-JP002"), None);
/// ```
#[must_use]
pub fn set_du_numero_html(html: &str, numero: &str) -> Option<String> {
    use ygo_sources::yugipedia::html as h;

    let numero = numero.trim();
    h::blocs(html, "tr").into_iter().find_map(|ligne| {
        let cellules: Vec<String> = h::cellules(ligne, "td").into_iter().map(h::texte).collect();
        let i = cellules
            .iter()
            .position(|c| c.eq_ignore_ascii_case(numero))?;
        cellules.get(i + 1).filter(|set| !set.is_empty()).cloned()
    })
}

/// Le set d'un numéro de carte, lu sur la fiche de sa carte — la page du
/// numéro y redirige. `None` sans fiche (le numéro n'a pas de page) ou sans
/// ligne pour ce numéro. Une requête.
async fn set_par_numero(client: &ClientHttp, numero: &str) -> Result<Option<String>> {
    Ok(ygo_sources::yugipedia::artwork::html_page(client, numero)
        .await?
        .and_then(|html| set_du_numero_html(&html, numero)))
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

/// Retient un set — le remplace s'il l'était déjà —, d'un renommage.
///
/// # Errors
///
/// Si le code n'a pas la forme attendue, ou si `bdd/` n'accepte pas
/// l'écriture.
pub fn retenir(paths: &Paths, set: &SetYugipedia) -> Result<()> {
    retenir_tous(paths, std::slice::from_ref(set))
}

/// Retient plusieurs sets d'une écriture — chacun remplace un set déjà retenu
/// sous son code.
///
/// # Errors
///
/// Si un code n'a pas la forme attendue — rien n'est alors écrit —, ou si le
/// fichier ne s'écrit pas.
pub fn retenir_tous(paths: &Paths, nouveaux: &[SetYugipedia]) -> Result<()> {
    if let Some(refuse) = nouveaux.iter().find(|s| !code_valide(&s.code)) {
        return Err(AppError::Creation(format!(
            "code de set refusé : « {} »",
            refuse.code
        )));
    }
    let mut sets = lire(paths);
    sets.retain(|s| !nouveaux.iter().any(|n| n.code == s.code));
    sets.extend(nouveaux.iter().cloned());
    sets.sort_by(|a, b| a.code.cmp(&b.code));
    let dossier = paths.bdd();
    std::fs::create_dir_all(&dossier)?;
    let octets = serde_json::to_vec_pretty(&Fichier { version: 1, sets })?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dossier)?;
    std::io::Write::write_all(&mut tmp, &octets)?;
    tmp.persist(chemin(paths)).map_err(|e| e.error)?;
    Ok(())
}

/// Le code est-il déjà proposé par la base — ou par YGOPRODeck ?
fn deja_propose(paths: &Paths, code: &str) -> bool {
    crate::selecteur::lister(paths, false)
        .is_ok_and(|sets| sets.iter().any(|s| s.code == code && !s.via_yugipedia))
}

/// Un set de la chronologie à proposer d'office.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidat {
    /// Code du classeur — `IMPH-JP`.
    pub code: String,
    /// Nom du set, titre de sa page — `Immortal Phoenix`.
    pub nom: String,
}

/// Les sets OCG de la chronologie à proposer d'office — fonction **pure**.
///
/// Retient une ligne sortie le jour de `depuis` ou après (à la précision de sa
/// date), d'abréviation simple et unique dans la chronologie, dont le code
/// n'est pas dans `exclus` — ce que la base, YGOPRODeck et le fichier
/// proposent déjà. Un code n'est rendu qu'une fois, dans l'ordre de la page.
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
/// ```
#[must_use]
pub fn candidats(
    chronologie: &[ygo_sources::yugipedia::chronologie::SetChronologie],
    exclus: &HashSet<String>,
    depuis: &str,
) -> Vec<Candidat> {
    let mut occurrences: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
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

/// Retient d'office les sets OCG récents de la chronologie Yugipedia que rien
/// ne propose encore ([`candidats`]) — sur un fil de fond, jamais sur celui
/// du rendu. Rend les sets ajoutés.
///
/// `proposes` : les codes que la liste montre déjà hors Yugipedia — base et
/// YGOPRODeck. Deux requêtes au plus (la chronologie, gardée une semaine ; les
/// Set lists des candidats, cinquante par requête, gardées trente jours) ;
/// aucune quand la chronologie est fraîche et ne donne rien de neuf.
///
/// # Errors
///
/// Si Yugipedia ne répond pas, ou si le fichier ne s'écrit pas : rien n'est
/// alors retenu, et le prochain passage recommence.
pub async fn actualiser(
    paths: &Paths,
    client: &ClientHttp,
    proposes: &HashSet<String>,
) -> Result<Vec<SetYugipedia>> {
    use ygo_sources::yugipedia::{self, chronologie};

    let chronologie = chronologie::lire(client)
        .await
        .map_err(|e| AppError::Creation(format!("chronologie Yugipedia : {e}")))?;
    let mut exclus = proposes.clone();
    exclus.extend(lire(paths).into_iter().map(|s| s.code));
    let candidats = candidats(&chronologie, &exclus, crate::sets_hors_base::DEPUIS);
    if candidats.is_empty() {
        return Ok(Vec::new());
    }
    let mut titres: Vec<String> = candidats
        .iter()
        .flat_map(|c| pages_possibles(&c.nom))
        .collect();
    titres.dedup();
    let lues = yugipedia::set_lists(client, &titres)
        .await
        .map_err(|e| AppError::Creation(format!("Set lists Yugipedia : {e}")))?;

    let mut nouveaux = Vec::new();
    for candidat in &candidats {
        let Some((page, entrees)) = pages_possibles(&candidat.nom)
            .iter()
            .find_map(|t| lues.get(t))
        else {
            tracing::debug!(code = %candidat.code, nom = %candidat.nom,
                "set de la chronologie sans Set list OCG-JP");
            continue;
        };
        match code_du_set(entrees) {
            Some((code, nb_cartes)) if code == candidat.code => nouveaux.push(SetYugipedia {
                code,
                nom: nom_de_la_page(page).unwrap_or(&candidat.nom).to_owned(),
                page: page.clone(),
                nb_cartes,
            }),
            autre => tracing::debug!(code = %candidat.code, lu = ?autre,
                "Set list d'un autre code : set laissé à la recherche"),
        }
    }
    if !nouveaux.is_empty() {
        retenir_tous(paths, &nouveaux)?;
        let codes: Vec<&str> = nouveaux.iter().map(|s| s.code.as_str()).collect();
        tracing::info!(sets = nouveaux.len(), codes = ?codes,
            "sets OCG récents retenus d'après la chronologie Yugipedia");
    }
    Ok(nouveaux)
}

/// Cherche sur Yugipedia la Set list OCG japonaise d'un set, par son code
/// (`YAC1`) ou par son nom anglais, et retient le set.
///
/// Un code se lit d'abord sur la fiche de son premier numéro
/// ([`numero_du_code`], [`set_du_numero_html`]) ; sans fiche, la saisie est
/// cherchée comme un nom. Deux à trois requêtes, gardées trente jours dans le
/// cache comme toute réponse Yugipedia : chercher deux fois la même chose ne
/// coûte rien de plus.
///
/// # Errors
///
/// Si Yugipedia ne répond pas, ou si le fichier ne s'écrit pas.
pub async fn chercher(paths: &Paths, client: &ClientHttp, saisie: &str) -> Result<Recherche> {
    use ygo_sources::yugipedia;

    let saisie = saisie.trim();
    if saisie.is_empty() {
        return Ok(Recherche::PageIntrouvable);
    }
    let nom = match numero_du_code(saisie) {
        Some(numero) => set_par_numero(client, &numero)
            .await?
            .unwrap_or_else(|| saisie.to_owned()),
        None => saisie.to_owned(),
    };
    let nom = nom.as_str();
    let titres = yugipedia::resoudre_pages(client, nom, Some("OCG-JP")).await?;
    let (titre, nom_page) = match choisir_page(&titres, nom) {
        Ok(choix) => choix,
        Err(noms) if noms.is_empty() => return Ok(Recherche::PageIntrouvable),
        Err(noms) => return Ok(Recherche::Plusieurs(noms)),
    };
    let (entrees, _) = yugipedia::lire_set_list(client, &titre).await?;
    let Some((code, nb_cartes)) = code_du_set(&entrees) else {
        return Ok(Recherche::SansNumero(titre));
    };
    if deja_propose(paths, &code) {
        return Ok(Recherche::DejaDansLaBase(code));
    }
    let set = SetYugipedia {
        code,
        nom: nom_page,
        page: titre,
        nb_cartes,
    };
    retenir(paths, &set)?;
    tracing::info!(code = %set.code, nom = %set.nom, cartes = set.nb_cartes,
        "set OCG trouvé sur Yugipedia — retenu pour la création");
    Ok(Recherche::Trouve(set))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;
    use ygo_sources::yugipedia::chronologie::SetChronologie;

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
        }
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

    /// Le tableau rendu des tirages d'une fiche (`wikitable sortable card-list
    /// cts`, relevé sur la fiche d'*Exodia the Obliterator*, YAC1-JP001, le
    /// 2026-11-26) : la cellule qui suit le numéro est le set, balises et
    /// entités ôtées ; une ligne d'en-tête ou d'un autre numéro n'en dit rien.
    #[test]
    fn le_set_se_lit_dans_le_tableau_rendu_des_tirages() {
        let html = "<div><h2>OCG sets</h2><table class=\"wikitable\">\n\
            <tr><th>Release</th><th>Number</th><th>Set</th><th>Japanese name</th><th>Rarity</th></tr>\n\
            <tr><td>2025-06-28</td><td><a href=\"/wiki/TTP1-JP001\">TTP1-JP001</a></td>\
            <td><i><a href=\"/wiki/T\">Tactical-Try Pack: Dark Magic / HERO / Mikanko</a></i></td>\
            <td lang=\"ja\">ＴＡＣＴＩＣＡＬ</td><td>Ultra Rare</td></tr>\n\
            <tr><td>2026-09-26</td><td><a href=\"/wiki/YAC1-JP048\" class=\"mw-redirect\" title=\"YAC1-JP048\">YAC1-JP048</a></td>\
            <td><a href=\"/wiki/Original_Artwork_Collection\" title=\"Original Artwork Collection\"><i>Original Artwork Collection</i></a></td>\
            <td lang=\"ja\"><ruby lang=\"ja\"><rb>ＯＲＩＧＩＮＡＬ</rb><rp>（</rp><rt>オリジナル</rt><rp>）</rp></ruby></td>\
            <td><a href=\"/wiki/Ultra_Rare\" title=\"Ultra Rare\">Ultra Rare</a><br><a href=\"/wiki/Secret_Rare\" title=\"Secret Rare\">Secret Rare</a></td></tr>\n\
            </table></div>";
        assert_eq!(
            set_du_numero_html(html, "YAC1-JP048").as_deref(),
            Some("Original Artwork Collection")
        );
        assert_eq!(
            set_du_numero_html(html, "TTP1-JP001").as_deref(),
            Some("Tactical-Try Pack: Dark Magic / HERO / Mikanko")
        );
        assert_eq!(
            set_du_numero_html(html, "Number"),
            None,
            "un en-tête n'est pas une cellule"
        );
        assert_eq!(set_du_numero_html(html, "YAC1-JP001"), None);
    }

    fn ligne(abr: &str, nom: &str, sortie: Option<&str>) -> SetChronologie {
        SetChronologie {
            abreviation: abr.to_owned(),
            nom: nom.to_owned(),
            genre: "Booster pack".to_owned(),
            sortie: sortie.map(str::to_owned),
        }
    }

    /// Le relevé du 2026-11-26, en petit : les sets récents d'abréviation
    /// simple sont proposés ; le paquet bonus, le volume, la série de
    /// promotions, le set de la base, le set d'avant le gel, celui sans date
    /// et celui déjà retenu restent dehors. Un mois seul compte pour tout le
    /// mois.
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
        let exclus: HashSet<String> = ["RV01-JP", "YAC1-JP", "VJMP-JP"]
            .iter()
            .map(|c| (*c).to_owned())
            .collect();
        let codes: Vec<String> = candidats(&chronologie, &exclus, "2026-04-07")
            .into_iter()
            .map(|c| c.code)
            .collect();
        assert_eq!(codes, ["TH01-JP", "WPP7-JP", "BETB-JP", "YAS1-JP"]);
    }

    /// Plusieurs sets écrits à la fois : chacun remplace l'ancien de son code,
    /// et un seul code hors forme fait tout refuser.
    #[test]
    fn plusieurs_sets_se_retiennent_d_une_ecriture() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::depuis_racine(tmp.path());
        retenir(&paths, &set("YAC1-JP", "Original Artwork Collection")).unwrap();
        retenir_tous(
            &paths,
            &[
                set("IMPH-JP", "Immortal Phoenix"),
                set("BETB-JP", "Beyond the Brave"),
            ],
        )
        .unwrap();
        let codes: Vec<String> = lire(&paths).into_iter().map(|s| s.code).collect();
        assert_eq!(codes, ["BETB-JP", "IMPH-JP", "YAC1-JP"]);
        assert!(retenir_tous(
            &paths,
            &[set("UT01-JP", "Utility Selection"), set("../X", "X")]
        )
        .is_err());
        assert_eq!(
            lire(&paths).len(),
            3,
            "rien n'est écrit quand un code est refusé"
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

    /// Le code se tape comme dans la liste — `yac1`, `YAC1-JP` — ou en numéro
    /// complet ; un nom, un numéro anglais ou un code trop long n'en sont pas.
    #[test]
    fn seuls_les_codes_donnent_un_numero() {
        assert_eq!(numero_du_code("yac1").as_deref(), Some("YAC1-JP001"));
        assert_eq!(numero_du_code("MAMO").as_deref(), Some("MAMO-JP001"));
        assert_eq!(numero_du_code("YAC1-JP001").as_deref(), Some("YAC1-JP001"));
        assert_eq!(numero_du_code("Original"), None, "plus de six lettres");
        assert_eq!(numero_du_code("Dark Magician"), None);
        assert_eq!(numero_du_code("YAC1-EN001"), None);
        assert_eq!(numero_du_code("YAC1-JP-01"), None);
        assert_eq!(numero_du_code("../X"), None);
    }

    #[test]
    fn le_fichier_fait_l_aller_retour_et_remplace_un_code_deja_retenu() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::depuis_racine(dir.path());
        assert!(lire(&paths).is_empty());
        retenir(&paths, &set("YAC1-JP", "Original Artwork Collection")).unwrap();
        retenir(&paths, &set("AAAA-JP", "Another Set")).unwrap();
        let mut plus_fourni = set("YAC1-JP", "Original Artwork Collection");
        plus_fourni.nb_cartes = 130;
        retenir(&paths, &plus_fourni).unwrap();
        let sets = lire(&paths);
        assert_eq!(sets.len(), 2);
        assert_eq!(sets[0].code, "AAAA-JP");
        assert_eq!(trouver(&paths, " yac1-jp ").unwrap().nb_cartes, 130);
        assert!(trouver(&paths, "YAC2-JP").is_none());
    }

    /// Un code hors forme n'est ni écrit, ni relu d'un fichier modifié à la
    /// main : il deviendrait un nom de dossier.
    #[test]
    fn un_code_hors_forme_n_entre_ni_ne_sort() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::depuis_racine(dir.path());
        assert!(retenir(&paths, &set("../X-JP", "Piège")).is_err());
        std::fs::create_dir_all(paths.bdd()).unwrap();
        std::fs::write(
            chemin(&paths),
            r#"{"version":1,"sets":[
                {"code":"..\\..\\X-JP","nom":"Piège","page":"p","nb_cartes":1},
                {"code":"YAC1-JP","nom":"Original Artwork Collection","page":"p","nb_cartes":100}
            ]}"#,
        )
        .unwrap();
        let codes: Vec<String> = lire(&paths).into_iter().map(|s| s.code).collect();
        assert_eq!(codes, vec!["YAC1-JP"]);
    }
}
