// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Yugipedia — les Set lists, seule description fidèle du contenu d'un set.
//!
//! Portage de la partie Yugipedia de `module/donnees/sync_reference.py`.
//!
//! # Pourquoi ce module existe
//!
//! Ni l'une ni l'autre des deux API ne décrit correctement la structure d'un
//! set. YGOPRODeck n'a **aucun lien tirage → illustration** : elle expose une
//! liste d'artworks et une liste de tirages sans jamais dire lequel va avec
//! lequel. YGOJSON a ce lien, mais tantôt il **énumère** (`LDK2-ENK01` reçoit
//! les huit artworks connus de Blue-Eyes alors que deux existent), tantôt il
//! est **aveugle** (`RA02` : sept cartes en artwork alternatif, aucune vue).
//!
//! La page « Set Card Lists » de Yugipedia, elle, décrit le contenu physique —
//! une ligne par groupe de tirages, avec ses raretés :
//!
//! ```text
//! LOCR-JP001; Blue-Eyes White Dragon…; Ultra Rare, Secret Rare
//! LOCR-JP001; Blue-Eyes White Dragon…; Ultra Rare, Prismatic Secret Rare,
//!             Grand Master Rare // description::(extended art)
//! ```
//!
//! Deux tirages normaux et trois extended art : cinq. C'est ce que contient la
//! boîte, et c'est ce que `cardinfo.db` doit contenir.
//!
//! # Module interdit de paraphrase
//!
//! Le cahier des charges classe ce parsing parmi les deux modules à porter
//! **à la lettre**. Le wikitext est une donnée que l'application ne contrôle
//! pas, écrite à la main par des contributeurs ; chaque tolérance du parser
//! Python correspond à une forme réellement rencontrée. En reformuler la
//! logique, c'est perdre celles qu'on n'a pas su reconnaître.

pub mod artwork;
pub mod chronologie;
pub mod galerie;
pub mod html;
pub mod structure;

use std::collections::{HashMap, HashSet};

use serde::Deserialize;

use crate::error::{Result, SourceError};
use crate::http::ClientHttp;

/// Point d'entrée de l'API MediaWiki de Yugipedia.
pub const API: &str = "https://yugipedia.com/api.php";

/// Nombre maximal de pages rendues par `prefixsearch` (`pslimit` du Python).
pub const LIMITE_RECHERCHE: u32 = 20;

// ─────────────────────────────────────────────────────────────────────────────
// Entrées de Set list
// ─────────────────────────────────────────────────────────────────────────────

/// Une ligne de `{{Set list}}`, telle que `parse_set_list` la rend.
///
/// Une entrée décrit **un groupe de tirages** : un numéro, un nom, et la liste
/// des raretés sous lesquelles ce groupe existe. Un même numéro peut donc
/// apparaître sur plusieurs entrées — typiquement une pour le cadre normal et
/// une pour l'extended art.
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, Deserialize)]
pub struct EntreeSetList {
    /// Numéro de collection, `LOCR-JP001`.
    pub numero: String,
    /// Nom de la carte, liens wiki déroulés et entités HTML décodées.
    pub nom: String,
    /// Raretés de ce groupe de tirages.
    pub raretes: Vec<String>,
    /// La note contient-elle « extended art » ?
    ///
    /// Signal **partiel** : `ygo-app::overframe` en croise d'autres, la
    /// mention étant souvent absente du wikitext. Il est conservé tel quel
    /// pour rester comparable au Python.
    pub extended_art: bool,
    /// Ce qui suit `//` sur la ligne, nettoyé de ses espaces.
    pub note: String,
    /// Le numéro manquait à la ligne et a été **déduit** de sa place dans la
    /// page ([`structure::deduire_numeros`], 2026-11-27) : `YAC1-JP071` pour
    /// le premier des trente Manga-Style que la Set list liste sans numéro.
    #[serde(default)]
    pub numero_deduit: bool,
}

// ─────────────────────────────────────────────────────────────────────────────
// Parsing du wikitext
// ─────────────────────────────────────────────────────────────────────────────

const BALISE: &str = "{{Set list";

/// Corps de chaque bloc `{{Set list …}}` du wikitext.
///
/// Portage de `_extract_set_list_blocks`. Le découpage se fait au **compteur
/// d'accolades**, pas à la première fermeture rencontrée : les blocs
/// contiennent des modèles imbriqués (`{{Card list}}`, `{{Ruby}}`…) et une
/// recherche naïve de `}}` couperait au milieu.
///
/// # Écart assumé
///
/// Le Python cherche la balise dans une **copie minusculée** du wikitext tout
/// en découpant l'original — ce qui décale les indices si la mise en
/// minuscules change la longueur du texte (`İ` turc, par exemple). Ici la
/// recherche est insensible à la casse **ASCII** et travaille sur la chaîne
/// d'origine : même résultat sur tout wikitext réel, sans le décalage
/// possible.
pub fn extraire_blocs(wikitext: &str) -> Vec<&str> {
    extraire_blocs_de(wikitext, BALISE)
}

/// [`extraire_blocs`] pour une autre balise : `{{Set gallery` ([`galerie`]).
/// Même compteur d'accolades, mêmes bornes — une seule règle pour les deux
/// sortes de pages.
pub fn extraire_blocs_de<'a>(wikitext: &'a str, balise: &str) -> Vec<&'a str> {
    let octets = wikitext.as_bytes();
    let balise = balise.as_bytes();
    let mut blocs = Vec::new();
    let mut depart = 0usize;

    while let Some(debut) = trouver_ascii_insensible(octets, balise, depart) {
        let mut profondeur = 0i32;
        let mut j = debut;
        // Le Python s'arrête à `len - 1` : une accolade isolée en toute fin de
        // texte ne peut pas ouvrir de paire.
        while j + 1 < octets.len() {
            match (octets.get(j), octets.get(j + 1)) {
                (Some(b'{'), Some(b'{')) => {
                    profondeur += 1;
                    j += 2;
                }
                (Some(b'}'), Some(b'}')) => {
                    profondeur -= 1;
                    j += 2;
                    if profondeur == 0 {
                        break;
                    }
                }
                _ => j += 1,
            }
        }
        let ouverture = debut + balise.len();
        let fermeture = j.saturating_sub(2);
        // Un découpage qui se croise donne un bloc vide, comme la tranche
        // Python `wikitext[a:b]` avec a > b — cas d'une balise ouverte que
        // rien ne referme, en fin de page tronquée.
        let bloc = if fermeture > ouverture
            && wikitext.is_char_boundary(ouverture)
            && wikitext.is_char_boundary(fermeture)
        {
            wikitext.get(ouverture..fermeture).unwrap_or("")
        } else {
            ""
        };
        blocs.push(bloc);
        // Le Python reprend exactement à `j`. La borne basse est une sécurité
        // sans effet observable : `j` dépasse toujours `debut` puisque la
        // balise fait au moins dix caractères, et sans elle une balise en
        // toute fin de texte bouclerait indéfiniment.
        depart = j.max(debut + 1);
    }
    blocs
}

/// Recherche d'un motif ASCII, insensible à la casse, à partir de `depuis`.
fn trouver_ascii_insensible(foin: &[u8], aiguille: &[u8], depuis: usize) -> Option<usize> {
    if aiguille.is_empty() || foin.len() < aiguille.len() {
        return None;
    }
    (depuis..=foin.len() - aiguille.len()).find(|&i| {
        foin.get(i..i + aiguille.len())
            .is_some_and(|f| f.eq_ignore_ascii_case(aiguille))
    })
}

/// Déroule les liens wiki et décode les entités HTML.
///
/// Portage de `_clean` : `[[Blue-Eyes White Dragon|Blue-Eyes]]` devient
/// `Blue-Eyes`, `[[Dark Magician]]` devient `Dark Magician`, puis les entités
/// HTML sont décodées et les espaces de bord retirés.
///
/// Les modèles d'échappement de MediaWiki sont rendus à leur caractère :
/// `{{=}}` → `=`, `{{!}}` → `|`. Sans cela, « Sky Striker Ace {{=}} Zero »
/// ne retrouvait pas sa carte (simulation du 2026-10-29 : `DUAD-FR049`,
/// `L26D-FRS34`, `TAEV-FR067` « Damage {{=}} Reptile »).
///
/// ```
/// use ygo_sources::yugipedia::nettoyer;
/// assert_eq!(nettoyer("Sky Striker Ace {{=}} Zero"), "Sky Striker Ace = Zero");
/// assert_eq!(nettoyer("[[Damage {{=}} Reptile]]"), "Damage = Reptile");
/// assert_eq!(nettoyer("A {{!}} B"), "A | B");
/// ```
///
/// # Les caractères invisibles — 2026-10-10
///
/// La simulation sur 50 sets en a trouvé dans les Set lists :
/// « `Sea Archiver\u{200E}\u{200E}` » (`SD33-JP003`), « `Speedroid
/// Hexasaucer\u{200E}` » (`19PP-JP008`)… Invisibles à l'écran, ils font
/// échouer toute comparaison de noms — c'est sans doute ainsi que YGOJSON a
/// perdu ces tirages. Les retirer ici sert toute la chaîne : numéros absents,
/// passe artworks, variantes. Depuis le 2026-12-22 la règle est celle de tout
/// le programme ([`ygo_core::surete::nom_lisible`]), caractères de contrôle
/// compris.
pub fn nettoyer(texte: &str) -> String {
    let texte = texte.replace("{{=}}", "=").replace("{{!}}", "|");
    let sans_liens = regex_lien().replace_all(&texte, "$1");
    let decode = html_escape::decode_html_entities(&sans_liens);
    ygo_core::surete::nom_lisible(&decode).trim().to_owned()
}

/// `\[\[(?:[^\]|]*\|)?([^\]]+)\]\]` — compilée une fois.
fn regex_lien() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        #[allow(clippy::expect_used)]
        regex::Regex::new(r"\[\[(?:[^\]|]*\|)?([^\]]+)\]\]").expect("motif de lien wiki constant")
    })
}

/// Analyse tous les blocs `{{Set list}}` d'une page.
///
/// Portage de `parse_set_list`. Le format d'une ligne de carte :
///
/// ```text
/// | LOCR-JP001; Blue-Eyes; Ultra Rare, Secret Rare // description::(extended art)
///   └ numéro    └ nom      └ raretés                 └ note
/// ```
///
/// Une ligne **sans point-virgule** n'est pas une carte mais une ligne de
/// paramètres du modèle (`|rarities=Common|region=JP`). Ses affectations
/// deviennent les valeurs par défaut des lignes suivantes du même bloc : une
/// carte sans colonne de raretés hérite alors de `rarities=`. C'est ce qui
/// rend les Set lists lisibles, et ce qui rend leur parsing sensible à
/// l'ordre.
///
/// # Écart au Python — 2026-11-27
///
/// Une page dont les **dernières** lignes n'ont pas de numéro — les trente
/// Manga-Style d'`Original Artwork Collection`, après `YAC1-JP070` — reçoit
/// leurs numéros de [`structure::deduire_numeros`], marqués
/// [`EntreeSetList::numero_deduit`]. Toute autre page sort telle quelle.
///
/// Une page démesurée ne rend rien : voir [`analyser_set_list`], qui le dit.
pub fn parse_set_list(wikitext: &str) -> Vec<EntreeSetList> {
    analyser_set_list(wikitext).unwrap_or_default()
}

/// Taille d'une page au-delà de laquelle elle n'est plus analysée. La plus
/// grosse des 330 Set lists et galeries relevées pèse 34 Ko.
pub(crate) const MAX_WIKITEXTE: usize = 1024 * 1024;

/// Lignes de carte par page. La plus longue en a 450 (`MP25`).
pub(crate) const MAX_LIGNES: usize = 3000;

/// Raretés par ligne, en-tête du bloc compris. Le plus relevé est 7 (`RA05`).
const MAX_RARETES_PAR_LIGNE: usize = 40;

/// Tirages par page — lignes × raretés. `RA04`, le plus gros, en a un millier.
const MAX_TIRAGES: usize = 20_000;

/// Longueur d'un libellé de rareté. Le plus long relevé fait 34 caractères.
pub(crate) const MAX_LIBELLE: usize = 80;

/// L'erreur d'une page qui dépasse ce qu'un vrai set peut contenir.
pub(crate) fn page_demesuree(quoi: &str) -> SourceError {
    SourceError::Archive(format!(
        "page Yugipedia démesurée ({quoi}) — sans doute vandalisée, elle n'est pas lue"
    ))
}

/// [`parse_set_list`], qui **dit** quand la page est trop grosse pour être
/// vraie.
///
/// # Pourquoi des bornes — audit du 2026-12-22, défaut C5
///
/// Tout le monde peut modifier une page de Yugipedia. Les raretés d'un en-tête
/// de bloc sont recopiées sur chaque ligne qui n'en écrit pas : 3 000 raretés
/// et 3 000 lignes — une page de 36 Ko — demandaient neuf millions de textes et
/// épuisaient la mémoire. Les bornes sont mesurées sur les 305 Set lists
/// gardées par l'installation réelle, avec une large marge ; une page qui les
/// dépasse n'est pas lue à moitié, elle est refusée.
///
/// Un numéro qui n'en a pas la forme ([`ygo_core::surete::numero_propre`]) fait
/// ignorer sa ligne ; un numéro **absent**, non : la page peut le laisser à
/// déduire.
///
/// # Errors
///
/// Rend une erreur si une borne est dépassée.
pub fn analyser_set_list(wikitext: &str) -> Result<Vec<EntreeSetList>> {
    if wikitext.len() > MAX_WIKITEXTE {
        return Err(page_demesuree("taille"));
    }
    let mut cartes = Vec::new();
    let mut tirages = 0;
    for corps in extraire_blocs(wikitext) {
        // Les paramètres du modèle, accumulés au fil du bloc.
        let mut defauts: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
        for ligne in corps.split('\n') {
            let ligne = ligne.trim();
            if ligne.is_empty() {
                continue;
            }
            if !ligne.contains(';') {
                for jeton in ligne.split('|') {
                    if let Some((cle, valeur)) = jeton.split_once('=') {
                        defauts.insert(cle.trim(), valeur.trim());
                    }
                }
                continue;
            }
            let entree = ligne.trim_start_matches('|').trim();
            let (principal, note) = match entree.split_once("//") {
                Some((avant, apres)) => (avant, apres.trim()),
                None => (entree, ""),
            };
            let champs: Vec<&str> = principal.split(';').map(str::trim).collect();

            let numero_brut = champs.first().copied().unwrap_or_default();
            let numero = if numero_brut.is_empty() {
                String::new()
            } else {
                match ygo_core::surete::numero_propre(numero_brut) {
                    Some(n) => n.into_owned(),
                    None => {
                        tracing::warn!(
                            debut = %numero_brut.chars().take(24).collect::<String>(),
                            longueur = numero_brut.len(),
                            "Set list : ligne ignorée, son numéro n'en a pas la forme"
                        );
                        continue;
                    }
                }
            };
            let nom = champs.get(1).map(|c| nettoyer(c)).unwrap_or_default();
            // Colonne de raretés vide ou absente : on hérite de l'en-tête.
            let raretes_brutes = match champs.get(2) {
                Some(c) if !c.is_empty() => *c,
                _ => defauts.get("rarities").copied().unwrap_or_default(),
            };
            // Comptées avant d'être recopiées : la borne passe avant la mémoire.
            let raretes: Vec<&str> = raretes_brutes
                .split(',')
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .take(MAX_RARETES_PAR_LIGNE + 1)
                .collect();
            if raretes.len() > MAX_RARETES_PAR_LIGNE {
                return Err(page_demesuree("raretés d'une ligne"));
            }
            if raretes.iter().any(|r| r.chars().count() > MAX_LIBELLE) {
                return Err(page_demesuree("libellé de rareté"));
            }
            tirages += raretes.len();
            if cartes.len() >= MAX_LIGNES || tirages > MAX_TIRAGES {
                return Err(page_demesuree("nombre de lignes ou de tirages"));
            }

            cartes.push(EntreeSetList {
                numero,
                nom,
                raretes: raretes.into_iter().map(str::to_owned).collect(),
                extended_art: note.to_lowercase().contains("extended art"),
                note: note.to_owned(),
                numero_deduit: false,
            });
        }
    }
    structure::deduire_numeros(&mut cartes);
    Ok(cartes)
}

// ─────────────────────────────────────────────────────────────────────────────
// Réseau
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
struct ReponseRecherche {
    query: RequeteRecherche,
}

#[derive(Deserialize)]
struct RequeteRecherche {
    #[serde(default)]
    prefixsearch: Vec<PageTrouvee>,
}

#[derive(Deserialize)]
struct PageTrouvee {
    title: String,
}

#[derive(Deserialize)]
struct ReponseParse {
    parse: ContenuParse,
}

#[derive(Deserialize)]
struct ContenuParse {
    wikitext: String,
    #[serde(default)]
    revid: Option<i64>,
}

/// Titres des pages « Set Card Lists » d'un set.
///
/// Portage de `resolve_set_pages`. La recherche se fait par **`prefixsearch`**
/// et non par recherche plein texte : celle-ci ne couvre pas ce namespace de
/// façon fiable — constat du Python, conservé.
///
/// `region` (`OCG-JP`, `TCG-EN`…) filtre sur le suffixe entre parenthèses du
/// titre. Sans région, tous les titres sont rendus dans l'ordre de l'API.
pub async fn resoudre_pages(
    client: &ClientHttp,
    nom_set: &str,
    region: Option<&str>,
) -> Result<Vec<String>> {
    let url = url_api(&[
        ("action", "query"),
        ("list", "prefixsearch"),
        ("pssearch", &format!("Set Card Lists:{nom_set}")),
        ("pslimit", &LIMITE_RECHERCHE.to_string()),
    ]);
    let reponse: ReponseRecherche = client.get_json(&url).await?;
    let mut titres: Vec<String> = reponse
        .query
        .prefixsearch
        .into_iter()
        .map(|p| p.title)
        .collect();
    if let Some(region) = region {
        let marqueur = format!("({region})");
        titres.retain(|t| t.contains(&marqueur));
    }
    Ok(titres)
}

/// Entrées de Set list d'une page, avec le numéro de révision.
///
/// Portage de `fetch_set_cards`. Les redirections sont suivies (`redirects`),
/// et le `revid` rendu sert de **garde d'idempotence** : un set dont la
/// révision n'a pas bougé n'est pas retraité.
pub async fn lire_set_list(
    client: &ClientHttp,
    titre: &str,
) -> Result<(Vec<EntreeSetList>, Option<i64>)> {
    let url = url_api(&[
        ("action", "parse"),
        ("page", titre),
        ("prop", "wikitext|revid"),
        ("redirects", "true"),
    ]);
    lire_parse(client, &url).await
}

/// Entrées de Set list d'une **révision figée**.
///
/// Absent du Python, et c'est précisément le point : le wikitext d'une page
/// vivante change, celui d'une révision jamais. C'est ce qui rend l'oracle de
/// cette passe reproductible — `overframe_sync` conserve le `revid` qu'a vu
/// chaque construction de base, et cette fonction permet d'y revenir.
pub async fn lire_set_list_revision(
    client: &ClientHttp,
    revid: i64,
) -> Result<(Vec<EntreeSetList>, Option<i64>)> {
    let url = url_api(&[
        ("action", "parse"),
        ("oldid", &revid.to_string()),
        ("prop", "wikitext|revid"),
    ]);
    lire_parse(client, &url).await
}

async fn lire_parse(client: &ClientHttp, url: &str) -> Result<(Vec<EntreeSetList>, Option<i64>)> {
    client
        .get_json_analyse(url, |reponse: ReponseParse| {
            Ok((
                analyser_set_list(&reponse.parse.wikitext)?,
                reponse.parse.revid,
            ))
        })
        .await
}

/// Construit l'URL de l'API avec les paramètres communs du Python
/// (`format=json`, `formatversion=2`) et l'encodage de pourcentage.
pub(crate) fn url_api(parametres: &[(&str, &str)]) -> String {
    let mut url = format!("{API}?format=json&formatversion=2");
    for (cle, valeur) in parametres {
        url.push('&');
        url.push_str(cle);
        url.push('=');
        url.push_str(&encoder(valeur));
    }
    url
}

/// Combien de titres une requête peut regrouper — la limite de MediaWiki pour
/// un client ordinaire.
pub const TITRES_PAR_REQUETE: usize = 50;

/// Réponse de `prop=imageinfo` (`formatversion=2`).
#[derive(Debug, Default, Deserialize)]
struct ReponseFichiers {
    #[serde(default)]
    query: Option<QueryFichiers>,
}

#[derive(Debug, Default, Deserialize)]
struct QueryFichiers {
    #[serde(default)]
    normalized: Vec<Normalisation>,
    #[serde(default)]
    pages: Vec<PageFichier>,
}

#[derive(Debug, Deserialize)]
struct Normalisation {
    from: String,
    to: String,
}

#[derive(Debug, Deserialize)]
struct PageFichier {
    title: String,
    #[serde(default)]
    missing: bool,
    #[serde(default)]
    invalid: bool,
    #[serde(default)]
    imageinfo: Vec<serde_json::Value>,
}

/// La réponse rend-elle une page — présente ou `missing` — par fichier
/// demandé ?
fn complete(reponse: &ReponseFichiers, demandes: usize) -> bool {
    reponse
        .query
        .as_ref()
        .is_some_and(|q| q.pages.len() >= demandes)
}

/// Les noms de la demande que la réponse dit présents — fonction **pure**.
///
/// MediaWiki **normalise** les titres (première lettre en capitale, `_` en
/// espace) et le dit dans `normalized` : la correspondance repasse par là,
/// sans quoi un nom présent passerait pour absent.
fn presents(reponse: &ReponseFichiers, demandes: &[String]) -> HashSet<String> {
    let Some(q) = &reponse.query else {
        return HashSet::new();
    };
    let normalise: HashMap<&str, &str> = q
        .normalized
        .iter()
        .map(|n| (n.from.as_str(), n.to.as_str()))
        .collect();
    let existe: HashSet<&str> = q
        .pages
        .iter()
        .filter(|p| !p.missing && !p.invalid && !p.imageinfo.is_empty())
        .map(|p| p.title.as_str())
        .collect();
    demandes
        .iter()
        .filter(|nom| {
            let titre = format!("File:{nom}");
            let final_ = normalise.get(titre.as_str()).copied().unwrap_or(&titre);
            existe.contains(final_)
        })
        .cloned()
        .collect()
}

/// Parmi ces noms de fichiers, lesquels existent sur Yugipedia.
///
/// # Pourquoi — 2026-10-02
///
/// `Yugipedia:API` : *« The content of multiple pages can be bundled together
/// into a single request with a pipe »*. Vérifier 27 images de repli coûte
/// ainsi **une** requête au lieu de 27 téléchargements voués au 404 — et
/// seules celles qui existent sont ensuite retéléchargées.
///
/// Ces réponses ne passent **pas** par le cache de 30 jours
/// ([`crate::cache::duree_de_cache`]) : elles sont faites pour voir ce qui a
/// changé, une fois par mise à jour de la base.
///
/// # Errors
///
/// Rend une erreur sur une panne réseau ou une réponse illisible.
pub async fn fichiers_existants(client: &ClientHttp, noms: &[String]) -> Result<HashSet<String>> {
    let mut trouves = HashSet::new();
    for lot in noms.chunks(TITRES_PAR_REQUETE) {
        let titres: Vec<String> = lot.iter().map(|n| format!("File:{n}")).collect();
        let url = url_api(&[
            ("action", "query"),
            ("prop", "imageinfo"),
            ("iiprop", "url"),
            ("titles", &titres.join("|")),
        ]);
        let valeur: serde_json::Value = client.get_json(&url).await?;
        if let Some(e) = erreur_api(&valeur) {
            return Err(e);
        }
        let reponse: ReponseFichiers = serde_json::from_value(valeur)
            .map_err(|e| SourceError::deserialisation(url.clone(), e))?;
        // Une réponse qui ne parle pas de chaque fichier demandé n'est pas un
        // « absent » : c'est une réponse qu'on ne comprend pas. La lire comme
        // « rien n'existe » serait faux sans que rien ne le dise.
        if !complete(&reponse, lot.len()) {
            return Err(SourceError::Statut {
                url: url.clone(),
                statut: 0,
            });
        }
        trouves.extend(presents(&reponse, lot));
    }
    Ok(trouves)
}

/// Réponse d'une lecture de fiches (`redirects` + `revisions`, `formatversion=2`).
#[derive(Debug, Default, Deserialize)]
struct ReponseTitres {
    #[serde(default)]
    query: Option<QueryTitres>,
}

#[derive(Debug, Default, Deserialize)]
struct QueryTitres {
    #[serde(default)]
    normalized: Vec<Normalisation>,
    #[serde(default)]
    redirects: Vec<Normalisation>,
    #[serde(default)]
    pages: Vec<PageTitre>,
}

#[derive(Debug, Deserialize)]
struct PageTitre {
    title: String,
    #[serde(default)]
    missing: bool,
    #[serde(default)]
    invalid: bool,
    #[serde(default)]
    revisions: Vec<RevisionFiche>,
}

/// Une révision de fiche.
///
/// Yugipedia tourne sur un MediaWiki qui **ignore** `rvslots` (« *Unrecognized
/// parameter* ») et rend le wikitext directement dans `content` — vu le
/// 2026-10-10 sur la fiche de `LOCH-JP013`. Les versions récentes le rangent
/// dans `slots.main.content`. Les deux formes sont lues : la première faisait
/// passer une fiche complète pour une fiche sans password.
#[derive(Debug, Deserialize)]
struct RevisionFiche {
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    slots: Option<SlotsFiche>,
}

impl RevisionFiche {
    /// Le wikitext, où que la version de MediaWiki l'ait rangé.
    fn wikitext(&self) -> Option<&str> {
        self.content.as_deref().or_else(|| {
            self.slots
                .as_ref()
                .and_then(|s| s.main.as_ref())
                .map(|m| m.content.as_str())
        })
    }
}

#[derive(Debug, Deserialize)]
struct SlotsFiche {
    #[serde(default)]
    main: Option<ContenuFiche>,
}

#[derive(Debug, Deserialize)]
struct ContenuFiche {
    #[serde(default)]
    content: String,
}

/// Ce que Yugipedia dit d'une carte : sa fiche, et son password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fiche {
    /// Titre de la fiche, redirections suivies.
    pub titre: String,
    /// Le password imprimé sur la carte — l'identifiant YGOPRODeck — s'il est
    /// renseigné. Absent pour une carte qui n'en porte pas.
    pub password: Option<i64>,
    /// Ce que la fiche dit de la carte elle-même, quand elle porte un
    /// `{{CardTable2}}` lisible (cf. [`carte_du_wikitext`]).
    pub carte: Option<CarteFiche>,
}

/// La carte telle que sa fiche Yugipedia la décrit — de quoi remplir une
/// ligne de classeur quand la base ne la connaît pas encore (2026-10-15 :
/// les cartes sorties après le gel de YGOJSON, `CORI-JP015`…).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CarteFiche {
    /// Nom français officiel (`fr_name`), s'il existe.
    pub nom_fr: Option<String>,
    /// `monster`, `spell` ou `trap` — l'écriture de la base.
    pub type_carte: String,
    /// Attribut (`DARK`…) — monstres seulement.
    pub attribut: Option<String>,
    /// Type de monstre (`Spellcaster`), ou propriété d'une magie ou d'un
    /// piège (`Quick-Play`).
    pub race: Option<String>,
    /// Niveau, rang, ou valeur Lien (nombre de flèches).
    pub niveau: Option<i64>,
    /// Attaque — `None` pour `?`.
    pub atk: Option<i64>,
    /// Défense — `None` pour `?` et pour un monstre Lien.
    pub def: Option<i64>,
}

/// La carte décrite par le `{{CardTable2}}` d'une fiche — fonction **pure**.
///
/// `None` si le modèle n'y est pas, ou s'il ne dit ni le type de la carte ni
/// son attribut : une ligne ne se fabrique pas sur une fiche qu'on ne
/// comprend pas.
///
/// ```
/// use ygo_sources::yugipedia::carte_du_wikitext;
/// let w = "{{CardTable2\n| fr_name = Aleister le Réminiscent\n| attribute = DARK\n\
///          | types = Spellcaster / Effect\n| level = 4\n| atk = 1800\n| def = 1000\n}}";
/// let c = carte_du_wikitext(w).unwrap();
/// assert_eq!(c.type_carte, "monster");
/// assert_eq!(c.nom_fr.as_deref(), Some("Aleister le Réminiscent"));
/// assert_eq!((c.niveau, c.atk, c.def), (Some(4), Some(1800), Some(1000)));
/// assert_eq!(c.race.as_deref(), Some("Spellcaster"));
/// ```
#[must_use]
pub fn carte_du_wikitext(wikitext: &str) -> Option<CarteFiche> {
    let debut = wikitext.find("{{CardTable2")?;
    let mut champs: HashMap<String, String> = HashMap::new();
    for ligne in wikitext.get(debut..)?.lines().skip(1) {
        let ligne = ligne.trim();
        if ligne.starts_with("}}") {
            break;
        }
        let Some(reste) = ligne.strip_prefix('|') else {
            continue;
        };
        if let Some((cle, valeur)) = reste.split_once('=') {
            champs
                .entry(cle.trim().to_owned())
                .or_insert_with(|| valeur.trim().to_owned());
        }
    }
    let valeur = |cle: &str| {
        champs
            .get(cle)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let nombre = |cle: &str| -> Option<i64> {
        let v = valeur(cle)?;
        let chiffres: String = v.chars().take_while(char::is_ascii_digit).collect();
        chiffres.parse().ok()
    };
    let attribut = valeur("attribute");
    let type_carte = match valeur("card_type").map(|t| t.to_ascii_lowercase()) {
        Some(t) if t.starts_with("spell") => "spell",
        Some(t) if t.starts_with("trap") => "trap",
        _ if attribut.is_some() => "monster",
        _ => return None,
    };
    let race = if type_carte == "monster" {
        valeur("types").and_then(|t| t.split('/').next().map(|s| s.trim().to_owned()))
    } else {
        valeur("property")
    }
    .filter(|r| !r.is_empty());
    let fleches = valeur("link_arrows")
        .map(|f| f.split(',').filter(|x| !x.trim().is_empty()).count())
        .and_then(|n| i64::try_from(n).ok());
    Some(CarteFiche {
        nom_fr: valeur("fr_name"),
        type_carte: type_carte.to_owned(),
        attribut,
        race,
        niveau: nombre("level").or_else(|| nombre("rank")).or(fleches),
        atk: nombre("atk"),
        def: if fleches.is_some() {
            None
        } else {
            nombre("def")
        },
    })
}

/// Le password d'une fiche de carte, lu dans son wikitext.
///
/// ```text
/// {{CardTable2
/// | password    = 75787708
/// ```
fn password_du_wikitext(wikitext: &str) -> Option<i64> {
    wikitext.lines().find_map(|ligne| {
        let (cle, valeur) = ligne
            .trim_start_matches(|c: char| c == '|' || c.is_whitespace())
            .split_once('=')?;
        if cle.trim() != "password" {
            return None;
        }
        let chiffres: String = valeur
            .trim()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        chiffres.parse::<i64>().ok().filter(|p| *p > 0)
    })
}

/// Pour chaque titre demandé dont la page finale existe : la demande, le
/// titre final et la page — fonction **pure**.
///
/// Le chemin est celui de MediaWiki : normalisation (capitale initiale, `_`),
/// puis redirection, éventuellement en chaîne. Un titre dont la page finale
/// n'existe pas n'est pas rendu : on ne devine pas.
fn pages_resolues<'a>(
    reponse: &'a ReponseTitres,
    demandes: &'a [String],
) -> Vec<(&'a String, &'a str, &'a PageTitre)> {
    let Some(q) = &reponse.query else {
        return Vec::new();
    };
    let normalise: HashMap<&str, &str> = q
        .normalized
        .iter()
        .map(|n| (n.from.as_str(), n.to.as_str()))
        .collect();
    let redirige: HashMap<&str, &str> = q
        .redirects
        .iter()
        .map(|r| (r.from.as_str(), r.to.as_str()))
        .collect();
    let pages: HashMap<&str, &PageTitre> = q
        .pages
        .iter()
        .filter(|p| !p.missing && !p.invalid)
        .map(|p| (p.title.as_str(), p))
        .collect();
    demandes
        .iter()
        .filter_map(|nom| {
            let mut titre = normalise.get(nom.as_str()).copied().unwrap_or(nom.as_str());
            // Une chaîne de redirections reste courte ; la borne évite une
            // boucle sur une réponse aberrante.
            for _ in 0..5 {
                match redirige.get(titre) {
                    Some(suivant) => titre = suivant,
                    None => break,
                }
            }
            pages.get(titre).map(|page| (nom, titre, *page))
        })
        .collect()
}

/// La fiche de chaque nom demandé — fonction **pure** ([`pages_resolues`]).
fn fiches_de(reponse: &ReponseTitres, demandes: &[String]) -> HashMap<String, Fiche> {
    pages_resolues(reponse, demandes)
        .into_iter()
        .map(|(nom, titre, page)| {
            let wikitext = page.revisions.first().and_then(RevisionFiche::wikitext);
            (
                nom.clone(),
                Fiche {
                    titre: titre.to_owned(),
                    password: wikitext.and_then(password_du_wikitext),
                    carte: wikitext.and_then(carte_du_wikitext),
                },
            )
        })
        .collect()
}

/// La Set list de chaque titre demandé — fonction **pure**
/// ([`pages_resolues`]) : titre final et entrées.
fn set_lists_de(
    reponse: &ReponseTitres,
    demandes: &[String],
) -> HashMap<String, (String, Vec<EntreeSetList>)> {
    pages_resolues(reponse, demandes)
        .into_iter()
        .filter_map(|(demande, titre, page)| {
            let wikitext = page.revisions.first().and_then(RevisionFiche::wikitext)?;
            match analyser_set_list(wikitext) {
                Ok(entrees) => Some((demande.clone(), (titre.to_owned(), entrees))),
                // Une page refusée ne prive pas des quarante-neuf autres.
                Err(e) => {
                    tracing::warn!(page = %titre, erreur = %e, "Set list écartée");
                    None
                }
            }
        })
        .collect()
}

/// Une requête `titles=A|B|…` rendant le contenu des pages, redirections
/// suivies — vérifiée (erreur d'API, réponse sans page), puis passée à
/// `analyser`. Elle n'est gardée en cache qu'après.
async fn lire_titres<V>(
    client: &ClientHttp,
    lot: &[String],
    analyser: impl Fn(&ReponseTitres) -> V,
) -> Result<V> {
    let url = url_api(&[
        ("action", "query"),
        ("redirects", "true"),
        ("prop", "revisions"),
        ("rvprop", "content"),
        ("titles", &lot.join("|")),
    ]);
    client
        .get_json_analyse(&url, |valeur: serde_json::Value| {
            if let Some(e) = erreur_api(&valeur) {
                return Err(e);
            }
            let reponse: ReponseTitres = serde_json::from_value(valeur)
                .map_err(|e| SourceError::deserialisation(url.clone(), e))?;
            // Une page par titre demandé, présente ou `missing` ; aucune, c'est
            // une réponse qu'on ne comprend pas — pas une absence.
            let pages = reponse.query.as_ref().map_or(0, |q| q.pages.len());
            if pages == 0 {
                return Err(SourceError::Statut {
                    url: url.clone(),
                    statut: 0,
                });
            }
            Ok(analyser(&reponse))
        })
        .await
}

/// La fiche Yugipedia de chacun de ces noms de carte : titre et password.
///
/// # Pourquoi — 2026-10-10
///
/// Une Set Card List peut nommer une carte autrement que la base. `LOCH-JP013`
/// est écrite « *Odd-Eyes Pendulum Dragon, Four Heavenly Dragons* » — c'est le
/// titre actuel de sa fiche — quand YGOJSON, et donc `cardinfo.db`, la
/// connaissent sous « *Odd-Eyes Pendulum Dragon of the Four Heavenly
/// Dragons* ». Aucun nom ne fait le pont ; le **password** (75787708), si :
/// il est le même partout, et c'est l'identifiant YGOPRODeck de la base.
///
/// Une requête pour cinquante noms (`titles=A|B|…`, contenu des fiches
/// compris), comme le demande `Yugipedia:API`. Les réponses passent par le
/// cache de 30 jours : une fiche ne change pas de password.
///
/// # Errors
///
/// Rend une erreur sur une panne réseau, une réponse illisible ou incomplète.
pub async fn fiches(client: &ClientHttp, noms: &[String]) -> Result<HashMap<String, Fiche>> {
    let mut trouvees = HashMap::new();
    for lot in noms.chunks(TITRES_PAR_REQUETE) {
        trouvees.extend(lire_titres(client, lot, |r| fiches_de(r, lot)).await?);
    }
    Ok(trouvees)
}

/// Les Set lists de plusieurs pages, cinquante par requête, contenu compris :
/// pour chaque titre demandé dont la page existe, son titre final
/// (redirections suivies) et ses entrées.
///
/// # Pourquoi — 2026-11-26
///
/// Les sets OCG récents que la chronologie fait proposer d'office
/// ([`chronologie`]) : douze Set lists à lire d'un coup — une requête au lieu
/// de douze, ou de vingt-quatre avec la recherche de chaque page. Une page
/// absente n'est pas rendue, et la réponse qui le dit est gardée trente jours
/// comme les autres : elle ne se redemande pas à chaque ouverture.
///
/// # Errors
///
/// Rend une erreur sur une panne réseau, une réponse illisible ou incomplète.
pub async fn set_lists(
    client: &ClientHttp,
    titres: &[String],
) -> Result<HashMap<String, (String, Vec<EntreeSetList>)>> {
    let mut lues = HashMap::new();
    for lot in titres.chunks(TITRES_PAR_REQUETE) {
        lues.extend(lire_titres(client, lot, |r| set_lists_de(r, lot)).await?);
    }
    Ok(lues)
}

/// Le nom de fichier d'une adresse d'image Yugipedia, **décodé** :
/// `…/a/ab/Dark_Magician%27s-X.png` donne `Dark_Magician's-X.png`.
///
/// ```
/// use ygo_sources::yugipedia::nom_de_fichier;
/// assert_eq!(
///     nom_de_fichier("https://ms.yugipedia.com//9/92/TheFluteofGuidingDragon-LOCR-JP-UR.png").as_deref(),
///     Some("TheFluteofGuidingDragon-LOCR-JP-UR.png")
/// );
/// assert_eq!(nom_de_fichier("https://ms.yugipedia.com//a/ab/A%27s%20B.png").as_deref(), Some("A's B.png"));
/// assert_eq!(nom_de_fichier("https://ms.yugipedia.com//"), None);
/// ```
#[must_use]
pub fn nom_de_fichier(url: &str) -> Option<String> {
    let sans_requete = url.split(['?', '#']).next()?;
    // Le chemin seul : l'hôte n'est jamais un nom de fichier.
    let sans_schema = sans_requete
        .split_once("://")
        .map_or(sans_requete, |(_, r)| r);
    let chemin = sans_schema.split_once('/').map_or("", |(_, c)| c);
    let dernier = chemin.trim_end_matches('/').rsplit('/').next()?;
    if dernier.is_empty() || dernier.contains(':') {
        return None;
    }
    let octets = dernier.as_bytes();
    let mut sortie = Vec::with_capacity(octets.len());
    let mut i = 0;
    while i < octets.len() {
        let octet = octets.get(i).copied().unwrap_or_default();
        let hexa = octets
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (octet, hexa) {
            (b'%', Some(v)) => {
                sortie.push(v);
                i += 3;
            }
            _ => {
                sortie.push(octet);
                i += 1;
            }
        }
    }
    String::from_utf8(sortie).ok()
}

/// Encodage de pourcentage, jeu de caractères non réservés de la RFC 3986.
fn encoder(valeur: &str) -> String {
    let mut sortie = String::with_capacity(valeur.len());
    for octet in valeur.bytes() {
        match octet {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                sortie.push(octet as char);
            }
            _ => sortie.push_str(&format!("%{octet:02X}")),
        }
    }
    sortie
}

/// Une erreur d'API Yugipedia, si la réponse en porte une.
///
/// L'API MediaWiki répond `200 OK` avec un objet `error` plutôt qu'un statut
/// d'erreur : sans cette vérification, une page introuvable se lirait comme
/// une Set list vide.
pub fn erreur_api(valeur: &serde_json::Value) -> Option<SourceError> {
    let erreur = valeur.get("error")?;
    let info = erreur
        .get("info")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("erreur inconnue");
    Some(SourceError::Archive(format!("API Yugipedia : {info}")))
}

#[cfg(test)]
mod tests_fichiers {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    /// Réponse réelle de forme `formatversion=2` : un fichier présent, un
    /// absent, et une normalisation (`_` → espace).
    #[test]
    fn la_reponse_dit_lesquels_existent_normalisation_comprise() {
        let reponse: ReponseFichiers = serde_json::from_value(serde_json::json!({
            "batchcomplete": true,
            "query": {
                "normalized": [{"fromencoded": false, "from": "File:Dark_Magician-LOB-EN-UR-1E.png", "to": "File:Dark Magician-LOB-EN-UR-1E.png"}],
                "pages": [
                    {"ns": 6, "title": "File:Dark Magician-LOB-EN-UR-1E.png", "pageid": 1,
                     "imageinfo": [{"url": "https://ms.yugipedia.com//a/ab/Dark_Magician-LOB-EN-UR-1E.png"}]},
                    {"ns": 6, "title": "File:TheFluteofGuidingDragon-LOCR-JP-UR.png", "missing": true}
                ]
            }
        }))
        .unwrap();
        let demandes = vec![
            "Dark_Magician-LOB-EN-UR-1E.png".to_owned(),
            "TheFluteofGuidingDragon-LOCR-JP-UR.png".to_owned(),
        ];
        let p = presents(&reponse, &demandes);
        assert!(p.contains("Dark_Magician-LOB-EN-UR-1E.png"));
        assert!(!p.contains("TheFluteofGuidingDragon-LOCR-JP-UR.png"));
        assert!(presents(&ReponseFichiers::default(), &demandes).is_empty());
        assert!(complete(&reponse, 2));
    }

    /// Une réponse sans `query` — ou avec moins de pages que de fichiers
    /// demandés — n'est pas « tout est absent ».
    #[test]
    fn une_reponse_incomplete_n_est_pas_un_absent() {
        let vide: ReponseFichiers =
            serde_json::from_value(serde_json::json!({"batchcomplete": true})).unwrap();
        assert!(!complete(&vide, 1));
        let partielle: ReponseFichiers = serde_json::from_value(serde_json::json!({
            "query": {"pages": [{"title": "File:A.png", "missing": true}]}
        }))
        .unwrap();
        assert!(complete(&partielle, 1));
        assert!(!complete(&partielle, 2));
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    /// Forme réelle d'une Set list, reprise de la page LOCR-JP.
    const WIKITEXT: &str = r#"
== Japanese ==
{{Set list|rarities=Common|region=JP|print=cardart|
LOCR-JP001; Blue-Eyes White Dragon, the White Phantom Beast; Ultra Rare, Secret Rare
LOCR-JP001; Blue-Eyes White Dragon, the White Phantom Beast; Ultra Rare, Prismatic Secret Rare, Grand Master Rare // description::(extended art)
LOCR-JP002; [[Deep-Eyes White Dragon|Deep-Eyes]]; Super Rare
LOCR-JP003; Pot of Greed
}}
"#;

    /// Normalisation, puis redirection, puis password lu dans la fiche ; une
    /// page absente ne rend rien.
    #[test]
    fn les_caracteres_invisibles_sont_retires_des_noms() {
        assert_eq!(nettoyer("Sea Archiver\u{200E}\u{200E}"), "Sea Archiver");
        assert_eq!(
            nettoyer("[[Speedroid Hexasaucer]]\u{200E}"),
            "Speedroid Hexasaucer"
        );
        assert_eq!(nettoyer("\u{FEFF}Dark\u{200B} Magician"), "Dark Magician");
        assert_eq!(
            nettoyer("Danger! Disturbance! Disorder!"),
            "Danger! Disturbance! Disorder!"
        );
    }

    #[test]
    fn chaque_nom_rend_sa_fiche_et_son_password() {
        let reponse: ReponseTitres = serde_json::from_value(serde_json::json!({
            "query": {
                "normalized": [{"from": "dark magician", "to": "Dark magician"}],
                "redirects": [{"from": "Dark magician", "to": "Dark Magician"}],
                "pages": [
                    {"pageid": 1164647, "title": "Odd-Eyes Pendulum Dragon, Four Heavenly Dragons",
                     "revisions": [{"slots": {"main": {"content":
                        "{{CardTable2\n| ja_name = 四天の龍\n| password       = 75787708\n| attribute = DARK\n}}"}}}]},
                    {"title": "Dark Magician",
                     "revisions": [{"contentformat": "text/x-wiki", "contentmodel": "wikitext",
                                    "content": "{{CardTable2\n| password              = 46986414\n}}"}]},
                    {"title": "Inexistante", "missing": true}
                ]
            }
        }))
        .unwrap();
        let demandes = [
            "Odd-Eyes Pendulum Dragon, Four Heavenly Dragons".to_owned(),
            "dark magician".to_owned(),
            "Inexistante".to_owned(),
        ];
        let f = fiches_de(&reponse, &demandes);
        let oe = f
            .get("Odd-Eyes Pendulum Dragon, Four Heavenly Dragons")
            .unwrap();
        assert_eq!(oe.password, Some(75_787_708));
        let dm = f.get("dark magician").unwrap();
        assert_eq!(
            (dm.titre.as_str(), dm.password),
            ("Dark Magician", Some(46_986_414))
        );
        assert!(!f.contains_key("Inexistante"));
    }

    /// Plusieurs Set lists d'une requête : la page qui existe rend ses
    /// entrées sous le titre demandé, une redirection est suivie, une page
    /// absente ne rend rien.
    #[test]
    fn chaque_set_list_demandee_rend_ses_entrees() {
        let reponse: ReponseTitres = serde_json::from_value(serde_json::json!({
            "query": {
                "redirects": [{"from": "Set Card Lists:Ancien nom (OCG-JP)",
                               "to": "Set Card Lists:Limit Over Collection: The Rivals (OCG-JP)"}],
                "pages": [
                    {"title": "Set Card Lists:Limit Over Collection: The Rivals (OCG-JP)",
                     "revisions": [{"content": WIKITEXT}]},
                    {"title": "Set Card Lists:Immortal Phoenix (OCG-JP)", "missing": true}
                ]
            }
        }))
        .unwrap();
        let demandes = [
            "Set Card Lists:Ancien nom (OCG-JP)".to_owned(),
            "Set Card Lists:Immortal Phoenix (OCG-JP)".to_owned(),
        ];
        let lues = set_lists_de(&reponse, &demandes);
        assert_eq!(lues.len(), 1);
        let (titre, entrees) = lues.get("Set Card Lists:Ancien nom (OCG-JP)").unwrap();
        assert_eq!(
            titre,
            "Set Card Lists:Limit Over Collection: The Rivals (OCG-JP)"
        );
        assert_eq!(entrees.len(), 4);
        assert_eq!(entrees[0].numero, "LOCR-JP001");
    }

    #[test]
    fn un_password_vide_ou_absent_ne_rend_rien() {
        assert_eq!(password_du_wikitext("| password = \n| x = 1"), None);
        assert_eq!(password_du_wikitext("| passwords = 12"), None);
        assert_eq!(password_du_wikitext("rien"), None);
        assert_eq!(password_du_wikitext("|password=00012345"), Some(12_345));
    }

    #[test]
    fn une_ligne_complete_se_decompose_en_quatre_champs() {
        let e = parse_set_list(WIKITEXT);
        assert_eq!(e.len(), 4);
        assert_eq!(e[0].numero, "LOCR-JP001");
        assert_eq!(e[0].nom, "Blue-Eyes White Dragon, the White Phantom Beast");
        assert_eq!(e[0].raretes, ["Ultra Rare", "Secret Rare"]);
        assert!(!e[0].extended_art);
        assert_eq!(e[0].note, "");
    }

    #[test]
    fn la_note_apres_double_barre_marque_l_extended_art() {
        let e = parse_set_list(WIKITEXT);
        assert!(e[1].extended_art);
        assert_eq!(e[1].note, "description::(extended art)");
        assert_eq!(
            e[1].raretes,
            ["Ultra Rare", "Prismatic Secret Rare", "Grand Master Rare"]
        );
    }

    #[test]
    fn les_liens_wiki_sont_deroules() {
        let e = parse_set_list(WIKITEXT);
        assert_eq!(e[2].nom, "Deep-Eyes");
        assert_eq!(nettoyer("[[Dark Magician]]"), "Dark Magician");
        assert_eq!(nettoyer("[[A|B]] et [[C]]"), "B et C");
        assert_eq!(nettoyer("  &amp; espaces  "), "& espaces");
    }

    #[test]
    fn une_ligne_sans_raretes_herite_de_l_en_tete() {
        // `rarities=Common` en tête de bloc ; LOCR-JP003 n'a pas de 3ᵉ champ.
        let e = parse_set_list(WIKITEXT);
        assert_eq!(e[3].numero, "LOCR-JP003");
        assert_eq!(e[3].raretes, ["Common"]);
    }

    #[test]
    fn un_champ_de_raretes_vide_herite_aussi() {
        let w = "{{Set list|rarities=Rare|\nSET-EN001; Carte;\n}}";
        assert_eq!(parse_set_list(w)[0].raretes, ["Rare"]);
    }

    #[test]
    fn sans_en_tete_ni_colonne_les_raretes_sont_vides() {
        let w = "{{Set list|\nSET-EN001; Carte;\n}}";
        assert!(parse_set_list(w)[0].raretes.is_empty());
    }

    #[test]
    fn les_modeles_imbriques_ne_coupent_pas_le_bloc() {
        // Une fermeture naïve au premier `}}` s'arrêterait dans {{Ruby}}.
        let w = "{{Set list|rarities=Common|\n\
                 SET-JP001; {{Ruby|青眼|ブルーアイズ}}; Ultra Rare\n\
                 SET-JP002; Deuxième; Rare\n}}";
        let e = parse_set_list(w);
        assert_eq!(e.len(), 2);
        assert_eq!(e[1].numero, "SET-JP002");
        // Le nettoyage ne déroule que les liens `[[…]]` : le modèle reste tel
        // quel dans le nom, comme en Python.
        assert_eq!(e[0].nom, "{{Ruby|青眼|ブルーアイズ}}");
    }

    #[test]
    fn un_modele_imbrique_ne_deborde_pas_sur_le_bloc_suivant() {
        // Le cas qui discrimine vraiment le compteur d'accolades. Sans lui, la
        // profondeur ne revient jamais à zéro : le premier bloc avale le reste
        // de la page, et les entrées du second sont comptées deux fois.
        let w = "{{Set list|rarities=Common|\n\
                 A-EN001; {{Ruby|x|y}}; Rare\n}}\n\
                 texte\n\
                 {{Set list|rarities=Common|\n\
                 B-EN001; Deux; Rare\n}}";
        assert_eq!(
            extraire_blocs(w),
            [
                "|rarities=Common|\nA-EN001; {{Ruby|x|y}}; Rare\n",
                "|rarities=Common|\nB-EN001; Deux; Rare\n"
            ]
        );
        let e = parse_set_list(w);
        assert_eq!(e.len(), 2, "deux entrées, pas trois");
        assert_eq!(e[0].numero, "A-EN001");
        assert_eq!(e[1].numero, "B-EN001");
    }

    #[test]
    fn les_champs_sont_detoures_un_a_un() {
        // `[c.strip() for c in main.split(";")]` : chaque champ, pas seulement
        // la ligne. Sans ça le numéro garde son espace de fin et ne
        // correspond plus à aucun `set_code`.
        let w = "{{Set list|rarities=Common|\n\
                 A-EN001 ; Nom de carte ; Ultra Rare , Secret Rare \n}}";
        let e = parse_set_list(w);
        assert_eq!(e[0].numero, "A-EN001");
        assert_eq!(e[0].nom, "Nom de carte");
        assert_eq!(e[0].raretes, ["Ultra Rare", "Secret Rare"]);
    }

    #[test]
    fn plusieurs_blocs_sont_concatenes() {
        let w = "{{Set list|rarities=Common|\nA-EN001; Un; Rare\n}}\n\
                 texte intercalaire\n\
                 {{Set list|rarities=Common|\nA-FR001; Un; Rare\n}}";
        let e = parse_set_list(w);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0].numero, "A-EN001");
        assert_eq!(e[1].numero, "A-FR001");
    }

    #[test]
    fn la_balise_est_reconnue_quelle_que_soit_la_casse() {
        let w = "{{set LIST|rarities=Common|\nA-EN001; Un; Rare\n}}";
        assert_eq!(parse_set_list(w).len(), 1);
    }

    #[test]
    fn le_wikitext_sans_bloc_ne_donne_rien() {
        assert!(parse_set_list("== Rien ici ==\ndu texte").is_empty());
        assert!(parse_set_list("").is_empty());
        assert!(extraire_blocs("== Rien ici ==").is_empty());
        // Balise ouverte que rien ne referme : le Python rend UN bloc vide,
        // pas zéro bloc. Vérifié contre lui.
        assert_eq!(extraire_blocs("{{Set list"), [""]);
        assert!(parse_set_list("{{Set list").is_empty());
    }

    #[test]
    fn les_lignes_de_parametres_ne_sont_pas_des_cartes() {
        // Sans point-virgule → paramètres, pas une carte.
        let w = "{{Set list|\n|rarities=Common|region=JP\nA-EN001; Un; Rare\n}}";
        let e = parse_set_list(w);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].numero, "A-EN001");
    }

    #[test]
    fn le_wikitext_japonais_ne_decale_pas_le_decoupage() {
        let w = "{{Set list|rarities=Common|\n\
                 LOCR-JP001; 青眼の白龍; Ultra Rare\n}}";
        let e = parse_set_list(w);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].nom, "青眼の白龍");
    }

    #[test]
    fn l_url_encode_les_espaces_et_les_deux_points() {
        let url = url_api(&[("pssearch", "Set Card Lists:Limit Over")]);
        assert!(url.starts_with("https://yugipedia.com/api.php?format=json&formatversion=2"));
        assert!(url.contains("pssearch=Set%20Card%20Lists%3ALimit%20Over"));
    }

    #[test]
    fn une_erreur_d_api_arrive_avec_un_statut_200() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"error":{"code":"missingtitle","info":"La page n'existe pas"}}"#,
        )
        .unwrap();
        let e = erreur_api(&v).unwrap();
        assert!(e.to_string().contains("La page n'existe pas"));
        assert!(erreur_api(&serde_json::json!({"parse": {}})).is_none());
    }
}
