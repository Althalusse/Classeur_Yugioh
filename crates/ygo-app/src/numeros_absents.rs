// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Les numéros que la Set list Yugipedia connaît et que le classeur ignore.
//!
//! # Pourquoi — 2026-10-10
//!
//! `LOCH-JP013` manquait au classeur, et à `cardinfo.db` avant lui. La carte,
//! elle, y est — *Odd-Eyes Pendulum Dragon of the Four Heavenly Dragons*,
//! statistiques, noms, images —, mais **sans aucun tirage**. La Set Card List
//! de Yugipedia l'écrit « *Odd-Eyes Pendulum Dragon, Four Heavenly Dragons* »,
//! un ancien nom devenu redirection, et YGOJSON, faute de rapprocher les deux,
//! a perdu le tirage. Vérifié dans son archive : le set `LOCH` y va de 001 à
//! 080 sans 013, en japonais comme en chinois.
//!
//! La passe artworks ne pouvait pas le rattraper : elle ajoute des raretés à
//! un numéro **existant**, en recopiant une ligne sœur, et ne crée jamais un
//! numéro absent — elle n'aurait ni statistiques ni nom à écrire.
//!
//! Ce module, si : la carte est dans la base, il suffit de la retrouver.
//!
//! # La règle
//!
//! Pour chaque numéro de la Set list absent du classeur :
//!
//! 1. la carte est cherchée par son **nom anglais exact** dans `cardinfo.db` ;
//! 2. à défaut, Yugipedia donne la fiche de ce nom — redirections suivies —
//!    et son **password** ; la carte est cherchée sous le titre de la fiche,
//!    puis par password, qui ne change jamais — une requête pour cinquante
//!    noms. C'est le password qui retrouve `LOCH-JP013` : la fiche s'appelle
//!    aujourd'hui comme la Set list, la base garde l'autre nom ;
//! 3. une carte et une seule : une ligne par rareté listée, Overframe compris,
//!    avec les statistiques, les noms (le français seulement s'il existe — on
//!    n'invente jamais) et l'illustration de la base ;
//! 4. sinon, **rien n'est créé** : le numéro est rendu comme introuvable.
//!
//! Les lignes naissent non possédées. La passe artworks qui suit leur pose
//! ensuite les images Yugipedia de leurs tirages, comme aux autres.
//!
//! # Un classeur entier — 2026-11-26
//!
//! [`remplir`] applique la même règle à un classeur **vide** : chaque numéro
//! de la Set list y est absent, chacun est ajouté. C'est ainsi que se bâtit un
//! set OCG que ni la base ni YGOPRODeck ne connaissent
//! (cf. [`crate::sets_yugipedia`]) : rééditions retrouvées dans la base,
//! cartes nouvelles faites de leur fiche Yugipedia.
//!
//! # Les numéros déduits — 2026-11-27
//!
//! Un numéro que la Set list n'écrit pas mais que sa place donne
//! (`YAC1-JP071`…`JP100`, les Manga-Style,
//! [`ygo_sources::yugipedia::structure::deduire_numeros`]) entre au classeur
//! comme les autres, **marqué** ([`crate::numeros_deduits`]). Avant de
//! chercher les absents, chaque marque est confrontée à la Set list du jour :
//! un numéro que Yugipedia a publié perd sa marque, ou change pour le vrai.
//!
//! # Une page que tout le monde peut modifier — 2026-12-22
//!
//! L'audit a fait passer un classeur d'une ligne à 1 502 avec une page
//! vandalisée : de vraies cartes, sous des numéros inventés. Trois garde-fous :
//!
//! - un numéro doit avoir la **forme** de ceux du set (`fin_de_numero`) ;
//! - un set ne compte pas plus de [`NUMEROS_MAX`] numéros, et une passe que
//!   personne n'a demandée n'ajoute pas à un classeur plus de cartes qu'il n'en
//!   a déjà ([`ajout_plausible`]) : elle le dit et laisse le choix. La passe
//!   artworks, qui crée les tirages manquants d'après la même page, suit la même
//!   règle en lignes ([`lignes_plausibles`]) ;
//! - les classeurs sont copiés avant ([`crate::sauvegardes`]), par ceux qui
//!   lancent la passe sur tous.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension};
use ygo_core::paths::Paths;
use ygo_core::rarity::Priorites;
use ygo_sources::yugipedia::{EntreeSetList, Fiche};

use crate::creation::LigneClasseur;
use crate::error::Result;

/// Numéros qu'un set peut compter. Le plus gros de la base, MP25, en a 450.
pub const NUMEROS_MAX: usize = 1000;

/// Lignes qu'un classeur peut compter. Le plus gros de la collection réelle,
/// `RA04`, en a 986.
pub const LIGNES_MAX: usize = 5000;

/// Ajout en dessous duquel une passe automatique ne se pose pas de question :
/// un set entier de booster, tout juste publié.
pub const AJOUT_SANS_DEMANDER: usize = 150;

/// Raretés retenues pour un numéro. Le plus relevé est 7 (`RA05`).
const TIRAGES_MAX: usize = 40;

/// Ce que la complétion a le droit de faire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Rien écrire : dire ce qu'elle ferait.
    Simulation,
    /// Écrire, sauf un ajout démesuré : la passe tourne toute seule, personne
    /// n'est là pour répondre.
    Prudent,
    /// Écrire tout ce que la page liste : l'utilisateur l'a demandé.
    Demande,
}

impl Mode {
    /// La passe écrit-elle ?
    #[must_use]
    pub fn ecrit(self) -> bool {
        self != Self::Simulation
    }
}

/// Ajouter `absents` numéros à un classeur qui en a `presents` : est-ce
/// croyable, ou la page est-elle à regarder d'abord ? — fonction **pure**.
///
/// ```
/// use ygo_app::numeros_absents::{ajout_plausible, Mode};
/// // Un booster publié depuis : 95 numéros sur 100 manquaient.
/// assert!(ajout_plausible(95, 5, Mode::Prudent));
/// // L'essai de l'audit : 1 501 numéros pour un classeur d'une ligne.
/// assert!(!ajout_plausible(1501, 1, Mode::Demande));
/// // Beaucoup, mais possible : seulement si l'utilisateur le demande.
/// assert!(!ajout_plausible(400, 50, Mode::Prudent));
/// assert!(ajout_plausible(400, 50, Mode::Demande));
/// ```
#[must_use]
pub fn ajout_plausible(absents: usize, presents: usize, mode: Mode) -> bool {
    raisonnable(absents, presents, NUMEROS_MAX, mode)
}

/// La même question pour des **lignes** : les tirages que la passe artworks veut
/// créer dans un classeur qui a déjà `presentes` lignes.
///
/// ```
/// use ygo_app::numeros_absents::{lignes_plausibles, Mode};
/// assert!(lignes_plausibles(300, 400, Mode::Prudent));
/// assert!(!lignes_plausibles(4000, 100, Mode::Prudent));
/// assert!(!lignes_plausibles(18_000, 450, Mode::Demande));
/// ```
#[must_use]
pub fn lignes_plausibles(ajoutees: usize, presentes: usize, mode: Mode) -> bool {
    raisonnable(ajoutees, presentes, LIGNES_MAX, mode)
}

/// Pas plus de `maximum` en tout, et, sans demande, pas plus que l'existant.
fn raisonnable(ajoutes: usize, presents: usize, maximum: usize, mode: Mode) -> bool {
    ajoutes.saturating_add(presents) <= maximum
        && (mode != Mode::Prudent || ajoutes <= AJOUT_SANS_DEMANDER.max(presents))
}

/// Ce qui suit le préfixe a-t-il la forme d'une fin de numéro ?
///
/// Relevé sur les 325 416 tirages de la base : quatre signes au plus après la
/// région, trois chiffres au plus (`JP001`, `ENJ01`, `KRTKN1`, `DE10K`,
/// `JP0??`).
fn fin_de_numero(reste: &str) -> bool {
    (1..=6).contains(&reste.len())
        && reste.bytes().filter(u8::is_ascii_digit).count() <= 3
        && reste
            .bytes()
            .all(|o| o.is_ascii_alphanumeric() || o == b'?')
}

/// Un numéro absent du classeur, tel que la Set list le décrit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Absent {
    /// Numéro de collection, `LOCH-JP013`.
    pub numero: String,
    /// Le nom écrit dans la Set list — pas forcément celui de la fiche.
    pub nom: String,
    /// `(rareté, extended_art)`, dans l'ordre de la page, sans doublon.
    pub tirages: Vec<(String, i64)>,
}

/// Un numéro ajouté au classeur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ajout {
    /// Numéro de collection.
    pub numero: String,
    /// Nom anglais officiel, tel que la base le connaît.
    pub nom: String,
    /// Le nom écrit dans la Set list.
    pub nom_set_list: String,
    /// Comment la carte a été retrouvée.
    pub via: Rapprochement,
    /// Lignes créées — une par rareté.
    pub lignes: usize,
}

/// Comment la carte d'un numéro absent a été retrouvée dans la base.
///
/// Du plus direct au plus indirect : c'est ce qu'il faut relire en premier
/// si un ajout paraît douteux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rapprochement {
    /// Le nom de la Set list est celui de la base.
    Nom,
    /// Le titre de la fiche Yugipedia — redirection suivie — est celui de la
    /// base.
    Fiche,
    /// Seul le password de la fiche correspond.
    Password,
    /// La base ne connaît pas la carte : la ligne est faite de sa **fiche
    /// Yugipedia** — nom, nom français, type, attribut, niveau, ATK/DEF
    /// (2026-10-15 : les cartes sorties après le gel de YGOJSON).
    HorsBase,
}

impl Rapprochement {
    /// Le libellé court.
    #[must_use]
    pub fn libelle(self) -> &'static str {
        match self {
            Self::Nom => "nom",
            Self::Fiche => "fiche",
            Self::Password => "password",
            Self::HorsBase => "fiche (hors base)",
        }
    }
}

/// Ce que la complétion a trouvé — et, si elle écrit, fait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bilan {
    /// Numéros de la Set list absents du classeur.
    pub absents: usize,
    /// Ceux dont la carte a été retrouvée.
    pub ajouts: Vec<Ajout>,
    /// `(numéro, nom de la Set list)` dont la carte reste introuvable.
    pub introuvables: Vec<(String, String)>,
    /// Lignes en cadre normal qui ont reçu l'image Yugipedia de leur tirage
    /// (numéros ajoutés, maintenant ou lors d'un passage précédent).
    pub images: usize,
    /// Lignes dont les cases vides (nom français, statistiques) ont été
    /// remplies d'après leur fiche Yugipedia (cf. [`completer_ligne`]).
    pub enrichies: usize,
    /// Tirages imprimés en plusieurs illustrations qui attendent une passe
    /// artworks : lignes manquantes, ou illustrations non posées
    /// ([`crate::artworks::illustrations_a_reprendre`], 2026-10-16).
    pub illustrations_a_reprendre: usize,
    /// Numéros ajoutés dont la Set list ne donne le numéro que par sa place
    /// — marqués ([`crate::numeros_deduits`], 2026-11-27).
    pub deduits: usize,
    /// Numéros déduits que Yugipedia écrit désormais : la marque est levée.
    pub confirmes: usize,
    /// Numéros déduits qui ont changé pour celui que Yugipedia donne.
    pub renumerotes: usize,
    /// Marques reposées ou retirées sans changer de numéro.
    pub marques: usize,
    /// Numéros que la Set list propose et qui n'ont **pas** été ajoutés, parce
    /// qu'ils sont trop nombreux pour être sûrs ([`ajout_plausible`]).
    pub suspendus: usize,
}

impl Bilan {
    /// Lignes créées (ou à créer), tous numéros confondus.
    #[must_use]
    pub fn lignes(&self) -> usize {
        self.ajouts.iter().map(|a| a.lignes).sum()
    }
}

/// Ce que la complétion d'un classeur a produit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// La Set list a été lue.
    Fait(Bilan),
    /// Le classeur est vide, ou sans nom de set.
    ClasseurVide,
    /// Aucune page « Set Card Lists » ne correspond au set.
    PageIntrouvable,
}

/// Le préfixe de numéro d'un classeur : set et région, `LOCH-JP`, `LDK2-EN`.
///
/// La lettre de sous-jeu (`LDK2-ENJ01`) n'en fait pas partie : les quatre
/// sous-decks appartiennent au même classeur.
///
/// ```
/// use ygo_app::numeros_absents::prefixe_numero;
/// assert_eq!(prefixe_numero("LOCH-JP001"), "LOCH-JP");
/// assert_eq!(prefixe_numero("ldk2-enj01"), "LDK2-EN");
/// assert_eq!(prefixe_numero("SDWD-EN013"), "SDWD-EN");
/// ```
#[must_use]
pub fn prefixe_numero(set_code: &str) -> String {
    let code = set_code.trim().to_uppercase();
    match code.split_once('-') {
        Some((set, reste)) => {
            let region: String = reste
                .chars()
                .take_while(char::is_ascii_alphabetic)
                .take(2)
                .collect();
            format!("{set}-{region}")
        }
        None => code,
    }
}

/// Les numéros de la Set list absents du classeur — fonction **pure**.
///
/// Seuls comptent les numéros du préfixe du classeur : une page qui mêlerait
/// plusieurs régions ne doit pas faire entrer des codes étrangers. Et ceux qui
/// en ont la forme (`fin_de_numero`).
#[must_use]
pub fn absents(
    entrees: &[EntreeSetList],
    presents: &HashSet<String>,
    prefixe: &str,
) -> Vec<Absent> {
    let mut par_numero: BTreeMap<String, Absent> = BTreeMap::new();
    for e in entrees {
        let numero = e.numero.trim().to_uppercase();
        let du_set = numero.strip_prefix(prefixe).is_some_and(fin_de_numero);
        if !du_set || presents.contains(&numero) {
            continue;
        }
        let absent = par_numero.entry(numero.clone()).or_insert_with(|| Absent {
            numero,
            nom: e.nom.trim().to_owned(),
            tirages: Vec::new(),
        });
        let ext = i64::from(e.extended_art);
        for rarete in &e.raretes {
            let rarete = rarete.trim();
            if rarete.is_empty() {
                continue;
            }
            let tirage = (rarete.to_owned(), ext);
            if absent.tirages.len() < TIRAGES_MAX && !absent.tirages.contains(&tirage) {
                absent.tirages.push(tirage);
            }
        }
    }
    par_numero
        .into_values()
        .filter(|a| !a.tirages.is_empty() && !a.nom.is_empty())
        .collect()
}

/// La carte de ce nom anglais, si la base en a **une et une seule**.
fn carte_par_nom(cardinfo: &Connection, nom: &str) -> Result<Option<String>> {
    let mut requete = cardinfo.prepare(
        "SELECT DISTINCT card_uuid FROM card_texts \
         WHERE language = 'en' AND name = ?1 COLLATE NOCASE LIMIT 2",
    )?;
    let uuids: Vec<String> = requete
        .query_map([nom.trim()], |l| l.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(match uuids.as_slice() {
        [un] => Some(un.clone()),
        _ => None,
    })
}

/// La carte de ce password — l'identifiant YGOPRODeck —, si la base en a
/// **une et une seule**.
///
/// C'est le dernier recours, et le plus sûr : le nom d'une carte change
/// (traduction officielle, renommage de fiche), son password jamais.
fn carte_par_password(cardinfo: &Connection, password: i64) -> Result<Option<String>> {
    let mut requete =
        cardinfo.prepare("SELECT DISTINCT uuid FROM cards WHERE ygoprodeck_id = ?1 LIMIT 2")?;
    let uuids: Vec<String> = requete
        .query_map([password], |l| l.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(match uuids.as_slice() {
        [un] => Some(un.clone()),
        _ => None,
    })
}

/// Les lignes d'un numéro absent, pour la carte retrouvée.
fn lignes_de(
    cardinfo: &Connection,
    card_uuid: &str,
    absent: &Absent,
    set_name: &str,
    raretes: &Priorites,
) -> Result<Option<(String, Vec<LigneClasseur>)>> {
    let carte = cardinfo
        .query_row(
            "SELECT c.card_type, c.atk, c.def, c.level, c.attribute, c.race, \
                    (SELECT name FROM card_texts WHERE card_uuid = c.uuid AND language = 'en'), \
                    (SELECT name FROM card_texts WHERE card_uuid = c.uuid AND language = 'fr') \
               FROM cards c WHERE c.uuid = ?1",
            [card_uuid],
            |l| {
                Ok((
                    l.get::<_, Option<String>>(0)?.unwrap_or_default(),
                    l.get::<_, Option<i64>>(1)?,
                    l.get::<_, Option<i64>>(2)?,
                    l.get::<_, Option<i64>>(3)?,
                    l.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    l.get::<_, Option<String>>(5)?.unwrap_or_default(),
                    l.get::<_, Option<String>>(6)?.unwrap_or_default(),
                    l.get::<_, Option<String>>(7)?.unwrap_or_default(),
                ))
            },
        )
        .optional()?;
    let Some((card_type, atk, def_val, level, attribute, race, nom_en, nom_fr)) = carte else {
        return Ok(None);
    };
    // L'illustration YGOPRODeck d'abord : elle a un identifiant, donc une
    // place dans `img/small`, et une image que tout le reste sait servir.
    let image = cardinfo
        .query_row(
            "SELECT uuid, ygoprodeck_image_id, COALESCE(card_url,''), COALESCE(art_url,'') \
               FROM card_images WHERE card_uuid = ?1 \
              ORDER BY (ygoprodeck_image_id IS NULL), ygoprodeck_image_id LIMIT 1",
            [card_uuid],
            |l| {
                Ok((
                    l.get::<_, String>(0)?,
                    l.get::<_, Option<i64>>(1)?,
                    l.get::<_, String>(2)?,
                    l.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?;
    let (image_uuid, image_id, image_url, image_small) = image.unwrap_or_default();

    let lignes = absent
        .tirages
        .iter()
        .map(|(rarete, ext)| LigneClasseur {
            card_uuid: card_uuid.to_owned(),
            card_image_uuid: image_uuid.clone(),
            card_image_id: image_id,
            name: nom_en.clone(),
            name_fr: nom_fr.clone(),
            set_code: absent.numero.clone(),
            rarity: rarete_de_ligne(rarete, &absent.numero, raretes),
            rarity_code: String::new(),
            set_name: set_name.to_owned(),
            card_image_url: image_url.clone(),
            card_image_small: image_small.clone(),
            sort_order: 0,
            card_type: card_type.clone(),
            atk,
            def_val,
            level,
            attribute: Some(attribute.clone()),
            race: race.clone(),
            extended_art: *ext,
        })
        .collect();
    Ok(Some((nom_en, lignes)))
}

/// Les lignes d'un numéro dont la base ignore la carte, faites de sa fiche
/// Yugipedia — fonction **pure**.
///
/// Sans `card_uuid` (la base n'a rien à lier) ni image : la ligne naît comme
/// un numéro « orphelin », et reçoit le fichier Yugipedia de son tirage par
/// le même chemin (`images_normales`, puis le repli de la passe artworks).
/// `None` si la fiche ne décrit pas la carte — rien n'est alors inventé.
#[must_use]
pub fn lignes_depuis_fiche(
    fiche: &Fiche,
    absent: &Absent,
    set_name: &str,
    raretes: &Priorites,
) -> Option<Vec<LigneClasseur>> {
    let carte = fiche.carte.as_ref()?;
    Some(
        absent
            .tirages
            .iter()
            .map(|(rarete, ext)| LigneClasseur {
                card_uuid: String::new(),
                card_image_uuid: String::new(),
                card_image_id: None,
                name: fiche.titre.clone(),
                name_fr: carte.nom_fr.clone().unwrap_or_default(),
                set_code: absent.numero.clone(),
                rarity: rarete_de_ligne(rarete, &absent.numero, raretes),
                rarity_code: String::new(),
                set_name: set_name.to_owned(),
                card_image_url: String::new(),
                card_image_small: String::new(),
                sort_order: 0,
                card_type: carte.type_carte.clone(),
                atk: carte.atk,
                def_val: carte.def,
                level: carte.niveau,
                attribute: Some(carte.attribut.clone().unwrap_or_default()),
                race: carte.race.clone().unwrap_or_default(),
                extended_art: *ext,
            })
            .collect(),
    )
}

/// La rareté d'une ligne ajoutée : la forme des Options, comme à la
/// création, au nom de la région du numéro (`Holographic Rare` sur un numéro
/// japonais, 2026-10-26) ; un libellé inconnu reste tel quel — jamais
/// rapproché au plus proche.
fn rarete_de_ligne(rarete: &str, numero: &str, raretes: &Priorites) -> String {
    let libelle = ygo_core::rarity::canon::canoniser(rarete, raretes)
        .map_or_else(|| rarete.to_owned(), |c| c.libelle);
    ygo_core::rarity::region::nom_pour_le_numero(&libelle, numero).map_or(libelle, str::to_owned)
}

/// La table `cards` a-t-elle cette colonne ?
fn colonne_existe(conn: &Connection, colonne: &str) -> Result<bool> {
    Ok(conn
        .prepare("SELECT 1 FROM pragma_table_info('cards') WHERE name = ?1")?
        .query_row([colonne], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Écrit les lignes et renumérote le classeur, en une transaction.
///
/// # Errors
///
/// Rend une erreur si la transaction échoue — rien n'est alors écrit.
pub fn ecrire_lignes(conn: &mut Connection, lignes: &[LigneClasseur]) -> Result<usize> {
    let avec_ext = colonne_existe(conn, "extended_art")?;
    let tx = conn.transaction()?;
    {
        let (colonne, valeur) = if avec_ext {
            (", extended_art", ", ?19")
        } else {
            ("", "")
        };
        let mut stmt = tx.prepare(&format!(
            "INSERT INTO cards
                (card_uuid, card_image_uuid, card_image_id, set_code, rarity,
                 rarity_code, set_name, name, name_fr, card_image_url,
                 card_image_small, sort_order, card_type, atk, def_val, level,
                 attribute, race, possessed, quantite{colonne})
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                     ?14, ?15, ?16, ?17, ?18, 0, 0{valeur})"
        ))?;
        // Numéro par numéro : chacun se fait sa place avant d'être écrit.
        let mut par_numero: BTreeMap<&str, Vec<&LigneClasseur>> = BTreeMap::new();
        for l in lignes {
            par_numero.entry(l.set_code.as_str()).or_default().push(l);
        }
        for (numero, groupe) in par_numero {
            let rang = faire_place(&tx, numero)?;
            for l in groupe {
                let mut valeurs: Vec<&dyn rusqlite::ToSql> = vec![
                    &l.card_uuid,
                    &l.card_image_uuid,
                    &l.card_image_id,
                    &l.set_code,
                    &l.rarity,
                    &l.rarity_code,
                    &l.set_name,
                    &l.name,
                    &l.name_fr,
                    &l.card_image_url,
                    &l.card_image_small,
                    &rang,
                    &l.card_type,
                    &l.atk,
                    &l.def_val,
                    &l.level,
                    &l.attribute,
                    &l.race,
                ];
                if avec_ext {
                    valeurs.push(&l.extended_art);
                }
                stmt.execute(valeurs.as_slice())?;
            }
        }
    }
    tx.commit()?;
    Ok(lignes.len())
}

/// Libère un rang pour un numéro, entre ses voisins, et le rend.
///
/// Le rang est celui du **premier numéro qui le suit** ; tout ce qui est à ce
/// rang ou après recule d'un cran. Les lignes déjà là gardent ainsi leur
/// ordre exact — ex æquo compris, que la passe artworks laisse derrière elle :
/// renuméroter tout le classeur aurait déplacé des cartes sous les yeux de
/// l'utilisateur. Sans numéro suivant, le rang est le dernier plus un.
///
/// La règle est écrite une fois, dans
/// [`crate::numeros_deduits::faire_place_sauf`] : un numéro déduit qui change
/// prend sa place exactement comme un numéro ajouté.
fn faire_place(conn: &Connection, numero: &str) -> Result<i64> {
    crate::numeros_deduits::faire_place_sauf(conn, numero, &HashSet::new())
}

/// Les noms de la Set list que la base ne connaît pas tels quels — ceux qu'il
/// faudra demander à Yugipedia.
///
/// # Errors
///
/// Rend une erreur si `cardinfo.db` est illisible.
pub fn noms_a_resoudre(cardinfo: &Connection, manquants: &[Absent]) -> Result<Vec<String>> {
    let mut noms: Vec<String> = Vec::new();
    for a in manquants {
        if carte_par_nom(cardinfo, &a.nom)?.is_none() && !noms.contains(&a.nom) {
            noms.push(a.nom.clone());
        }
    }
    Ok(noms)
}

/// Décide, numéro par numéro, ce qui sera créé — sans réseau ni écriture.
///
/// `fiches` associe un nom de Set list à sa fiche Yugipedia — titre et
/// password (cf. [`ygo_sources::yugipedia::fiches`]). Un nom trouvé
/// tel quel dans la base n'a pas besoin d'y figurer.
///
/// # Errors
///
/// Rend une erreur si `cardinfo.db` est illisible.
pub fn decider(
    cardinfo: &Connection,
    manquants: &[Absent],
    fiches: &HashMap<String, Fiche>,
    set_name: &str,
    raretes: &Priorites,
) -> Result<(Bilan, Vec<LigneClasseur>)> {
    let mut bilan = Bilan {
        absents: manquants.len(),
        ..Bilan::default()
    };
    let mut lignes_a_ecrire = Vec::new();
    for a in manquants {
        let trouvee = match carte_par_nom(cardinfo, &a.nom)? {
            Some(u) => Some((u, Rapprochement::Nom)),
            None => match fiches.get(&a.nom) {
                Some(fiche) => match carte_par_nom(cardinfo, &fiche.titre)? {
                    Some(u) => Some((u, Rapprochement::Fiche)),
                    None => match fiche.password {
                        Some(p) => {
                            carte_par_password(cardinfo, p)?.map(|u| (u, Rapprochement::Password))
                        }
                        None => None,
                    },
                },
                None => None,
            },
        };
        let construit = match trouvee {
            Some((u, via)) => lignes_de(cardinfo, &u, a, set_name, raretes)?
                .map(|(nom, lignes)| (nom, lignes, via)),
            // Le repli : la carte n'est pas dans la base, sa fiche la décrit.
            None => fiches.get(&a.nom).and_then(|f| {
                lignes_depuis_fiche(f, a, set_name, raretes)
                    .map(|lignes| (f.titre.clone(), lignes, Rapprochement::HorsBase))
            }),
        };
        match construit {
            Some((nom, lignes, via)) => {
                bilan.ajouts.push(Ajout {
                    numero: a.numero.clone(),
                    nom,
                    nom_set_list: a.nom.clone(),
                    via,
                    lignes: lignes.len(),
                });
                lignes_a_ecrire.extend(lignes);
            }
            None => bilan.introuvables.push((a.numero.clone(), a.nom.clone())),
        }
    }
    Ok((bilan, lignes_a_ecrire))
}

/// Les numéros du classeur, en majuscules.
fn numeros_presents(conn: &Connection) -> Result<HashSet<String>> {
    let numeros: Vec<String> = conn
        .prepare("SELECT DISTINCT UPPER(TRIM(set_code)) FROM cards WHERE set_code IS NOT NULL")?
        .query_map([], |l| l.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(numeros.into_iter().collect())
}

/// Cherche — et ajoute, selon le `mode` — les numéros absents d'un classeur.
///
/// Réseau : la page et la Set list (en cache trente jours, la passe artworks
/// les a souvent lues juste avant), plus une requête pour cinquante noms à
/// résoudre, seulement si un nom n'est pas trouvé tel quel dans la base.
///
/// # Errors
///
/// Rend une erreur si une base est illisible, si l'écriture échoue, ou si
/// Yugipedia ne répond pas.
pub async fn completer(
    paths: &Paths,
    client: &ygo_sources::ClientHttp,
    code: &str,
    raretes: &Priorites,
    mode: Mode,
) -> Result<Issue> {
    // Lecture du classeur, connexion refermée avant le réseau.
    let (inventaire, set_name, presents, marques) = {
        let conn = ygo_db::connexion::ouvrir_directe(paths.classeur_db(code))?;
        let (inventaire, set_name) = crate::artworks::lire_inventaire(&conn)?;
        (
            inventaire,
            set_name,
            numeros_presents(&conn)?,
            crate::numeros_deduits::lire(&conn)?,
        )
    };
    let (Some(premiere), false) = (inventaire.first(), set_name.is_empty()) else {
        return Ok(Issue::ClasseurVide);
    };
    let cible = Cible {
        code,
        set_name: &set_name,
        code_reference: &premiere.set_code,
    };
    let classeur = Classeur {
        inventaire: &inventaire,
        presents: &presents,
        marques: &marques,
    };
    completer_depuis(paths, client, &cible, &classeur, raretes, mode).await
}

/// Remplit un classeur **vide** d'après la Set list de son set : chaque
/// numéro y est absent, chacun est ajouté — la création d'un set que la base
/// n'a pas (cf. [`crate::sets_yugipedia`], 2026-11-26).
///
/// `code` est celui du classeur, `YAC1-JP` : il donne la région de la page
/// et le préfixe des numéros retenus. `set_name` est le nom du set tel que
/// Yugipedia l'écrit ; c'est lui que portent les lignes.
///
/// # Errors
///
/// Comme [`completer`].
pub async fn remplir(
    paths: &Paths,
    client: &ygo_sources::ClientHttp,
    code: &str,
    set_name: &str,
    raretes: &Priorites,
) -> Result<Issue> {
    let cible = Cible {
        code,
        set_name,
        code_reference: code,
    };
    let (presents, marques) = (HashSet::new(), BTreeMap::new());
    let classeur = Classeur {
        inventaire: &[],
        presents: &presents,
        marques: &marques,
    };
    completer_depuis(paths, client, &cible, &classeur, raretes, Mode::Demande).await
}

/// Le classeur que [`completer_depuis`] complète.
struct Cible<'a> {
    /// Code du classeur — son dossier.
    code: &'a str,
    /// Nom du set, tel que Yugipedia l'écrit.
    set_name: &'a str,
    /// Un numéro du classeur, ou son code : la région et le préfixe des
    /// numéros s'y lisent.
    code_reference: &'a str,
}

/// Ce que le classeur contient au moment de la complétion.
struct Classeur<'a> {
    /// Ses lignes.
    inventaire: &'a [crate::artworks::LigneInventaire],
    /// Ses numéros, en majuscules.
    presents: &'a HashSet<String>,
    /// Ses numéros déduits ([`crate::numeros_deduits::lire`]).
    marques: &'a BTreeMap<String, String>,
}

/// Le cœur de [`completer`] et de [`remplir`] : la Set list lue, les numéros
/// absents décidés, écrits si le `mode` le permet, puis complétés et illustrés.
async fn completer_depuis(
    paths: &Paths,
    client: &ygo_sources::ClientHttp,
    cible: &Cible<'_>,
    classeur: &Classeur<'_>,
    raretes: &Priorites,
    mode: Mode,
) -> Result<Issue> {
    use crate::numeros_deduits;
    use ygo_sources::yugipedia::{self, artwork};

    let Cible {
        code,
        set_name,
        code_reference,
    } = *cible;
    let langue = artwork::langue_set_code(code_reference);

    let Some(entrees) = lire_set_list_du_set(client, set_name, &langue, code).await? else {
        return Ok(Issue::PageIntrouvable);
    };
    let prefixe = prefixe_numero(code_reference);
    let cardinfo = ygo_db::connexion::ouvrir_lecture_seule(paths.cardinfo_db())?;

    // Les numéros déduits d'abord (2026-11-27) : un numéro que Yugipedia a
    // publié ou déplacé change avant qu'on cherche les absents — le vrai
    // numéro n'est alors plus absent, et l'ancien est libre.
    let plan = numeros_deduits::planifier(
        classeur.marques,
        &entrees,
        &prefixe,
        &numeros_deduits::numeros_du_classeur(classeur.inventaire, &cardinfo)?,
    );
    let correspondance = plan.correspondance();
    let presents: HashSet<String> = classeur
        .presents
        .iter()
        .map(|n| correspondance.get(n).unwrap_or(n).clone())
        .collect();
    let inventaire: Vec<crate::artworks::LigneInventaire> = classeur
        .inventaire
        .iter()
        .map(|l| {
            let mut l = l.clone();
            if let Some(nouveau) = correspondance.get(&l.set_code) {
                l.set_code.clone_from(nouveau);
            }
            l
        })
        .collect();
    for r in &plan.renumerotes {
        tracing::info!(classeur = %code, avant = %r.ancien, apres = %r.nouveau, carte = %r.nom,
            deduit = r.deduit, "numéro déduit corrigé d'après la Set list");
    }
    for numero in &plan.confirmes {
        tracing::info!(classeur = %code, numero = %numero, "numéro déduit confirmé par Yugipedia");
    }
    for (avant, apres) in &plan.refuses {
        tracing::warn!(classeur = %code, avant = %avant, apres = %apres,
            "numéro déduit non corrigé : le numéro visé est déjà au classeur");
    }

    let mut manquants = absents(&entrees, &presents, &prefixe);
    let mut suspendus = 0;
    if !ajout_plausible(manquants.len(), presents.len(), mode) {
        suspendus = manquants.len();
        tracing::warn!(classeur = %code, numeros = suspendus, presents = presents.len(),
            "Yugipedia propose trop de numéros pour ce classeur — aucun n'est ajouté");
        manquants.clear();
    }
    let mut bilan = Bilan {
        absents: manquants.len(),
        suspendus,
        // Lu sur l'inventaire d'avant l'écriture : les numéros ajoutés ici
        // n'en font pas partie, la passe qui suit leur ajout s'en occupe.
        illustrations_a_reprendre: crate::artworks::illustrations_a_reprendre(
            &inventaire,
            &entrees,
            raretes,
        ),
        confirmes: plan.confirmes.len(),
        renumerotes: plan.renumerotes.len(),
        marques: plan.remarques.len() + plan.orphelines.len(),
        ..Bilan::default()
    };
    if bilan.illustrations_a_reprendre > 0 {
        tracing::info!(classeur = %code, tirages = bilan.illustrations_a_reprendre,
            "illustrations multiples à reprendre : lignes manquantes ou non illustrées");
    }

    // Seuls les noms introuvables tels quels coûtent une requête.
    let a_resoudre = noms_a_resoudre(&cardinfo, &manquants)?;
    let fiches = if a_resoudre.is_empty() {
        HashMap::new()
    } else {
        yugipedia::fiches(client, &a_resoudre).await?
    };
    let (decide, a_ecrire) = decider(&cardinfo, &manquants, &fiches, set_name, raretes)?;
    bilan.ajouts = decide.ajouts;
    bilan.introuvables = decide.introuvables;
    for a in &bilan.ajouts {
        tracing::info!(classeur = %code, numero = %a.numero, carte = %a.nom, lignes = a.lignes,
            via = a.via.libelle(), "numéro absent retrouvé");
    }
    for (numero, nom) in &bilan.introuvables {
        tracing::warn!(classeur = %code, numero = %numero, nom = %nom,
            "numéro absent : ni dans la base, ni décrit par une fiche Yugipedia — rien n'est créé");
    }

    // Les numéros ajoutés que seule leur place donne : marqués.
    let deduits = numeros_deduits::de_la_set_list(&entrees, &prefixe);
    let a_marquer: BTreeMap<String, String> = bilan
        .ajouts
        .iter()
        .filter_map(|a| {
            deduits
                .get(&a.numero)
                .map(|nom| (a.numero.clone(), nom.clone()))
        })
        .collect();
    bilan.deduits = a_marquer.len();

    if !mode.ecrit() {
        return Ok(Issue::Fait(bilan));
    }
    let conn = {
        let mut conn = ygo_db::connexion::ouvrir_directe(paths.classeur_db(code))?;
        numeros_deduits::appliquer(&mut conn, &plan)?;
        if !a_ecrire.is_empty() {
            ecrire_lignes(&mut conn, &a_ecrire)?;
        }
        numeros_deduits::marquer(&conn, &a_marquer)?;
        if !a_marquer.is_empty() {
            tracing::info!(classeur = %code, numeros = a_marquer.len(),
                "numéros déduits de leur place dans la Set list — marqués « * »");
        }
        conn
    };

    // Les cartes que la base ne connaît que d'avant leur sortie : leurs cases
    // vides se remplissent d'après la fiche. Un échec réseau ne coûte que
    // l'enrichissement.
    match enrichir(&conn, &cardinfo, client, &entrees).await {
        Ok(n) => {
            bilan.enrichies = n;
            if n > 0 {
                tracing::info!(classeur = %code, lignes = n,
                    "cartes d'avant-sortie complétées d'après leur fiche Yugipedia");
            }
        }
        Err(e) => tracing::warn!(classeur = %code, erreur = %e,
            "cartes d'avant-sortie non complétées"),
    }

    // L'image de chaque tirage en cadre normal, pour les numéros que la base
    // ne connaît pas — ceux ajoutés maintenant, et ceux d'un passage
    // précédent. Yugipedia en a une, sous le nom de la fiche ; les tirages en
    // variante, eux, sont servis par la passe artworks qui suit.
    let orphelines = hors_deduits(
        lignes_orphelines(&conn, &cardinfo)?,
        &deduits,
        &numeros_deduits::lire(&conn)?,
    );
    if orphelines.is_empty() {
        return Ok(Issue::Fait(bilan));
    }
    let noms = noms_par_numero(&entrees);
    let mut a_chercher: Vec<String> = orphelines
        .iter()
        .filter_map(|(numero, _)| noms.get(numero).cloned())
        .collect();
    a_chercher.sort();
    a_chercher.dedup();
    match artwork::fichiers_pour_set(client, code_reference, &a_chercher, &langue).await {
        Ok(index) => {
            let poses = images_normales(&orphelines, &noms, &index);
            bilan.images = poser_images(&conn, &poses)?;
            if bilan.images > 0 {
                tracing::info!(classeur = %code, lignes = bilan.images,
                    "images de tirage posées sur les numéros absents de la base");
            }
        }
        Err(e) => tracing::warn!(classeur = %code, erreur = %e,
            "images des numéros absents de la base non cherchées — l'illustration de la base reste"),
    }
    Ok(Issue::Fait(bilan))
}

/// La Set list d'un set, dans la langue de ses numéros : sa page, et les
/// paquets bonus vendus sous le même préfixe — `None` si aucune page ne
/// correspond. Gardée trente jours en cache, comme toute réponse Yugipedia.
///
/// # Errors
///
/// Si Yugipedia ne répond pas pour la page principale. Une page de paquet
/// bonus en échec ne prive pas le classeur de la principale.
pub(crate) async fn lire_set_list_du_set(
    client: &ygo_sources::ClientHttp,
    set_name: &str,
    langue: &str,
    code: &str,
) -> Result<Option<Vec<EntreeSetList>>> {
    use ygo_sources::yugipedia::{self, structure};

    let titres = yugipedia::resoudre_pages(client, set_name, None).await?;
    let Some(titre) = structure::choisir_page_du_set(&titres, set_name, langue) else {
        return Ok(None);
    };
    let (mut entrees, _) = yugipedia::lire_set_list(client, titre).await?;
    // Le paquet bonus vendu avec le booster, sous le même préfixe et sur sa
    // propre page (`CORI-JPS10` Melffy Mommy, 2026-10-15). Une page en échec
    // ne prive pas le classeur de la principale.
    for page in structure::pages_complementaires(&titres, set_name, titre) {
        match yugipedia::lire_set_list(client, &page).await {
            Ok((bonus, _)) => entrees.extend(bonus),
            Err(e) => tracing::warn!(classeur = %code, page = %page, erreur = %e,
                "paquet bonus non lu"),
        }
    }
    Ok(Some(entrees))
}

/// Juge les raretés d'un classeur que personne n'atteste
/// ([`crate::raretes::non_attestees`]) — et, si `ecrire`, retire celles qui
/// ne sont pas possédées et consigne le tout dans ses écarts.
///
/// Ne lit la Set list que si une ligne porte un libellé que le référentiel
/// ignore : un classeur sain ne coûte aucune requête. Rend `None` quand
/// Yugipedia n'a pas de page pour le set — on ne juge pas sans elle.
///
/// # Errors
///
/// Si une base ne se lit pas, si l'écriture échoue, ou si Yugipedia ne
/// répond pas.
pub async fn attester_raretes(
    paths: &Paths,
    client: &ygo_sources::ClientHttp,
    code: &str,
    raretes: &Priorites,
    ecrire: bool,
) -> Result<Option<crate::raretes::NonAttestees>> {
    use crate::raretes::{self as r, NonAttestees};

    let chemin = paths.classeur_db(code);
    let (lignes, set_name, code_reference) = {
        let conn = ygo_db::connexion::ouvrir_directe(&chemin)?;
        let lignes = r::lignes_a_juger(&conn)?;
        let (inventaire, set_name) = crate::artworks::lire_inventaire(&conn)?;
        (
            lignes,
            set_name,
            inventaire.first().map(|l| l.set_code.clone()),
        )
    };
    let a_juger = r::numeros_a_juger(&lignes, raretes);
    if a_juger.is_empty() {
        if ecrire {
            // Rien à juger — mais une ligne signalée lors d'un passage
            // précédent a pu disparaître : le bandeau suit.
            r::retirer_non_attestees(&chemin, &NonAttestees::default(), raretes)?;
        }
        return Ok(Some(NonAttestees::default()));
    }
    let (Some(code_reference), false) = (code_reference, set_name.is_empty()) else {
        return Ok(None);
    };
    let langue = ygo_sources::yugipedia::artwork::langue_set_code(&code_reference);
    let Some(entrees) = lire_set_list_du_set(client, &set_name, &langue, code).await? else {
        return Ok(None);
    };
    let mut set_list: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for e in &entrees {
        let numero = e.numero.trim().to_uppercase();
        if a_juger.contains(&numero) {
            set_list
                .entry(numero)
                .or_default()
                .extend(e.raretes.iter().cloned());
        }
    }
    let base = {
        let cardinfo = ygo_db::connexion::ouvrir_lecture_seule(paths.cardinfo_db())?;
        r::raretes_en_base(&cardinfo, &a_juger)?
    };
    let verdict = r::non_attestees(&lignes, &set_list, &base, raretes);
    for (_, f) in &verdict.a_retirer {
        tracing::warn!(classeur = %code, carte = %f.set_code, libelle = %f.rarete,
            raretes = %f.jumelles.join(", "),
            "rareté que ni Yugipedia ni la base ne connaissent — écartée");
    }
    for f in &verdict.gardees {
        tracing::warn!(classeur = %code, carte = %f.set_code, libelle = %f.rarete,
            "rareté que ni Yugipedia ni la base ne connaissent — gardée car possédée");
    }
    if ecrire {
        r::retirer_non_attestees(&chemin, &verdict, raretes)?;
    }
    Ok(Some(verdict))
}

/// L'image Yugipedia de chaque ligne ajoutée en cadre normal — fonction
/// **pure**.
///
/// `lignes` : `(numéro, rareté)` des lignes en cadre normal à servir. Rend
/// `(numéro, rareté, url)`. Seul un fichier **sans suffixe de variante**, de
/// la bonne rareté, et **unique**, est retenu : deux candidats, on ne choisit
/// pas ; aucun, la ligne garde l'illustration de la base.
#[must_use]
pub fn images_normales(
    lignes: &[(String, String)],
    noms_set_list: &HashMap<String, String>,
    index: &ygo_sources::yugipedia::artwork::IndexFichiers,
) -> Vec<(String, String, String)> {
    use ygo_sources::yugipedia::artwork::{abbr_rarete, cle_comparaison};
    let mut poses = Vec::new();
    for (numero, rarete) in lignes {
        let Some(nom) = noms_set_list.get(numero) else {
            continue;
        };
        let cle = (
            cle_comparaison(nom),
            abbr_rarete(rarete).to_ascii_uppercase(),
        );
        let mut urls: Vec<&str> = index
            .get(&cle)
            .map(|v| {
                v.iter()
                    .filter(|c| c.infos.variante.is_empty())
                    .map(|c| c.card_url.as_str())
                    .collect()
            })
            .unwrap_or_default();
        urls.sort_unstable();
        urls.dedup();
        if let [url] = urls.as_slice() {
            let pose = (numero.clone(), rarete.clone(), (*url).to_owned());
            if !poses.contains(&pose) {
                poses.push(pose);
            }
        }
    }
    poses
}

/// Le nom que la Set list donne à chaque numéro, numéro en majuscules.
fn noms_par_numero(entrees: &[EntreeSetList]) -> HashMap<String, String> {
    let mut noms = HashMap::new();
    for e in entrees {
        let nom = e.nom.trim();
        if !nom.is_empty() {
            noms.entry(e.numero.trim().to_uppercase())
                .or_insert_with(|| nom.to_owned());
        }
    }
    noms
}

/// Ce qu'une ligne de classeur dit de sa carte, et que la fiche peut
/// compléter. **Aucune** colonne d'image n'en fait partie.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DonneesCarte {
    /// Nom français.
    pub name_fr: String,
    /// `monster`, `spell`, `trap`.
    pub card_type: String,
    /// Attribut.
    pub attribute: String,
    /// Type de monstre, ou propriété.
    pub race: String,
    /// Niveau, rang, valeur Lien.
    pub level: Option<i64>,
    /// Attaque.
    pub atk: Option<i64>,
    /// Défense.
    pub def_val: Option<i64>,
}

/// Remplit les cases **vides** d'une ligne d'après sa fiche — fonction
/// **pure**. Une case déjà remplie n'est jamais remplacée. `None` quand rien
/// ne change.
///
/// ```
/// use ygo_app::numeros_absents::{completer_ligne, DonneesCarte};
/// use ygo_sources::yugipedia::CarteFiche;
/// let avant = DonneesCarte { card_type: "monster".into(), ..DonneesCarte::default() };
/// let fiche = CarteFiche {
///     nom_fr: Some("Emi Blitzclique".into()), type_carte: "monster".into(),
///     attribut: Some("LIGHT".into()), race: Some("Thunder".into()),
///     niveau: Some(4), atk: Some(1500), def: Some(1200),
/// };
/// let apres = completer_ligne(&avant, &fiche).unwrap();
/// assert_eq!((apres.level, apres.atk, apres.attribute.as_str()), (Some(4), Some(1500), "LIGHT"));
/// assert_eq!(completer_ligne(&apres, &fiche), None, "rejouer ne change rien");
/// ```
#[must_use]
pub fn completer_ligne(
    avant: &DonneesCarte,
    fiche: &ygo_sources::yugipedia::CarteFiche,
) -> Option<DonneesCarte> {
    let texte = |actuel: &str, propose: Option<&String>| -> String {
        if actuel.trim().is_empty() {
            propose.cloned().unwrap_or_default()
        } else {
            actuel.to_owned()
        }
    };
    let type_fiche = Some(fiche.type_carte.clone()).filter(|t| !t.is_empty());
    let apres = DonneesCarte {
        name_fr: texte(&avant.name_fr, fiche.nom_fr.as_ref()),
        card_type: texte(&avant.card_type, type_fiche.as_ref()),
        attribute: texte(&avant.attribute, fiche.attribut.as_ref()),
        race: texte(&avant.race, fiche.race.as_ref()),
        level: avant.level.or(fiche.niveau),
        atk: avant.atk.or(fiche.atk),
        def_val: avant.def_val.or(fiche.def),
    };
    (apres != *avant).then_some(apres)
}

/// Les lignes dont la carte n'est connue de la base que **d'avant sa
/// sortie** — sans password —, complétées d'après leur fiche Yugipedia.
///
/// # Pourquoi — 2026-10-15
///
/// YGOJSON, gelé au 2026-04-07, connaît une partie des cartes de `CORI-JP`
/// d'après leurs annonces : sans password, sans statistiques, sans nom
/// français. Leurs fiches Yugipedia disent tout cela aujourd'hui.
///
/// Seules les cases **vides** sont remplies ([`completer_ligne`]) : ni le nom
/// anglais, ni l'image, ni la possession ne bougent. La fiche est cherchée
/// sous le nom de la Set list pour ce numéro — c'est le nom officiel du
/// tirage —, à défaut sous celui de la ligne. Les fiches passent par le cache
/// de 30 jours : rejouer ne coûte rien.
async fn enrichir(
    conn: &Connection,
    cardinfo: &Connection,
    client: &ygo_sources::ClientHttp,
    entrees: &[EntreeSetList],
) -> Result<usize> {
    struct Ligne {
        rowid: i64,
        numero: String,
        nom: String,
        donnees: DonneesCarte,
    }
    let lignes: Vec<Ligne> = {
        let mut requete = conn.prepare(
            "SELECT rowid, UPPER(COALESCE(set_code,'')), COALESCE(name,''), COALESCE(card_uuid,''), \
                    COALESCE(name_fr,''), COALESCE(card_type,''), COALESCE(attribute,''), \
                    COALESCE(race,''), level, atk, def_val \
               FROM cards WHERE COALESCE(card_uuid,'') <> ''",
        )?;
        let mut sans_password =
            cardinfo.prepare("SELECT 1 FROM cards WHERE uuid = ?1 AND ygoprodeck_id IS NULL")?;
        let toutes = requete
            .query_map([], |l| {
                Ok((
                    l.get::<_, String>(3)?,
                    Ligne {
                        rowid: l.get(0)?,
                        numero: l.get(1)?,
                        nom: l.get(2)?,
                        donnees: DonneesCarte {
                            name_fr: l.get(4)?,
                            card_type: l.get(5)?,
                            attribute: l.get(6)?,
                            race: l.get(7)?,
                            level: l.get(8)?,
                            atk: l.get(9)?,
                            def_val: l.get(10)?,
                        },
                    },
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut retenues = Vec::new();
        for (uuid, ligne) in toutes {
            if sans_password.exists([&uuid])? {
                retenues.push(ligne);
            }
        }
        retenues
    };
    if lignes.is_empty() {
        return Ok(0);
    }
    let noms_officiels = noms_par_numero(entrees);
    let nom_de = |l: &Ligne| {
        noms_officiels
            .get(&l.numero)
            .cloned()
            .unwrap_or_else(|| l.nom.clone())
    };
    let mut a_chercher: Vec<String> = lignes.iter().map(nom_de).collect();
    a_chercher.sort();
    a_chercher.dedup();
    let fiches = ygo_sources::yugipedia::fiches(client, &a_chercher).await?;

    let mut enrichies = 0;
    for l in &lignes {
        let Some(carte) = fiches.get(&nom_de(l)).and_then(|f| f.carte.as_ref()) else {
            continue;
        };
        let Some(d) = completer_ligne(&l.donnees, carte) else {
            continue;
        };
        enrichies += conn.execute(
            "UPDATE cards SET name_fr = ?1, card_type = ?2, attribute = ?3, race = ?4, \
                    level = ?5, atk = ?6, def_val = ?7 WHERE rowid = ?8",
            rusqlite::params![
                d.name_fr,
                d.card_type,
                d.attribute,
                d.race,
                d.level,
                d.atk,
                d.def_val,
                l.rowid
            ],
        )?;
    }
    Ok(enrichies)
}

/// Les lignes en cadre normal dont le numéro n'a **aucun** tirage dans
/// `cardinfo.db`, et qui n'ont pas encore d'image Yugipedia — `(numéro,
/// rareté)`, sans doublon.
///
/// Ce sont les numéros que ce module a ajoutés : la base ne leur connaît pas
/// d'image de tirage, `images_tirage` n'a donc rien pu leur poser.
fn lignes_orphelines(
    classeur: &Connection,
    cardinfo: &Connection,
) -> Result<Vec<(String, String)>> {
    let ext = if colonne_existe(classeur, "extended_art")? {
        "AND COALESCE(extended_art,0) = 0"
    } else {
        ""
    };
    let lignes: Vec<(String, String)> = classeur
        .prepare(&format!(
            "SELECT DISTINCT UPPER(TRIM(set_code)), rarity FROM cards \
              WHERE set_code IS NOT NULL AND rarity IS NOT NULL {ext} \
                AND COALESCE(card_image_url,'') NOT LIKE '%yugipedia.com%'"
        ))?
        .query_map([], |l| Ok((l.get(0)?, l.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut connu = cardinfo.prepare("SELECT 1 FROM set_prints WHERE set_code = ?1 LIMIT 1")?;
    let mut orphelines = Vec::new();
    for (numero, rarete) in lignes {
        if !connu.exists([&numero])? {
            orphelines.push((numero, rarete));
        }
    }
    Ok(orphelines)
}

/// Les tirages orphelins, sans ceux d'un numéro déduit — fonction **pure**.
///
/// # Pourquoi — 2026-11-27
///
/// Un numéro déduit (`YAC1-JP071`…, les Manga-Style) a **deux** images par
/// rareté, Monochrome et Couleur, sans suffixe de variante. La liste des
/// fichiers du set, faite par une recherche plein texte, n'en rendait parfois
/// qu'une : [`images_normales`] la prenait pour « l'image du tirage » et
/// [`poser_images`] la posait sous l'identité de la base — la ligne passait
/// alors pour l'illustration d'origine, devant ses sœurs au tri (« l'ordre des
/// raretés n'est pas respecté »). La galerie sert seule ces versions
/// ([`crate::galerie`]) ; écartés ici, ils ne coûtent plus non plus la
/// recherche des fichiers du set, que le cache ne garde pas.
fn hors_deduits(
    orphelines: Vec<(String, String)>,
    deduits: &BTreeMap<String, String>,
    marques: &BTreeMap<String, String>,
) -> Vec<(String, String)> {
    orphelines
        .into_iter()
        .filter(|(numero, _)| !deduits.contains_key(numero) && !marques.contains_key(numero))
        .collect()
}

/// Écrit les images décidées par [`images_normales`], sur les seules lignes
/// en cadre normal du numéro et de la rareté.
fn poser_images(conn: &Connection, poses: &[(String, String, String)]) -> Result<usize> {
    let ext = if colonne_existe(conn, "extended_art")? {
        "AND COALESCE(extended_art,0) = 0"
    } else {
        ""
    };
    let mut maj = conn.prepare(&format!(
        "UPDATE cards SET card_image_url = ?3 \
          WHERE set_code = ?1 AND rarity = ?2 {ext} \
            AND COALESCE(card_image_url,'') NOT LIKE '%yugipedia.com%'"
    ))?;
    let mut n = 0;
    for (numero, rarete, url) in poses {
        n += maj.execute((numero, rarete, url))?;
    }
    Ok(n)
}

/// Ce que la complétion de **tous** les classeurs a fait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Partout {
    /// Numéros ajoutés, tous classeurs confondus.
    pub numeros: usize,
    /// Lignes créées.
    pub lignes: usize,
    /// Numéros laissés de côté, carte introuvable dans la base.
    pub introuvables: usize,
    /// Lignes qui ont reçu leur image pendant les passes refaites : les
    /// variantes (Overframe…) et, par le repli, les lignes sans image à elles.
    pub illustrations: usize,
    /// Lignes créées par les passes refaites : les illustrations qui
    /// manquaient à un tirage imprimé en plusieurs (`LCKC-EN001`,
    /// 2026-10-16).
    pub artworks: usize,
    /// Classeurs que Yugipedia n'a pas permis de vérifier (réseau, page
    /// introuvable, passe en échec) — à reprendre plus tard.
    pub echecs: usize,
    /// Lignes rendues à leur scan d'après la galerie du set
    /// ([`crate::galerie`], 2026-10-18) — comptées aussi dans
    /// `illustrations`.
    pub galerie: usize,
    /// Lignes retirées parce que ni la Set list ni la base n'attestent leur
    /// rareté ([`attester_raretes`], 2026-10-23).
    pub raretes_ecartees: usize,
    /// Lignes qui le seraient, gardées parce que possédées : à vérifier.
    pub raretes_a_verifier: usize,
    /// Lignes renommées selon la région de leur numéro, ou retirées parce
    /// qu'elles doublaient leur jumelle régionale
    /// ([`crate::raretes::harmoniser_noms_regionaux`], 2026-10-26).
    pub noms_regionaux: usize,
    /// Numéros ajoutés au numéro déduit de leur place dans la Set list,
    /// comptés aussi dans `numeros` ([`crate::numeros_deduits`], 2026-11-27).
    pub deduits: usize,
    /// Numéros déduits que Yugipedia a confirmés.
    pub confirmes: usize,
    /// Numéros déduits corrigés d'après Yugipedia.
    pub renumerotes: usize,
    /// Classeurs modifiés — leurs images sont à télécharger.
    pub touches: Vec<String>,
    /// Classeurs auxquels Yugipedia proposait trop d'ajouts pour qu'on les
    /// fasse sans demander, et combien : des numéros ([`ajout_plausible`]) ou
    /// des tirages ([`lignes_plausibles`]).
    pub suspendus: Vec<(String, usize)>,
}

/// Complète tous les classeurs de l'installation, et refait la passe
/// artworks de ceux qui en ont besoin.
///
/// C'est ce que font le bouton « Numéros manquants » des Options, **chaque
/// mise à jour de la base** (depuis le 2026-10-10) et le premier démarrage
/// d'une nouvelle version de l'application (depuis le 2026-10-11) : un
/// classeur créé avant une correction se rattrape sans que l'utilisateur ait
/// à savoir qu'il le faut.
///
/// La passe est refaite sur un classeur quand un numéro y a été ajouté, quand
/// une image y a été posée, **ou quand une de ses lignes Overframe n'a pas
/// son image** ([`crate::artworks::variantes_sans_image`]). Ce dernier cas
/// est celui des cartes renommées par Konami après leur sortie (2026-10-11),
/// et, depuis le 2026-10-15, celui des lignes **sans image du tout** — les
/// cartes que la base connaît sans password (sets sortis après le gel de
/// YGOJSON), que le repli illustre :
/// `LOCH-JP002` s'appelle « Multiplying Kuriboh! » dans la base et
/// « Kuriboh - Multiply! » chez Yugipedia, la passe de création n'avait
/// trouvé aucun fichier, et l'Overframe affichait l'illustration normale.
///
/// Depuis le 2026-10-16, elle l'est aussi quand un tirage imprimé en
/// **plusieurs illustrations** n'a pas toutes ses lignes, ou pas toutes ses
/// images ([`crate::artworks::illustrations_a_reprendre`]) : les trois
/// Dragons Blancs alternatifs de `LCKC-EN001`, le Crush Card Virus de
/// `LCKC-EN046`, les deux Dragons alternatifs du deck de Kaiba
/// (`LDK2-ENK01`).
///
/// Depuis le 2026-10-18, chaque classeur est enfin **réaligné sur la
/// galerie** de son set ([`crate::galerie::realigner`]) : un scan posé sur le
/// mauvais numéro (`RA04-EN002` qui montrait l'`AA` d'`EN108`) retrouve le
/// sien. La galerie est gardée 30 jours ; un classeur qu'elle ne contredit
/// pas ne coûte rien de plus.
///
/// Depuis le 2026-10-23, les **raretés que personne n'atteste** y sont
/// retirées ([`attester_raretes`]) : `force-SMW` sur `RA05-EN136`, laissé par
/// YGOPRODeck, que ni la Set list ni la base ne connaissent. La Set list
/// n'est lue que pour un classeur qui porte un libellé inconnu.
///
/// Depuis le 2026-10-26, chaque ligne y prend d'abord le **nom de sa
/// région** ([`crate::raretes::harmoniser_noms_regionaux`], sans réseau) :
/// la Ghost Rare d'un classeur japonais devient Holographic Rare, et la
/// Holographic qu'une ancienne passe avait insérée à côté d'elle — la même
/// carte — disparaît.
///
/// Un classeur sain ne coûte donc que la vérification des numéros.
///
/// Un classeur en échec (Yugipedia indisponible, page introuvable) est
/// journalisé et sauté : il ne prive pas les autres.
///
/// `mode` : [`Mode::Demande`] pour le bouton des Options, [`Mode::Prudent`]
/// quand la passe suit une mise à jour ou un contrôle. L'appelant a copié les
/// classeurs avant ([`crate::sauvegardes::avant`]).
pub async fn partout(
    paths: &Paths,
    client: &ygo_sources::ClientHttp,
    raretes: &Priorites,
    mode: Mode,
) -> Partout {
    let mut bilan = Partout::default();
    for code in paths.classeurs_existants() {
        // Les noms régionaux d'abord, sans réseau : la passe, le garde-fou
        // et la galerie voient ensuite le classeur sous ses noms justes.
        let regional =
            match crate::raretes::harmoniser_noms_regionaux(&paths.classeur_db(&code), raretes) {
                Ok(plan) => {
                    if !plan.vide() {
                        tracing::info!(classeur = %code, renommees = plan.renommees.len(),
                        retirees = plan.retirees.len(),
                        "raretés nommées selon la région du numéro");
                    }
                    plan.lignes()
                }
                Err(e) => {
                    tracing::warn!(classeur = %code, erreur = %e,
                    "raretés non nommées selon la région");
                    0
                }
            };
        bilan.noms_regionaux += regional;
        let (touche, passe) =
            numeros_et_passe(paths, client, &code, raretes, mode, &mut bilan).await;
        let mut touche = touche || regional > 0;
        // Les raretés que personne n'atteste : la passe refaite les a déjà
        // jugées ; sinon c'est ici. Rien à juger, rien à lire.
        if !passe {
            match attester_raretes(paths, client, &code, raretes, true).await {
                Ok(Some(v)) => {
                    // Une ligne retirée : l'accueil et le classeur relisent.
                    touche |= !v.a_retirer.is_empty();
                    bilan.raretes_ecartees += v.a_retirer.len();
                    bilan.raretes_a_verifier += v.gardees.len();
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(classeur = %code, erreur = %e,
                    "raretés non confrontées à Yugipedia"),
            }
        }
        // La galerie après tout le reste : la passe et `images_tirage` ont
        // posé leurs images, elle en rend chaque scan à son numéro.
        let (realignes, versions) = match crate::galerie::realigner(paths, client, &code).await {
            Ok(g) => (g.posees, g.creees),
            Err(e) => {
                tracing::warn!(classeur = %code, erreur = %e, "galerie du set non lue");
                (0, 0)
            }
        };
        bilan.galerie += realignes;
        bilan.illustrations += realignes;
        bilan.artworks += versions;
        if touche || realignes > 0 || versions > 0 {
            bilan.touches.push(code);
        }
    }
    bilan
}

/// Les numéros manquants d'un classeur, puis sa passe artworks s'il en a
/// besoin — cf. [`partout`]. Rend `(le classeur a changé, la passe a été
/// refaite)`.
async fn numeros_et_passe(
    paths: &Paths,
    client: &ygo_sources::ClientHttp,
    code: &str,
    raretes: &Priorites,
    mode: Mode,
    bilan: &mut Partout,
) -> (bool, bool) {
    let issue = match completer(paths, client, code, raretes, mode).await {
        Ok(Issue::Fait(b)) => b,
        Ok(_) => return (false, false),
        Err(e) => {
            tracing::warn!(classeur = %code, erreur = %e, "numéros manquants non vérifiés");
            bilan.echecs += 1;
            return (false, false);
        }
    };
    if issue.suspendus > 0 {
        bilan.suspendus.push((code.to_owned(), issue.suspendus));
    }
    bilan.introuvables += issue.introuvables.len();
    bilan.deduits += issue.deduits;
    bilan.confirmes += issue.confirmes;
    bilan.renumerotes += issue.renumerotes;
    // Un numéro déduit confirmé ou corrigé : le classeur a changé, sans
    // demander de passe.
    let deduits_touches = issue.confirmes + issue.renumerotes + issue.marques > 0;
    // Des images posées sans numéro ajouté : un numéro d'un passage
    // précédent, dont les tirages en variante attendent la passe. Des
    // Overframe sans image : une passe qui n'avait rien trouvé. Des
    // illustrations multiples incomplètes : un classeur d'avant leur
    // prise en charge.
    let variantes = variantes_sans_image(paths, code);
    if issue.ajouts.is_empty()
        && issue.images == 0
        && variantes == 0
        && issue.illustrations_a_reprendre == 0
    {
        return (deduits_touches, false);
    }
    bilan.numeros += issue.ajouts.len();
    bilan.lignes += issue.lignes();
    let (illustrations, artworks, retirees, passe) =
        match crate::creation::completer_artworks(paths, client, code, raretes, mode).await {
            Ok(apres) => {
                if apres.bilan.suspendues > 0 {
                    bilan
                        .suspendus
                        .push((code.to_owned(), apres.bilan.suspendues));
                }
                bilan.galerie += apres.galerie;
                bilan.raretes_ecartees += apres.raretes_non_attestees;
                bilan.raretes_a_verifier += apres.raretes_a_verifier;
                (
                    apres.bilan.illustrations + apres.replis + apres.galerie,
                    apres.bilan.ajoutes,
                    apres.fantomes_retires,
                    true,
                )
            }
            Err(e) => {
                tracing::warn!(classeur = %code, erreur = %e, "passe artworks refaite");
                bilan.echecs += 1;
                (0, 0, 0, false)
            }
        };
    tracing::info!(
        classeur = %code,
        numeros = issue.ajouts.len(),
        overframe_sans_image = variantes,
        illustrations_multiples = issue.illustrations_a_reprendre,
        illustrations,
        artworks,
        "classeur réaligné sur Yugipedia"
    );
    bilan.illustrations += illustrations;
    bilan.artworks += artworks;
    (
        !issue.ajouts.is_empty()
            || issue.images > 0
            || illustrations > 0
            || artworks > 0
            || retirees > 0
            || deduits_touches,
        passe,
    )
}

/// Les lignes du classeur `code` qui attendent une passe :
/// [`crate::artworks::variantes_sans_image`] (Overframe sans leur image) et
/// [`crate::artworks::lignes_sans_image`] (aucune image à elles — le repli,
/// 2026-10-15). 0 s'il est illisible : le classeur garde alors son état.
fn variantes_sans_image(paths: &Paths, code: &str) -> usize {
    ygo_db::connexion::ouvrir_lecture_seule(paths.classeur_db(code))
        .ok()
        .map(|conn| {
            crate::artworks::variantes_sans_image(&conn).unwrap_or(0)
                + crate::artworks::lignes_sans_image(&conn).unwrap_or(0)
        })
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use super::*;

    #[test]
    fn un_numero_deduit_n_attend_pas_l_image_du_tirage() {
        let orphelines = vec![
            ("YAC1-JP070".to_owned(), "Super Rare".to_owned()),
            ("YAC1-JP071".to_owned(), "Ultra Rare".to_owned()),
            ("YAC1-JP072".to_owned(), "Secret Rare".to_owned()),
        ];
        let deduits = BTreeMap::from([("YAC1-JP071".to_owned(), "Dark Magician".to_owned())]);
        let marques =
            BTreeMap::from([("YAC1-JP072".to_owned(), "Red-Eyes Black Dragon".to_owned())]);
        assert_eq!(
            hors_deduits(orphelines, &deduits, &marques),
            vec![("YAC1-JP070".to_owned(), "Super Rare".to_owned())]
        );
    }

    fn entree(numero: &str, nom: &str, raretes: &[&str], ext: bool) -> EntreeSetList {
        EntreeSetList {
            numero: numero.to_owned(),
            nom: nom.to_owned(),
            raretes: raretes.iter().map(|r| (*r).to_owned()).collect(),
            extended_art: ext,
            note: String::new(),
            numero_deduit: false,
        }
    }

    /// Le cas réel : deux lignes de Set list pour `LOCH-JP013`, cadre normal
    /// puis Overframe ; les numéros présents et ceux d'une autre région ne
    /// sont pas rendus.
    #[test]
    fn seuls_les_numeros_absents_du_prefixe_sont_rendus() {
        let nom = "Odd-Eyes Pendulum Dragon, Four Heavenly Dragons";
        let entrees = [
            entree("LOCH-JP012", "Gagaga Girl", &["Ultra Rare"], false),
            entree("LOCH-JP013", nom, &["Ultra Rare", "Secret Rare"], false),
            entree(
                "LOCH-JP013",
                nom,
                &["Ultra Rare", "Prismatic Secret Rare", "Grand Master Rare"],
                true,
            ),
            entree("LOCH-SC013", nom, &["Ultra Rare"], false),
        ];
        let presents: HashSet<String> = ["LOCH-JP012".to_owned()].into();
        let a = absents(&entrees, &presents, "LOCH-JP");
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].numero, "LOCH-JP013");
        assert_eq!(a[0].nom, nom);
        assert_eq!(
            a[0].tirages,
            [
                ("Ultra Rare".to_owned(), 0),
                ("Secret Rare".to_owned(), 0),
                ("Ultra Rare".to_owned(), 1),
                ("Prismatic Secret Rare".to_owned(), 1),
                ("Grand Master Rare".to_owned(), 1),
            ]
        );
    }

    /// Les formes réelles passent toutes, y compris les rares ; le reste non.
    #[test]
    fn seule_une_fin_de_numero_en_est_une() {
        for juste in ["001", "J01", "KN1", "TKN1", "10K", "0??", "S10", "A001"] {
            assert!(fin_de_numero(juste), "{juste}");
        }
        for faux in [
            "",
            "0001",
            "001-2",
            " N'IMPORTE QUOI",
            "é12",
            "ABCDEFG",
            "1.2",
        ] {
            assert!(!fin_de_numero(faux), "{faux}");
        }
    }

    #[test]
    fn une_entree_sans_rarete_ou_sans_nom_ne_cree_rien() {
        let entrees = [
            entree("LOCH-JP001", "Carte", &[], false),
            entree("LOCH-JP002", "", &["Ultra Rare"], false),
        ];
        assert!(absents(&entrees, &HashSet::new(), "LOCH-JP").is_empty());
    }

    fn cardinfo() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(
            "CREATE TABLE cards (uuid TEXT, ygoprodeck_id INTEGER, card_type TEXT, atk INTEGER, \
                                 def INTEGER, level INTEGER, attribute TEXT, race TEXT);
             CREATE TABLE card_texts (card_uuid TEXT, language TEXT, name TEXT, effect TEXT);
             CREATE TABLE card_images (uuid TEXT, card_uuid TEXT, ygoprodeck_image_id INTEGER, \
                                       art_url TEXT, card_url TEXT);
             INSERT INTO cards VALUES ('oe', 75787708, 'monster', 2500, 2000, 7, 'DARK', 'Dragon');
             INSERT INTO card_texts VALUES ('oe', 'en', \
                 'Odd-Eyes Pendulum Dragon of the Four Heavenly Dragons', '');
             INSERT INTO card_texts VALUES ('oe', 'ja', '四天の龍', '');
             INSERT INTO card_images VALUES ('img-op', 'oe', NULL, '', 'https://ms.yugipedia.com/OP.png');
             INSERT INTO card_images VALUES ('img-ygo', 'oe', 75787708, \
                 'https://images.ygoprodeck.com/images/cards_cropped/75787708.jpg', \
                 'https://images.ygoprodeck.com/images/cards/75787708.jpg');",
        )
        .unwrap();
        c
    }

    fn priorites() -> Priorites {
        let tmp = tempfile::tempdir().unwrap();
        let chemin = tmp.path().join("rarity_config.json");
        std::fs::write(&chemin, r#"{"Ultra Rare": 4, "Secret Rare": 5}"#).unwrap();
        Priorites::charger(&chemin)
    }

    /// Le nom officiel est retrouvé sans tenir compte de la casse ; un nom
    /// porté par deux cartes, ou par aucune, ne désigne rien.
    #[test]
    fn la_carte_se_retrouve_par_son_nom_exact_et_unique() {
        let c = cardinfo();
        assert_eq!(
            carte_par_nom(&c, "odd-eyes pendulum dragon of the four heavenly dragons").unwrap(),
            Some("oe".to_owned())
        );
        assert_eq!(
            carte_par_nom(&c, "Odd-Eyes Pendulum Dragon, Four Heavenly Dragons").unwrap(),
            None,
            "l'ancien nom n'est pas dans la base : c'est Yugipedia qui le résout"
        );
        c.execute(
            "INSERT INTO card_texts VALUES ('autre', 'en', \
             'Odd-Eyes Pendulum Dragon of the Four Heavenly Dragons', '')",
            (),
        )
        .unwrap();
        assert_eq!(
            carte_par_nom(&c, "Odd-Eyes Pendulum Dragon of the Four Heavenly Dragons").unwrap(),
            None,
            "deux cartes du même nom : on ne choisit pas"
        );
    }

    /// Le cas réel du 2026-10-10 : la fiche Yugipedia porte le nom de la Set
    /// list, la base l'autre nom — c'est le password qui fait le pont. Sans
    /// fiche, ou sans password, rien n'est créé.
    /// Une case remplie n'est jamais remplacée par la fiche — seules les
    /// vides le sont.
    #[test]
    fn la_fiche_ne_remplace_jamais_une_case_remplie() {
        let avant = DonneesCarte {
            name_fr: "Nom maison".into(),
            card_type: "monster".into(),
            attribute: "DARK".into(),
            race: String::new(),
            level: Some(7),
            atk: None,
            def_val: Some(0),
        };
        let fiche = ygo_sources::yugipedia::CarteFiche {
            nom_fr: Some("Nom officiel".into()),
            type_carte: "spell".into(),
            attribut: Some("LIGHT".into()),
            race: Some("Fiend".into()),
            niveau: Some(4),
            atk: Some(2000),
            def: Some(2800),
        };
        let apres = completer_ligne(&avant, &fiche).unwrap();
        assert_eq!(apres.name_fr, "Nom maison");
        assert_eq!(apres.card_type, "monster");
        assert_eq!(apres.attribute, "DARK");
        assert_eq!(apres.level, Some(7));
        assert_eq!(apres.def_val, Some(0), "0 n'est pas vide");
        assert_eq!(apres.race, "Fiend", "vide : rempli");
        assert_eq!(apres.atk, Some(2000), "vide : rempli");
    }

    /// `CORI-JP015` (2026-10-15) : la base ignore « Aleister the
    /// Reminiscent », sa fiche la décrit. La ligne est faite de la fiche —
    /// nom, nom français, statistiques —, sans carte de base ni image ; une
    /// fiche qui ne décrit rien ne fabrique rien.
    #[test]
    fn une_carte_hors_base_est_faite_de_sa_fiche() {
        let c = cardinfo();
        let nom = "Aleister the Reminiscent";
        let manquants = [Absent {
            numero: "CORI-JP015".to_owned(),
            nom: nom.to_owned(),
            tirages: vec![("Ultra Rare".to_owned(), 0), ("Secret Rare".to_owned(), 0)],
        }];
        let carte = ygo_sources::yugipedia::carte_du_wikitext(
            "{{CardTable2\n| fr_name = Aleister le Réminiscent\n| attribute = DARK\n\
             | types = Spellcaster / Effect\n| level = 4\n| atk = 1800\n| def = 1000\n\
             | password = 57294268\n}}",
        );
        assert!(carte.is_some());
        let fiches = HashMap::from([(
            nom.to_owned(),
            Fiche {
                titre: nom.to_owned(),
                password: Some(57_294_268),
                carte,
            },
        )]);
        let (bilan, lignes) =
            decider(&c, &manquants, &fiches, "Chaos Origins", &priorites()).unwrap();
        assert_eq!(bilan.ajouts.len(), 1);
        assert_eq!(bilan.ajouts[0].via, Rapprochement::HorsBase);
        assert!(bilan.introuvables.is_empty());
        assert_eq!(lignes.len(), 2);
        let l = &lignes[0];
        assert_eq!(l.name, nom);
        assert_eq!(l.name_fr, "Aleister le Réminiscent");
        assert_eq!(
            (l.atk, l.def_val, l.level),
            (Some(1800), Some(1000), Some(4))
        );
        assert_eq!(l.card_type, "monster");
        assert_eq!(l.race, "Spellcaster");
        assert_eq!(l.card_uuid, "", "aucune carte de base à lier");
        assert_eq!(l.card_image_id, None, "l'image viendra du tirage Yugipedia");
        assert_eq!(l.set_name, "Chaos Origins");

        let sans_carte = HashMap::from([(
            nom.to_owned(),
            Fiche {
                titre: nom.to_owned(),
                password: None,
                carte: None,
            },
        )]);
        let (bilan, lignes) =
            decider(&c, &manquants, &sans_carte, "Chaos Origins", &priorites()).unwrap();
        assert!(lignes.is_empty());
        assert_eq!(bilan.introuvables.len(), 1, "rien n'est inventé");
    }

    /// La création d'un set que seule Yugipedia connaît (YAC1, 2026-11-26),
    /// sans réseau : un classeur né vide reçoit chaque numéro de la Set list —
    /// la réédition depuis la base, la carte nouvelle depuis sa fiche ; un nom
    /// que rien ne décrit n'est pas inventé. Les rangs partent de zéro.
    #[test]
    fn un_classeur_vide_se_remplit_de_toute_la_set_list() {
        let tmp = tempfile::tempdir().unwrap();
        let chemin = tmp.path().join("YAC1-JP").join("YAC1-JP.db");
        crate::creation::ecrire_classeur(&chemin, &[], &crate::classeur::Ecarts::default())
            .unwrap();
        let mut cl = Connection::open(&chemin).unwrap();
        assert!(numeros_presents(&cl).unwrap().is_empty());

        let entrees = [
            entree(
                "YAC1-JP001",
                "Exodia the Obliterator",
                &["Ultra Rare", "Secret Rare"],
                false,
            ),
            entree(
                "YAC1-JP026",
                "Odd-Eyes Pendulum Dragon of the Four Heavenly Dragons",
                &["Super Rare"],
                false,
            ),
            entree("YAC1-JPMB28", "Mirror Force", &["Ultra Rare"], false),
        ];
        let manquants = absents(&entrees, &HashSet::new(), &prefixe_numero("YAC1-JP"));
        assert_eq!(
            manquants.len(),
            3,
            "tous les numéros manquent à un classeur vide"
        );

        let carte = ygo_sources::yugipedia::carte_du_wikitext(
            "{{CardTable2\n| attribute = DARK\n| types = Fiend / Effect\n| level = 10\n\
             | atk = 4000\n| def = 0\n}}",
        );
        let fiches = HashMap::from([(
            "Exodia the Obliterator".to_owned(),
            Fiche {
                titre: "Exodia the Obliterator".to_owned(),
                password: None,
                carte,
            },
        )]);
        let (bilan, lignes) = decider(
            &cardinfo(),
            &manquants,
            &fiches,
            "Original Artwork Collection",
            &priorites(),
        )
        .unwrap();
        assert_eq!(bilan.ajouts.len(), 2);
        assert_eq!(
            bilan.introuvables,
            vec![("YAC1-JPMB28".to_owned(), "Mirror Force".to_owned())]
        );
        assert_eq!(ecrire_lignes(&mut cl, &lignes).unwrap(), 3);

        let ecrites: Vec<(String, String, i64, String, String)> = cl
            .prepare(
                "SELECT set_code, rarity, sort_order, set_name, card_uuid FROM cards \
                 ORDER BY sort_order, rowid",
            )
            .unwrap()
            .query_map([], |l| {
                Ok((l.get(0)?, l.get(1)?, l.get(2)?, l.get(3)?, l.get(4)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let resume: Vec<(&str, &str, i64)> = ecrites
            .iter()
            .map(|(c, r, o, _, _)| (c.as_str(), r.as_str(), *o))
            .collect();
        assert_eq!(
            resume,
            [
                ("YAC1-JP001", "Ultra Rare", 0),
                ("YAC1-JP001", "Secret Rare", 0),
                ("YAC1-JP026", "Super Rare", 1),
            ]
        );
        assert!(ecrites.iter().all(|e| e.3 == "Original Artwork Collection"));
        assert_eq!(
            ecrites[0].4, "",
            "carte nouvelle : rien à lier dans la base"
        );
        assert_eq!(ecrites[2].4, "oe", "réédition : la carte de la base");
        assert!(crate::creation::classeur_est_peuple(&chemin));
    }

    #[test]
    fn le_password_de_la_fiche_retrouve_la_carte_quand_aucun_nom_ne_colle() {
        let c = cardinfo();
        let nom = "Odd-Eyes Pendulum Dragon, Four Heavenly Dragons";
        let absent = Absent {
            numero: "LOCH-JP013".to_owned(),
            nom: nom.to_owned(),
            tirages: vec![("Ultra Rare".to_owned(), 0)],
        };
        let manquants = [absent];
        assert_eq!(noms_a_resoudre(&c, &manquants).unwrap(), [nom]);

        let fiche = |password| {
            HashMap::from([(
                nom.to_owned(),
                Fiche {
                    titre: nom.to_owned(),
                    password,
                    carte: None,
                },
            )])
        };
        let (bilan, lignes) =
            decider(&c, &manquants, &fiche(Some(75_787_708)), "S", &priorites()).unwrap();
        assert_eq!(bilan.ajouts.len(), 1);
        assert_eq!(bilan.ajouts[0].via, Rapprochement::Password);
        assert_eq!(
            bilan.ajouts[0].nom,
            "Odd-Eyes Pendulum Dragon of the Four Heavenly Dragons"
        );
        assert_eq!(lignes.len(), 1);

        let (bilan, lignes) = decider(&c, &manquants, &fiche(None), "S", &priorites()).unwrap();
        assert!(lignes.is_empty());
        assert_eq!(
            bilan.introuvables,
            [("LOCH-JP013".to_owned(), nom.to_owned())]
        );

        let (bilan, _) = decider(&c, &manquants, &HashMap::new(), "S", &priorites()).unwrap();
        assert_eq!(bilan.introuvables.len(), 1, "sans fiche, rien");
    }

    /// Une ligne par tirage, l'illustration YGOPRODeck, pas de nom français
    /// inventé, l'Overframe gardé.
    #[test]
    fn les_lignes_portent_la_carte_de_la_base_et_rien_d_invente() {
        let c = cardinfo();
        let absent = Absent {
            numero: "LOCH-JP013".to_owned(),
            nom: "Odd-Eyes Pendulum Dragon, Four Heavenly Dragons".to_owned(),
            tirages: vec![
                ("Ultra Rare".to_owned(), 0),
                ("Grand Master Rare".to_owned(), 1),
            ],
        };
        let (nom, lignes) = lignes_de(
            &c,
            "oe",
            &absent,
            "Limit Over Collection: The Heroes",
            &priorites(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(nom, "Odd-Eyes Pendulum Dragon of the Four Heavenly Dragons");
        assert_eq!(lignes.len(), 2);
        let l = &lignes[0];
        assert_eq!(l.set_code, "LOCH-JP013");
        assert_eq!(l.card_image_id, Some(75_787_708));
        assert_eq!(l.card_image_uuid, "img-ygo");
        assert_eq!(
            (l.atk, l.def_val, l.level),
            (Some(2500), Some(2000), Some(7))
        );
        assert!(
            l.name_fr.is_empty(),
            "aucun nom français connu : aucun écrit"
        );
        assert_eq!(lignes[1].extended_art, 1);
        assert_eq!(lignes[1].rarity, "Grand Master Rare");
    }

    fn candidat(
        cle: &str,
        abbr: &str,
        variante: &str,
        url: &str,
    ) -> ygo_sources::yugipedia::artwork::Candidat {
        ygo_sources::yugipedia::artwork::Candidat {
            segment: cle.to_owned(),
            cle_carte: cle.to_owned(),
            infos: ygo_sources::yugipedia::artwork::InfosFichier {
                fichier: url.to_owned(),
                langue: "JP".to_owned(),
                rarete_abbr: abbr.to_owned(),
                edition: String::new(),
                variante: variante.to_owned(),
            },
            card_url: url.to_owned(),
            image_id: -1,
            uuid: format!("yugipedia:{url}"),
        }
    }

    /// Les fichiers portent le nom de la fiche, pas celui de la base : c'est
    /// le nom de la Set list qui les retrouve. Seul un fichier nu et unique de
    /// la bonne rareté est posé.
    #[test]
    fn une_ligne_normale_recoit_le_fichier_nu_de_sa_rarete() {
        let cle = "oddeyespendulumdragonfourheavenlydragons";
        let mut index = ygo_sources::yugipedia::artwork::IndexFichiers::new();
        index.insert(
            (cle.to_owned(), "UR".to_owned()),
            vec![
                candidat(cle, "UR", "", "OE-UR.png"),
                candidat(cle, "UR", "EA", "OE-UR-EA.png"),
            ],
        );
        index.insert(
            (cle.to_owned(), "SCR".to_owned()),
            vec![
                candidat(cle, "ScR", "", "A.png"),
                candidat(cle, "ScR", "", "B.png"),
            ],
        );
        let noms = HashMap::from([(
            "LOCH-JP013".to_owned(),
            "Odd-Eyes Pendulum Dragon, Four Heavenly Dragons".to_owned(),
        )]);
        let lignes = [
            ("LOCH-JP013".to_owned(), "Ultra Rare".to_owned()),
            ("LOCH-JP013".to_owned(), "Secret Rare".to_owned()),
        ];
        let poses = images_normales(&lignes, &noms, &index);
        assert_eq!(
            poses,
            [(
                "LOCH-JP013".to_owned(),
                "Ultra Rare".to_owned(),
                "OE-UR.png".to_owned()
            )],
            "UR : le fichier nu ; ScR : deux candidats, on ne choisit pas"
        );
    }

    /// Écrites dans un vrai classeur, les lignes prennent leur place entre
    /// leurs voisines ; l'ordre du reste ne bouge pas.
    #[test]
    fn le_numero_ajoute_prend_sa_place_entre_ses_voisins() {
        let mut cl = Connection::open_in_memory().unwrap();
        cl.execute_batch(ygo_db::schema::DDL_CLASSEUR).unwrap();
        for (code, rang) in [("LOCH-JP012", 0), ("LOCH-JP014", 1)] {
            cl.execute(
                "INSERT INTO cards (set_code, rarity, name, sort_order, possessed, quantite) \
                 VALUES (?1, 'Ultra Rare', 'x', ?2, 0, 0)",
                rusqlite::params![code, rang],
            )
            .unwrap();
        }
        let c = cardinfo();
        let absent = Absent {
            numero: "LOCH-JP013".to_owned(),
            nom: "n".to_owned(),
            tirages: vec![("Ultra Rare".to_owned(), 0)],
        };
        let (_, lignes) = lignes_de(&c, "oe", &absent, "S", &priorites())
            .unwrap()
            .unwrap();
        assert_eq!(ecrire_lignes(&mut cl, &lignes).unwrap(), 1);
        let ordre: Vec<String> = cl
            .prepare("SELECT set_code FROM cards ORDER BY sort_order")
            .unwrap()
            .query_map([], |l| l.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(ordre, ["LOCH-JP012", "LOCH-JP013", "LOCH-JP014"]);
        let rangs: Vec<i64> = cl
            .prepare("SELECT sort_order FROM cards ORDER BY sort_order")
            .unwrap()
            .query_map([], |l| l.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            rangs,
            [0, 1, 2],
            "le suivant a reculé d'un cran, rien d'autre"
        );
        let possedee: i64 = cl
            .query_row(
                "SELECT possessed + quantite FROM cards WHERE set_code = 'LOCH-JP013'",
                [],
                |l| l.get(0),
            )
            .unwrap();
        assert_eq!(possedee, 0, "une ligne ajoutée naît non possédée");
    }
}
