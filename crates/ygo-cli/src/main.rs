// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! `ygo-cli` — binaire de diagnostic, sans écran.
//!
//! Sa raison d'être : **comparer le Rust au Python sans dépendre de
//! l'interface**. Tant que le lot « interface » n'existe pas, c'est ici qu'on
//! vérifie que le portage produit exactement ce que produisait la V1.0.4.
//!
//! ```text
//! ygo-cli schema <installation>              vérifie les schémas d'une installation
//! ygo-cli config <installation>              affiche les préférences lues par le Rust
//! ygo-cli creer-vide <dossier>               arborescence et bases vides conformes
//! ygo-cli init <installation> [--archive f]  construit cardinfo.db
//! ygo-cli comparer <réference> <candidate>   compare deux cardinfo.db table par table
//! ```
//!
//! `<installation>` est le dossier qui contient `bdd/`, `img/` et `logs/` —
//! typiquement `Projet Python/V1.0.3` ou `Projet Python/V1.0.4`.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, Context};
use ygo_app::accueil;
use ygo_app::anomalies;
use ygo_app::artworks;
use ygo_app::creation;
use ygo_app::doublons;
use ygo_app::images;
use ygo_app::images_tirage;
use ygo_app::init::{Etape, Options, Source};
use ygo_app::overframe;
use ygo_app::raretes;
use ygo_core::config::Config;
use ygo_core::paths::Paths;
use ygo_core::rarity::Priorites;
use ygo_core::version;
use ygo_db::connexion;
use ygo_db::migrations;
use ygo_db::schema::{self, DDL_CARDINFO, DDL_CLASSEUR};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[tokio::main]
async fn main() -> ExitCode {
    match executer().await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("erreur : {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// Retourne `Ok(false)` quand la commande a fonctionné mais que sa conclusion
/// est négative (schéma non conforme, par exemple).
async fn executer() -> anyhow::Result<bool> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (commande, reste) = match args.split_first() {
        Some((c, reste)) => (c.as_str(), reste),
        None => {
            aide();
            return Ok(false);
        }
    };
    let cible = reste.first().map(PathBuf::from);

    // Le journal, dès qu'une installation est nommée : les commandes longues
    // — `init`, `creer`, `overframe` — y laissent une trace consultable après
    // coup, et la couche console duplique sur la sortie d'erreur.
    // La mémoire des requêtes — seulement quand la cible est une installation
    // (un dossier qui a son `bdd/`) : plusieurs commandes prennent un fichier.
    if let Some(racine) = cible.as_ref().filter(|r| r.join("bdd").is_dir()) {
        ygo_sources::cache::activer(&Paths::depuis_racine(racine).cache_http());
    }

    let _journal = cible.as_ref().and_then(|racine| {
        let paths = Paths::depuis_racine(racine);
        let garde = ygo_core::log::installer(paths.logs()).ok()?;
        // L'en-tête marque le début du run : sans lui, deux exécutions
        // successives se lisent comme une seule dans le fichier.
        ygo_core::log::entete_session(env!("CARGO_PKG_VERSION"));
        tracing::info!(commande, "ygo-cli");
        Some(garde)
    });

    match commande {
        "schema" => cmd_schema(&cible.context("chemin de l'installation attendu")?),
        "config" => cmd_config(&cible.context("chemin de l'installation attendu")?),
        "creer-vide" => cmd_creer_vide(&cible.context("dossier de destination attendu")?),
        "adopter" => cmd_adopter(reste),
        "init" => cmd_init(&cible.context("chemin de l'installation attendu")?, reste).await,
        "classeur" => {
            let installation = cible.context("chemin de l'installation attendu")?;
            let code = reste.get(1).context("code du set attendu")?;
            cmd_classeur(&installation, code, reste)
        }
        "overframe" => cmd_overframe(&cible.context("chemin de cardinfo.db attendu")?, reste).await,
        "creer" => {
            let installation = cible.context("chemin de l'installation attendu")?;
            let code = reste.get(1).context("code du set attendu")?.clone();
            cmd_creer(&installation, &code, reste).await
        }
        "artworks" => {
            cmd_artworks(&cible.context("chemin du .db du classeur attendu")?, reste).await
        }
        "raretes" => cmd_raretes(&cible.context("chemin de l'installation attendu")?, reste),
        "images-tirage" => {
            cmd_images_tirage(&cible.context("chemin de l'installation attendu")?, reste)
        }
        "noms-fr" => cmd_noms_fr(&cible.context("chemin de l'installation attendu")?, reste),
        "reprise-images" => {
            cmd_reprise_images(&cible.context("chemin de l'installation attendu")?, reste).await
        }
        "numeros-absents" => {
            cmd_numeros_absents(&cible.context("chemin de l'installation attendu")?, reste).await
        }
        "simuler-numeros" => {
            cmd_simuler_numeros(&cible.context("chemin de l'installation attendu")?, reste).await
        }
        "comparer-raretes" => {
            cmd_comparer_raretes(&cible.context("chemin de l'installation attendu")?).await
        }
        "ordres-cardmarket" => {
            cmd_ordres_cardmarket(&cible.context("chemin de l'installation attendu")?)
        }
        "simuler-langue" => {
            cmd_simuler_langue(&cible.context("chemin de l'installation attendu")?, reste).await
        }
        "raretes-fantomes" => {
            cmd_raretes_fantomes(&cible.context("chemin de l'installation attendu")?, reste).await
        }
        "etats-defaut" => {
            cmd_etats_defaut(&cible.context("chemin de l'installation attendu")?, reste)
        }
        "doublons" => cmd_doublons(&cible.context("chemin de l'installation attendu")?, reste),
        "controle" => cmd_controle(&cible.context("chemin de l'installation attendu")?).await,
        "sets-hors-base" => {
            cmd_sets_hors_base(&cible.context("chemin de l'installation attendu")?).await
        }
        "sets-yugipedia" => {
            cmd_sets_yugipedia(&cible.context("chemin de l'installation attendu")?, reste).await
        }
        "anomalies" => cmd_anomalies(&cible.context("chemin de l'installation attendu")?, reste),
        "images" => cmd_images(&cible.context("chemin de l'installation attendu")?, reste).await,
        "importer" => {
            let installation = cible.context("chemin de l'installation attendu")?;
            let fichier = reste.get(1).context("fichier CSV attendu")?;
            cmd_importer(&installation, Path::new(fichier), reste).await
        }
        "exporter" => {
            let installation = cible.context("chemin de l'installation attendu")?;
            let fichier = reste.get(1).context("fichier CSV de destination attendu")?;
            cmd_exporter(&installation, Path::new(fichier), reste)
        }
        "inventaire" => cmd_inventaire(&cible.context("chemin de l'installation attendu")?, reste),
        "etat" => cmd_etat(&cible.context("chemin de l'installation attendu")?, reste),
        "stats" => cmd_stats(&cible.context("chemin de l'installation attendu")?, reste),
        "cardmarket" => {
            cmd_cardmarket(&cible.context("chemin de l'installation attendu")?, reste).await
        }
        "envies" => cmd_envies(&cible.context("chemin de l'installation attendu")?, reste),
        "comparer" => {
            let reference = cible.context("base de référence attendue")?;
            let candidate = reste
                .get(1)
                .map(PathBuf::from)
                .context("base candidate attendue")?;
            cmd_comparer(&reference, &candidate)
        }
        "--version" | "-V" => {
            println!("ygo-cli {VERSION}");
            Ok(true)
        }
        "--help" | "-h" | "aide" => {
            aide();
            Ok(true)
        }
        autre => bail!("commande inconnue : `{autre}` — voir `ygo-cli --help`"),
    }
}

fn aide() {
    println!(
        "ygo-cli {VERSION} — diagnostic du portage Yu-Gi-Oh! Collection Manager

USAGE
  ygo-cli schema <installation>    vérifie les schémas SQLite d'une installation
  ygo-cli config <installation>    affiche les préférences telles que le Rust les lit
  ygo-cli creer-vide <dossier>     crée une arborescence et des bases vides conformes
  ygo-cli adopter <source> <dest>  reprend une installation dans une racine neuve
  ygo-cli init <installation>      construit bdd/cardinfo.db
        [--archive <aggregate.zip>]   hors ligne, depuis une archive locale
        [--catalogue <cardinfo.json>] avec une réponse YGOPRODeck enregistrée
        [--sur-place]                 sans passer par un fichier temporaire
  ygo-cli classeur <installation> <CODE>
                                   construit les lignes d'un classeur depuis cardinfo.db
        [--ecrire <fichier.db>]       et écrit la base du classeur
  ygo-cli overframe <cardinfo.db>  complète les tirages Overframe depuis Yugipedia
        [--force]                     ignore la garde d'idempotence par révision
        [--simuler]                   annule tout à la fin — n'écrit rien
  ygo-cli creer <installation> <CODE>
                                   CRÉE le classeur d'un set, artworks compris
        [--sans-artworks]             s'arrête après l'écriture, sans réseau Yugipedia
  ygo-cli artworks <classeur.db>   aligne un classeur sur la Set list Yugipedia
        [--langue XX]                 force la langue de la page (défaut : le set_code)
        [--simuler]                   annule tout à la fin — n'écrit rien
        [--detail]                    dit ligne par ligne ce qui change
  ygo-cli raretes <installation>   canonise les libellés de rareté des classeurs
        [--corriger]                  écrit — sans lui, rien n'est modifié
        [--classeur CODE]             se limite à un classeur
  ygo-cli images-tirage <installation>  pose l'image Yugipedia de chaque tirage
        [--corriger]                  écrit — sans lui, rien n'est modifié
        [--classeur CODE]             se limite à un classeur
  ygo-cli noms-fr <installation>   pose les noms FR officiels de la base dans les classeurs
        [--corriger]                  écrit — sans lui, rien n'est modifié
        [--classeur CODE]             se limite à un classeur
  ygo-cli reprise-images <installation>  demande à Yugipedia quels fichiers de repli il a désormais
        [--corriger]                  écrit — sans lui, rien n'est modifié
  ygo-cli numeros-absents <installation>  ajoute les numéros que la Set list Yugipedia
                                   connaît et que la base a perdus (LOCH-JP013…)
        [--corriger]                  écrit — sans lui, rien n'est modifié
        [--classeur CODE]             se limite à un classeur
  ygo-cli comparer-raretes <installation>  chaque libellé de rareté connu (base, Options,
                                   référentiel, alias, Set lists en cache) confronté à
                                   Yugipedia (redirections suivies) ; rapport dans
                                   comparaison_raretes.md, rien n'est modifié
  ygo-cli ordres-cardmarket <installation>  la règle des versions Cardmarket (V.1, V.2…)
                                   appliquée à tout le catalogue : paires de raretés
                                   qu'elle ne tranche pas, témoins de prix, liens à
                                   vérifier ; rapport dans ordres_cardmarket.md, aucune
                                   requête
  ygo-cli simuler-langue <installation>  ESSAI À BLANC : les Set lists Yugipedia FR et
                                   EN de chaque classeur TCG (et des sets demandés),
                                   croisées numéro à numéro ; rapport dans
                                   simulation_langue.md, rien n'est modifié
        [--sets NOM1;NOM2]            sets non créés à ajouter, par nom anglais
        [--nombre N] [--graine G]     N sets TCG de la base tirés au sort en plus
  ygo-cli raretes-fantomes <installation>  les raretés que ni la Set list Yugipedia ni
                                   la base ne connaissent au numéro (force-SMW sur
                                   RA05-EN136) ; les possédées ne sont que signalées
        [--corriger]                  retire et consigne — sans lui, rien n'est modifié
        [--classeur CODE]             se limite à un classeur
  ygo-cli simuler-numeros <installation>  crée des classeurs d'essai À PART et y
                                   applique numeros-absents + la passe artworks ;
                                   rapport dans simulation_numeros.md, rien n'est
                                   touché dans vos classeurs
        [--nombre N]                  nombre de sets tirés au sort (défaut 50,
                                      moitié anglais, moitié japonais)
        [--graine N]                  autre tirage au sort
        [--codes A,B,C]               ces sets-là plutôt qu'un tirage
  ygo-cli etats-defaut <installation>  pose Mint et l'édition connue sur les possédées qui n'en ont pas
        [--corriger]                  écrit — sans lui, rien n'est modifié
        [--classeur CODE]             se limite à un classeur
  ygo-cli controle <installation>  contrôle complet — sauvegarde, puis doublons, raretés,
                                   noms FR, numéros manquants et Overframe, images de
                                   tirage, replis : le bouton des Options › Maintenance.
                                   ÉCRIT (après une copie dans backups/avant_controle_…)
  ygo-cli sets-hors-base <installation>  recalcule bdd/sets_hors_base.json : les sets
                                   sortis après le gel de YGOJSON, proposés via YGOPRODeck
  ygo-cli sets-yugipedia <installation> [code ou nom du set]  sans argument, les sets
                                   OCG retenus d'après Yugipedia ; avec le code (YAC1) ou le
                                   nom anglais d'un set OCG absent de la base et d'YGOPRODeck,
                                   cherche sa Set list OCG-JP et le retient — puis
                                   `creer <installation> CODE`
        [--chronologie]               relève d'abord les sets OCG récents de la chronologie
                                   Yugipedia (page gardée une semaine en cache)
  ygo-cli doublons <installation>  retire les lignes insérées à tort par la passe artworks
        [--corriger]                  supprime — sans lui, rien n'est modifié
        [--classeur CODE]             se limite à un classeur
  ygo-cli anomalies <installation> les artworks qu'un classeur devrait avoir et n'a pas
        [--scanner]                   relit cardinfo.db et met la table à jour
        [--corriger]                  ajoute les lignes manquantes aux classeurs
        [--classeur CODE]             se limite à un classeur
        [--detail]                    liste les anomalies une par une
  ygo-cli images <installation>    télécharge les images manquantes des classeurs
        [--telecharger]               écrit — sans lui, rien n'est téléchargé
        [--classeur CODE]             se limite à un classeur
  ygo-cli importer <installation> <fichier.csv>
                                   importe une collection au format Scanflip
        [--ecrire]                    écrit — sans lui, rien n'est modifié
        [--creer-classeurs]           crée d'abord les classeurs que le CSV
                                      nomme et que l'installation n'a pas
        [--classeur CODE]             se limite aux lignes de ce classeur
        [--detail]                    liste les lignes refusées et les fusions
  ygo-cli exporter <installation> <fichier.csv>
                                   exporte les cartes possédées au format Scanflip
                                   (sans les classeurs OCG)
        [--application]               format Application : tous les classeurs,
                                      codes tels qu'en base, illustration de
                                      chaque ligne — pour une autre installation
        [--anglais]                   codes et libellé en anglais (défaut : français)
        [--classeur CODE]             un seul classeur
  ygo-cli inventaire <installation>
                                   liste les cartes possédées, tous classeurs confondus
        [--sous-playset]              seulement celles qu'on n'a pas en trois exemplaires
        [--sans-etat]                 seulement celles dont l'état n'est pas renseigné
        [--classeur CODE] [--rarete R] [--nom TEXTE]
  ygo-cli etat <installation> <ÉTAT>
                                   renseigne l'état d'un LOT de cartes (NM, M, EX…)
        [--ecrire]                    écrit — sans lui, rien n'est modifié
        [--sans-etat]                 ne vise que celles qui n'en ont pas (le cas courant)
        [--edition 1st|unlimited|limited]  écrit aussi l'édition
        [--classeur CODE] [--rarete R] [--nom TEXTE]
  ygo-cli stats <installation>     où en est chaque classeur, et sur quelles raretés
        [--raretes]                   la décomposition cumulée de la collection
        [--classeur CODE]             se limite à un classeur
  ygo-cli cardmarket <installation>
                                   lien et prix Cardmarket de chaque ligne de classeur
                                   (fichiers publics dans bdd/cardmarket/, index refait
                                   s'ils ont changé — sans réseau par défaut)
        [--telecharger]               vérifie les fichiers (une fois par jour au plus)
        [--forcer]                    avec --telecharger : vérifie même si c'est déjà fait
                                      aujourd'hui (requête conditionnelle : 304 si inchangé)
        [--reconstruire]              refait l'index même s'il est à jour
        [--classeur CODE]             se limite à un classeur
        [--code NUMÉRO]               un numéro de la base (COTD-JP005), toutes ses
                                      raretés, sans passer par un classeur
        [--possedees]                 ne compte que les cartes possédées
        [--detail]                    une ligne par carte : lien, prix, raison
        [--valeur]                    les 30 lignes possédées qui pèsent le plus dans
                                      la valeur affichée par l'application
  ygo-cli envies <installation>    les listes d'envies Cardmarket des cartes manquantes,
                                   une par classeur, du moins cher au plus cher, à
                                   coller dans « Ajouter une decklist » (aucun réseau) ;
                                   Cardmarket s'arrête à 150 entrées par liste
        [--classeur CODE]             un classeur ; répétable — tous par défaut
        [--par-rarete]                une liste par rareté dans chaque classeur
        [--sortie DOSSIER]            écrit chaque liste dans un fichier .txt
        [--texte]                     affiche aussi le texte de chaque liste
  ygo-cli comparer <référence> <candidate>
                                   compare deux cardinfo.db table par table
  ygo-cli --version

<installation> est le dossier contenant bdd/, img/ et logs/.
Exemples :
  ygo-cli schema \"Projet Python/V1.0.3\"
  ygo-cli init ./essai --archive ./aggregate.zip
  ygo-cli classeur \"Projet Python/V1.0.3\" RA02
  ygo-cli creer ./essai RA02
  ygo-cli overframe ./essai/bdd/cardinfo.db
  ygo-cli artworks \"Projet Python/V1.0.3/bdd/classeur_creer/LOCR-JP/LOCR-JP.db\" --simuler
  ygo-cli comparer \"Projet Python/V1.0.4/bdd/cardinfo.db\" ./essai/bdd/cardinfo.db

`overframe` et `artworks` MODIFIENT la base indiquée : travaillez sur une
copie, ou passez --simuler pour voir ce que la passe changerait sans rien
écrire. `creer` ÉCRIT un nouveau classeur dans l'installation ; il ne touche
jamais un classeur déjà peuplé."
    );
}

// ─────────────────────────────────────────────────────────────────────────────
// schema
// ─────────────────────────────────────────────────────────────────────────────

/// Vérifie `cardinfo.db` et chaque classeur d'une installation contre les DDL
/// de référence.
///
/// C'est le premier test de non-régression du portage, et il s'exécute sur les
/// données réelles de l'utilisateur — en **lecture seule**.
fn cmd_schema(installation: &Path) -> anyhow::Result<bool> {
    let paths = Paths::depuis_racine(installation);
    let mut tout_va_bien = true;

    println!("Installation : {}", installation.display());
    println!();

    // cardinfo.db
    let cardinfo = paths.cardinfo_db();
    if cardinfo.is_file() {
        let divergences = schema::verifier_fichier(&cardinfo, DDL_CARDINFO)
            .with_context(|| format!("lecture de {}", cardinfo.display()))?;
        tout_va_bien &= rapporter("cardinfo.db", &divergences);
        afficher_comptages(&cardinfo)?;
    } else {
        println!("  cardinfo.db     ABSENTE");
    }
    println!();

    // Classeurs
    let classeurs = paths.classeurs_existants();
    println!("Classeurs : {}", classeurs.len());
    let mut total_cartes = 0i64;
    let mut total_possedees = 0i64;

    for code in &classeurs {
        let base = paths.classeur_db(code);
        let divergences = schema::verifier_fichier(&base, DDL_CLASSEUR)
            .with_context(|| format!("lecture de {}", base.display()))?;

        let conn = connexion::ouvrir_lecture_seule(&base)?;
        let cartes: i64 = conn.query_row("SELECT count(*) FROM cards", [], |r| r.get(0))?;
        let possedees: i64 =
            conn.query_row("SELECT count(*) FROM cards WHERE possessed = 1", [], |r| {
                r.get(0)
            })?;
        let colonnes = migrations::colonnes(&conn, "cards")?.len();
        total_cartes += cartes;
        total_possedees += possedees;

        // Un classeur n'a pas de table hors périmètre : toute divergence en
        // est une.
        let etat = if divergences.is_empty() {
            "OK  "
        } else {
            "ÉCART"
        };
        println!(
            "  {etat} {code:<10} {cartes:>5} cartes  {possedees:>4} possédées  {colonnes} colonnes"
        );
        for d in &divergences {
            println!("        → {d}");
            tout_va_bien = false;
        }
    }

    println!();
    println!("  Total : {total_cartes} cartes, {total_possedees} possédées");
    println!();
    println!(
        "{}",
        if tout_va_bien {
            "Conclusion : tous les schémas sont conformes aux DDL de référence."
        } else {
            "Conclusion : au moins un schéma diverge — voir les écarts ci-dessus."
        }
    );
    Ok(tout_va_bien)
}

/// Index appartenant à une table hors périmètre d'initialisation.
const INDEX_HORS_INIT: [&str; 1] = ["idx_cie_name_set"];

/// Un objet manquant qui n'appartient pas au schéma d'initialisation.
///
/// `anomalies`, `overframe_sync` et `card_images_externes` sont créées à la
/// demande par les fonctionnalités qui les possèdent. Une installation où la
/// détection d'anomalies ou la passe Overframe n'a jamais tourné ne les a
/// simplement pas — ce n'est pas une divergence de schéma. C'est le cas de la
/// V1.0.3, qui porte 10 tables là où la V1.0.4 en a 11.
fn est_hors_init(d: &schema::Divergence) -> bool {
    use ygo_db::init::TABLES_HORS_INIT;
    match d {
        schema::Divergence::Manquant { genre, nom } => match genre.as_str() {
            "table" => TABLES_HORS_INIT.contains(&nom.as_str()),
            "index" => INDEX_HORS_INIT.contains(&nom.as_str()),
            _ => false,
        },
        _ => false,
    }
}

fn rapporter(nom: &str, divergences: &[schema::Divergence]) -> bool {
    let (hors_init, reelles): (Vec<_>, Vec<_>) = divergences.iter().partition(|d| est_hors_init(d));

    if reelles.is_empty() {
        println!("  OK   {nom}");
    } else {
        println!("  ÉCART {nom} — {} divergence(s)", reelles.len());
        for d in &reelles {
            println!("        → {d}");
        }
    }
    if !hors_init.is_empty() {
        let noms: Vec<String> = hors_init
            .iter()
            .map(|d| match d {
                schema::Divergence::Manquant { nom, .. } => nom.clone(),
                autre => autre.to_string(),
            })
            .collect();
        println!(
            "        (absentes, hors périmètre d'initialisation : {})",
            noms.join(", ")
        );
    }
    reelles.is_empty()
}

fn afficher_comptages(cardinfo: &Path) -> anyhow::Result<()> {
    let conn = connexion::ouvrir_lecture_seule(cardinfo)?;
    let mut requete = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let tables: Vec<String> = requete
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<_, _>>()?;

    for table in tables {
        let n: i64 = conn.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |r| {
            r.get(0)
        })?;
        println!("        {table:<22} {n:>7}");
    }
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// config
// ─────────────────────────────────────────────────────────────────────────────

/// Affiche les préférences telles que le Rust les interprète.
///
/// Sert à vérifier d'un coup d'œil que les garde-fous du §3.5 se comportent
/// comme en Python sur un fichier réel — y compris le `app_config.json` de la
/// V1.0.3, qui ne contient qu'une seule clé.
fn cmd_config(installation: &Path) -> anyhow::Result<bool> {
    let paths = Paths::depuis_racine(installation);
    let cfg = Config::charger(paths.app_config());

    println!("Installation : {}", installation.display());
    println!();
    println!("app_config.json  ({})", etat_fichier(&paths.app_config()));
    println!("  langue                     {}", cfg.langue().code());
    println!("  ui_langue                  {}", cfg.ui_langue().code());
    println!("  image_source               {}", cfg.source_image().code());
    println!("  font_scale                 {}", cfg.font_scale());
    let (cols, lignes) = cfg.grille_defaut();
    println!("  grille_defaut              {cols}×{lignes}");
    let ordre: Vec<&str> = cfg.ordre_tri().iter().map(|c| c.code()).collect();
    println!("  ordre_tri_criteres         {}", ordre.join(" → "));
    println!(
        "  n_raretes_par_artwork      {}",
        cfg.n_raretes_par_artwork()
    );
    println!(
        "  completer_artworks_yugi.   {}",
        cfg.completer_artworks_yugipedia()
    );
    println!(
        "  langues_locales_actives    {:?}",
        cfg.langues_locales_actives()
    );

    println!();
    let priorites = Priorites::charger(paths.rarity_config());
    println!(
        "rarity_config.json  ({})",
        etat_fichier(&paths.rarity_config())
    );
    println!("  {} rareté(s) déclarée(s)", priorites.len());
    if priorites.is_empty() {
        // `etat_fichier` dit « absent — valeurs par défaut », ce qui est vrai
        // d'`app_config.json` et faux d'ici : une table absente n'a AUCUN
        // défaut, toutes les raretés tombent sur leur valeur d'inconnue. Le
        // fichier s'écrit à la première initialisation ou à l'ouverture des
        // Options ; `config` ne le crée pas — une commande de diagnostic
        // n'écrit rien.
        println!("  ⚠ aucune priorité : le tri par rareté ne range rien.");
        println!("     Le fichier s'écrit à l'initialisation de la base.");
    }

    println!();
    let infos = version::charger(paths.last_update());
    println!("last_update.txt  ({})", etat_fichier(&paths.last_update()));
    match version::version_locale(infos.as_deref()) {
        Some(v) => println!("  database_version           {v}"),
        None => println!("  aucune version connue"),
    }

    Ok(true)
}

fn etat_fichier(chemin: &Path) -> &'static str {
    if chemin.is_file() {
        "présent"
    } else {
        "absent — valeurs par défaut"
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// creer-vide
// ─────────────────────────────────────────────────────────────────────────────

/// Crée une arborescence complète avec une `cardinfo.db` vide mais conforme.
///
/// Utile pour partir d'une installation propre sans lancer le Python.
fn cmd_creer_vide(dossier: &Path) -> anyhow::Result<bool> {
    let paths = Paths::depuis_racine(dossier);
    paths.creer_dossiers()?;

    let bases = connexion::Bases::new();
    let cardinfo = paths.cardinfo_db();
    if cardinfo.exists() {
        bail!("{} existe déjà — refus d'écraser", cardinfo.display());
    }

    bases.avec_base(&cardinfo, |tx| {
        schema::creer_tables(tx, DDL_CARDINFO)?;
        schema::creer_index(tx, DDL_CARDINFO)?;
        Ok(())
    })?;

    let divergences = schema::verifier_fichier(&cardinfo, DDL_CARDINFO)?;
    println!("Arborescence créée sous {}", dossier.display());
    println!("  bdd/cardinfo.db  11 tables, 10 index");
    Ok(rapporter("vérification du schéma", &divergences))
}

// ─────────────────────────────────────────────────────────────────────────────
// adopter
// ─────────────────────────────────────────────────────────────────────────────

/// `adopter` — reprend une installation existante dans une racine neuve.
///
/// Annonce d'abord ce qui sera copié et combien cela pèse : sur un disque
/// presque plein, engager 300 Mo sans le dire serait discourtois. Puis copie,
/// puis rappelle ce qui reste à faire — la base, qui ne se copie pas.
fn cmd_adopter(args: &[String]) -> anyhow::Result<bool> {
    let (source, destination) = ygo_app::adoption::arguments(args)?;

    println!("Source      : {}", source.display());
    println!("Destination : {}", destination.display());
    println!();

    let mesures = ygo_app::adoption::a_reprendre(&source);
    if mesures.is_empty() {
        bail!(
            "{} ne contient rien à reprendre — est-ce bien une installation ?",
            source.display()
        );
    }
    println!("À reprendre :");
    let mut total = 0_u64;
    for (nom, octets) in &mesures {
        total += octets;
        println!("  {nom:<12} {:>6} Mo", octets / 1_048_576);
    }
    println!("  {:<12} {:>6} Mo", "total", total / 1_048_576);
    println!();
    println!("Non repris :");
    for (quoi, raison) in ygo_app::adoption::non_repris() {
        println!("  {quoi:<26} {raison}");
    }
    println!();

    let bilan = ygo_app::adoption::adopter(&source, &destination)?;

    println!("Repris :");
    println!(
        "  classeurs     {:>6}   {}",
        bilan.classeurs.len(),
        bilan.classeurs.join(", ")
    );
    if bilan.rebuts > 0 {
        println!("  corbeille     {:>6}", bilan.rebuts);
    }
    println!("  images        {:>6}", bilan.images);
    if bilan.exports > 0 {
        println!("  export        {:>6}", bilan.exports);
    }
    println!(
        "  réglages      {:>6}   {}",
        bilan.reglages.len(),
        bilan.reglages.join(", ")
    );
    println!("  copié         {:>6} Mo", bilan.mo());
    println!();
    println!("La source n'a pas été touchée.");
    println!(
        "Reste à construire la base : ygo-cli init \"{}\"",
        destination.display()
    );
    Ok(true)
}

// ─────────────────────────────────────────────────────────────────────────────
// init
// ─────────────────────────────────────────────────────────────────────────────

/// Construit `bdd/cardinfo.db`.
///
/// Sans option, tout vient du réseau. Avec `--archive`, l'initialisation est
/// **hors ligne** : c'est le mode qui permet de rejouer le pipeline sur des
/// fixtures figées, donc de comparer le résultat à celui de la V1.0.4 sans
/// dépendre d'un wiki vivant.
async fn cmd_init(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let paths = Paths::depuis_racine(installation);

    let mut options = Options::default();
    let mut i = 1;
    while i < args.len() {
        match args.get(i).map(String::as_str) {
            Some("--archive") => {
                let chemin = args.get(i + 1).context("--archive attend un chemin")?;
                options.source = Source::Locale {
                    archive: PathBuf::from(chemin),
                    catalogue: None,
                };
                i += 2;
            }
            Some("--catalogue") => {
                let chemin = args.get(i + 1).context("--catalogue attend un chemin")?;
                match &mut options.source {
                    Source::Locale { catalogue, .. } => *catalogue = Some(PathBuf::from(chemin)),
                    Source::Reseau => bail!("--catalogue suppose --archive"),
                }
                i += 2;
            }
            Some("--sur-place") => {
                options.via_fichier_temporaire = false;
                i += 1;
            }
            Some(autre) => bail!("option inconnue : {autre}"),
            None => break,
        }
    }

    println!("Installation : {}", installation.display());
    match &options.source {
        Source::Reseau => println!("Source       : réseau (GitHub + YGOPRODeck)"),
        Source::Locale { archive, catalogue } => {
            println!("Source       : hors ligne");
            println!("  archive    : {}", archive.display());
            println!(
                "  catalogue  : {}",
                catalogue.as_ref().map_or_else(
                    || "aucun (pas de statistiques)".to_owned(),
                    |c| c.display().to_string()
                )
            );
        }
    }
    println!();

    // La progression passe par un canal ; le binaire l'affiche, l'interface
    // fera autrement. Le crate métier ne sait pas laquelle des deux écoute.
    let (envoi, mut reception) = tokio::sync::mpsc::unbounded_channel();
    let affichage = tokio::spawn(async move {
        // Une ligne tous les 10 % : l'archive arrive en des centaines de blocs,
        // et un journal de cent lignes de progression n'apprend rien de plus
        // qu'un journal de dix.
        const PAS_POURCENT: u64 = 10;
        let mut dernier_palier = u64::MAX;
        while let Some(etape) = reception.recv().await {
            match etape {
                Etape::TelechargementArchive { recus, total } => {
                    if let Some(t) = total.filter(|t| *t > 0) {
                        let palier = (recus * 100 / t) / PAS_POURCENT;
                        if palier != dernier_palier {
                            dernier_palier = palier;
                            println!(
                                "  téléchargement {:>3} %  ({} / {} Mo)",
                                palier * PAS_POURCENT,
                                recus / 1_048_576,
                                t / 1_048_576
                            );
                        }
                    }
                }
                Etape::ArchiveRecue { octets } => {
                    println!("  archive           {} Mo sur disque", octets / 1_048_576);
                }
                Etape::CatalogueRecu { entrees } => {
                    println!("  catalogue         {entrees} entrées");
                }
                Etape::CatalogueIndisponible => {
                    println!("  catalogue         indisponible — pas de statistiques");
                }
                Etape::CartesParsees {
                    cartes,
                    textes,
                    images,
                } => {
                    println!("  cartes            {cartes}, {textes} textes, {images} images");
                }
                Etape::SetsParses {
                    sets,
                    locales,
                    tirages,
                } => {
                    println!("  sets              {sets}, {locales} locales, {tirages} tirages");
                }
                Etape::ArtworksResolus { ajoutes } => {
                    println!("  artworks          +{ajoutes} tirage(s) par expansion");
                }
                Etape::CartesEnrichies { enrichies } => {
                    println!("  enrichissement    {enrichies} carte(s)");
                }
                Etape::EcritureBase => println!("  écriture en base…"),
                Etape::Terminee(_) => {}
            }
        }
    });

    // Par le réseau, l'initialisation passe par `maj` : c'est elle qui écrit
    // `bdd/last_update.txt`, sans quoi la base se déclarerait périmée aussitôt
    // construite. Hors ligne, il n'y a pas de version à demander.
    let (comptages, version) = match options.source {
        Source::Reseau => {
            let client = ygo_sources::ClientHttp::new()?;
            let bilan =
                ygo_app::maj::mettre_a_jour(&paths, &client, &options, Some(&envoi)).await?;
            (bilan.comptages, bilan.version)
        }
        Source::Locale { .. } => (
            ygo_app::init::initialiser(&paths, &options, Some(&envoi)).await?,
            None,
        ),
    };
    drop(envoi);
    let _ = affichage.await;

    println!();
    println!("Base construite : {}", paths.cardinfo_db().display());
    println!("  sets                   {:>7}", comptages.sets);
    println!("  set_locales            {:>7}", comptages.locales);
    println!("  cards                  {:>7}", comptages.cartes);
    println!("  card_texts             {:>7}", comptages.textes);
    println!("  card_images            {:>7}", comptages.images);
    println!("  set_prints             {:>7}", comptages.tirages);
    println!(
        "  cards_missing_fr       {:>7}",
        comptages.sans_traduction_fr
    );
    if comptages.tirages_orphelins > 0 {
        println!(
            "  tirages écartés        {:>7}  (locale non déclarée par le set)",
            comptages.tirages_orphelins
        );
    }
    match version {
        Some(v) => println!("  version enregistrée    {v:>7}"),
        None => println!("  version                    non enregistrée"),
    }
    Ok(true)
}

// ─────────────────────────────────────────────────────────────────────────────
// comparer
// ─────────────────────────────────────────────────────────────────────────────

/// Compare deux `cardinfo.db` table par table.
///
/// C'est le test qui compte : la base produite par le Rust face à celle que la
/// V1.0.4 Python a réellement écrite. Les deux fichiers sont ouverts en
/// **lecture seule** — la base de référence ne doit courir aucun risque.
/// `raretes` — canonise les libellés de rareté des classeurs d'une installation.
///
/// Sans `--corriger`, la commande **n'écrit rien** : elle dit ce qu'elle
/// ferait. C'est la forme par défaut à dessein — une passe qui réécrit 912
/// lignes réparties sur 26 bases mérite d'être lue avant d'être lancée.
fn cmd_raretes(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let corriger = args.iter().any(|a| a == "--corriger");
    let seul = args
        .iter()
        .position(|a| a == "--classeur")
        .and_then(|i| args.get(i + 1))
        .map(|c| c.to_uppercase());

    let paths = Paths::depuis_racine(installation);
    let reference = Priorites::charger(paths.rarity_config());
    println!("Installation : {}", installation.display());
    println!(
        "Référence    : {} raretés dans rarity_config.json",
        reference.len()
    );
    if reference.is_empty() {
        println!("  ATTENTION : liste des Options vide ou illisible — seules les");
        println!("  abréviations et les alias du référentiel pourront être résolus.");
    }
    println!(
        "Mode         : {}",
        if corriger {
            "ÉCRITURE"
        } else {
            "analyse seule — rien ne sera modifié"
        }
    );
    println!();

    let classeurs = accueil::lister(&paths, (3, 3));
    let mut total_corrections = 0_usize;
    let mut total_lignes = 0_usize;
    let mut inconnues_globales: std::collections::BTreeMap<String, usize> =
        std::collections::BTreeMap::new();

    for classeur in &classeurs {
        if seul.as_deref().is_some_and(|c| c != classeur.code) {
            continue;
        }
        let db = paths.classeur_db(&classeur.code);
        if !db.is_file() {
            continue;
        }
        let mut conn = rusqlite::Connection::open(&db)?;
        let rapport = raretes::analyser(&conn, &reference)?;
        total_lignes += rapport.lues;
        for (libelle, n) in &rapport.inconnues {
            *inconnues_globales.entry(libelle.clone()).or_insert(0) += n;
        }
        if rapport.vide() && rapport.inconnues.is_empty() {
            continue;
        }

        println!("{} — {} ligne(s)", classeur.code, rapport.lues);
        for ((avant, apres), n) in rapport.par_cible() {
            println!("  {n:5}  {avant}  →  {apres}");
        }
        for (libelle, n) in &rapport.inconnues {
            println!("  {n:5}  {libelle}  →  (non reconnu, laissé tel quel)");
        }
        total_corrections += rapport.corrections.len();

        if corriger && !rapport.vide() {
            let ecrites = raretes::appliquer(&mut conn, &rapport)?;
            println!("  {ecrites} ligne(s) réécrite(s)");
        }
        println!();
    }

    println!(
        "{} classeur(s), {total_lignes} ligne(s), {total_corrections} à canoniser",
        classeurs.len()
    );
    if !inconnues_globales.is_empty() {
        println!();
        println!("Libellés qu'aucune table ne reconnaît — à examiner, jamais devinés :");
        for (libelle, n) in &inconnues_globales {
            println!("  {n:5}  {libelle}");
        }
    }
    if !corriger && total_corrections > 0 {
        println!();
        println!("Relancer avec --corriger pour écrire.");
    }
    Ok(true)
}

/// `sets-yugipedia` — sans nom, les sets OCG retenus d'après Yugipedia
/// (`bdd/sets_yugipedia.json`) ; avec un nom, cherche sa Set list OCG-JP et le
/// retient ([`ygo_app::sets_yugipedia::chercher`]). `--chronologie` relève
/// d'abord les sets OCG récents de la chronologie Yugipedia
/// ([`ygo_app::sets_yugipedia::actualiser`]), comme l'écran « Nouveau
/// classeur ». Le classeur se crée ensuite par `creer`, comme un autre.
async fn cmd_sets_yugipedia(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    use ygo_app::sets_yugipedia::{self, Recherche};

    const CHRONOLOGIE: &str = "--chronologie";
    let paths = Paths::depuis_racine(installation);
    let chronologie = args.iter().skip(1).any(|a| a == CHRONOLOGIE);
    let nom = args
        .iter()
        .skip(1)
        .filter(|a| *a != CHRONOLOGIE)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    let nom = nom.trim();
    let mut ok = true;
    if chronologie {
        ygo_sources::cache::activer(&paths.cache_http());
        let client = ygo_sources::ClientHttp::new()?;
        let proposes: std::collections::HashSet<String> =
            ygo_app::selecteur::lister(&paths, false)?
                .into_iter()
                .filter(|s| !s.via_yugipedia)
                .map(|s| s.code)
                .collect();
        let nouveaux = sets_yugipedia::actualiser(&paths, &client, &proposes).await?;
        println!(
            "Chronologie Yugipedia : {} set(s) OCG récent(s) retenu(s).",
            nouveaux.len()
        );
        for s in &nouveaux {
            println!("  + {:<9} {:>4} numéros  {}", s.code, s.nb_cartes, s.nom);
        }
        println!();
    }
    if !nom.is_empty() {
        ygo_sources::cache::activer(&paths.cache_http());
        let client = ygo_sources::ClientHttp::new()?;
        match sets_yugipedia::chercher(&paths, &client, nom).await? {
            Recherche::Trouve(s) => {
                println!(
                    "Trouvé : {}  {}  ({} numéros) — {}",
                    s.code, s.nom, s.nb_cartes, s.page
                );
                println!("→ ygo-cli creer {} {}", installation.display(), s.code);
            }
            Recherche::DejaDansLaBase(code) => {
                println!("« {code} » est déjà proposé par la base : rien n'est retenu.");
            }
            Recherche::PageIntrouvable => {
                println!("Rien sur Yugipedia pour « {nom} » : ni set OCG à ce code, ni Set list OCG-JP à ce nom.");
                ok = false;
            }
            Recherche::Plusieurs(noms) => {
                println!("Plusieurs sets commencent ainsi sur Yugipedia — nom exact attendu :");
                for n in &noms {
                    println!("  {n}");
                }
                ok = false;
            }
            Recherche::SansNumero(titre) => {
                println!("{titre} : aucun numéro japonais exploitable.");
                ok = false;
            }
        }
        println!();
    }
    let sets = sets_yugipedia::lire(&paths);
    println!("{} set(s) OCG retenu(s) d'après Yugipedia :", sets.len());
    for s in &sets {
        println!("  {:<9} {:>4} numéros  {}", s.code, s.nb_cartes, s.nom);
    }
    println!("→ {}", sets_yugipedia::chemin(&paths).display());
    Ok(ok)
}

/// `sets-hors-base` — recalcule `bdd/sets_hors_base.json` et l'affiche : les
/// sets que YGOPRODeck connaît et que la base, figée, n'a pas.
async fn cmd_sets_hors_base(installation: &Path) -> anyhow::Result<bool> {
    let paths = Paths::depuis_racine(installation);
    ygo_sources::cache::activer(&paths.cache_http());
    let client = ygo_sources::ClientHttp::new()?;
    let sets = ygo_app::sets_hors_base::rafraichir(&paths, &client).await?;
    println!(
        "{} set(s) hors base, sortis depuis le {} :",
        sets.len(),
        ygo_app::sets_hors_base::DEPUIS
    );
    for s in &sets {
        println!(
            "  {:<8} {}  {:>4} cartes  {}",
            s.code, s.date, s.nb_cartes, s.nom
        );
    }
    println!("→ {}", ygo_app::sets_hors_base::chemin(&paths).display());
    Ok(true)
}

/// `controle` — le bouton « Contrôle complet » des Options, en ligne de
/// commande ([`ygo_app::controle::complet`]). Il écrit, après sauvegarde.
async fn cmd_controle(installation: &Path) -> anyhow::Result<bool> {
    let paths = Paths::depuis_racine(installation);
    ygo_sources::cache::activer(&paths.cache_http());
    let raretes = Priorites::charger(paths.rarity_config());
    let client = ygo_sources::ClientHttp::new()?;
    println!("Installation : {}", installation.display());
    println!("Contrôle complet — sauvegarde, puis tous les garde-fous…\n");
    let b = ygo_app::controle::complet(&paths, &client, &raretes).await?;
    println!("Sauvegarde       : {}", b.sauvegarde.display());
    println!("Classeurs        : {}", b.classeurs);
    println!(
        "Doublons retirés : {} ({} gardés car possédés)",
        b.doublons, b.doublons_bloques
    );
    println!("Raretés          : {}", b.raretes);
    println!("Noms FR          : {}", b.noms_fr);
    println!(
        "Numéros ajoutés  : {} ({} inconnus de la base)",
        b.numeros, b.introuvables
    );
    println!("Overframe        : {}", b.illustrations);
    println!("Images de tirage : {}", b.images_tirage);
    println!("Replis repris    : {}", b.replis);
    for e in &b.echecs {
        println!("À REVOIR         : {e}");
    }
    if !b.touches.is_empty() {
        println!(
            "\nImages à télécharger dans : {} — ouvrez ces classeurs, ou `ygo-cli images {} --telecharger`.",
            b.touches.join(", "),
            installation.display()
        );
    }
    Ok(b.echecs.is_empty())
}

/// `noms-fr` — ce que chaque mise à jour de la base fait d'elle-même pour les
/// noms français ([`ygo_app::noms_fr`]) : poser le nom officiel là où il
/// manque, remplacer celui qui en diffère, ne rien inventer, ne rien effacer.
/// Sans `--corriger`, elle **n'écrit rien**.
fn cmd_noms_fr(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let corriger = args.iter().any(|a| a == "--corriger");
    let seul = args
        .iter()
        .position(|a| a == "--classeur")
        .and_then(|i| args.get(i + 1))
        .map(|c| c.to_uppercase());
    let paths = Paths::depuis_racine(installation);
    let cardinfo = ygo_db::connexion::ouvrir_lecture_seule(paths.cardinfo_db())
        .context("cardinfo.db illisible")?;
    let index = ygo_app::noms_fr::Index::charger(&cardinfo)?;
    println!("Installation : {}", installation.display());
    println!(
        "Mode         : {}",
        if corriger {
            "ÉCRITURE"
        } else {
            "analyse seule — rien ne sera modifié"
        }
    );
    println!();
    println!(
        "{:10} {:>6} {:>8} {:>8} {:>11} {:>12}",
        "classeur", "lignes", "ajoutés", "corrigés", "sans source", "introuvables"
    );
    let (mut ajoutes, mut corriges, mut sans_source, mut introuvables) = (0, 0, 0, 0);
    for code in paths.classeurs_existants() {
        if seul.as_deref().is_some_and(|c| c != code) {
            continue;
        }
        let mut conn = rusqlite::Connection::open(paths.classeur_db(&code))?;
        let r = ygo_app::noms_fr::analyser(&conn, &index)?;
        println!(
            "{:10} {:>6} {:>8} {:>8} {:>11} {:>12}",
            code, r.lues, r.ajoutes, r.corriges, r.sans_source, r.introuvables
        );
        if corriger && !r.a_poser.is_empty() {
            ygo_app::noms_fr::appliquer(&mut conn, &r)?;
        }
        ajoutes += r.ajoutes;
        corriges += r.corriges;
        sans_source += r.sans_source;
        introuvables += r.introuvables;
    }
    println!();
    println!(
        "{ajoutes} nom(s) FR posé(s), {corriges} corrigé(s) ; {sans_source} ligne(s) restent sans \
         nom FR faute de source, {introuvables} carte(s) non retrouvée(s)."
    );
    if corriger {
        println!("Écrit.");
    } else if ajoutes + corriges > 0 {
        println!("Relancer avec --corriger pour écrire.");
    }
    Ok(true)
}

/// `reprise-images` — ce que chaque mise à jour de la base fait d'elle-même
/// ([`ygo_app::replis::reprendre`]) : reposer les images de tirage depuis la
/// base, puis effacer les images servies par la source de repli et oublier
/// leur 404, pour que la prochaine ouverture du classeur retente Yugipedia.
///
/// Elle demande à Yugipedia, une requête pour 50 fichiers, lesquels il a
/// désormais. Sans `--corriger`, elle **n'écrit rien**.
/// `numeros-absents` — les numéros de la Set list que le classeur ignore,
/// retrouvés dans la base et ajoutés (cf. `ygo_app::numeros_absents`).
///
/// Avec `--corriger`, chaque classeur qui reçoit des numéros repasse aussitôt
/// par la passe artworks, pour que ses nouvelles lignes aient l'image de leur
/// tirage. Les images elles-mêmes arrivent à l'ouverture du classeur.
async fn cmd_numeros_absents(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let corriger = args.iter().any(|a| a == "--corriger");
    let seul = args
        .iter()
        .position(|a| a == "--classeur")
        .and_then(|i| args.get(i + 1))
        .map(|c| c.to_uppercase());
    let paths = Paths::depuis_racine(installation);
    ygo_sources::cache::activer(&paths.cache_http());
    let raretes = Priorites::charger(paths.rarity_config());
    let client = ygo_sources::ClientHttp::new()?;
    println!("Installation : {}", installation.display());
    println!(
        "Mode         : {}",
        if corriger {
            "ÉCRITURE"
        } else {
            "analyse seule — rien ne sera modifié"
        }
    );
    println!();
    let (mut numeros, mut lignes, mut introuvables) = (0usize, 0usize, 0usize);
    for code in paths.classeurs_existants() {
        if seul.as_deref().is_some_and(|c| c != code) {
            continue;
        }
        let issue =
            match ygo_app::numeros_absents::completer(&paths, &client, &code, &raretes, corriger)
                .await
            {
                Ok(i) => i,
                Err(e) => {
                    println!("{code:10} erreur : {e}");
                    continue;
                }
            };
        let bilan = match issue {
            ygo_app::numeros_absents::Issue::Fait(b) => b,
            ygo_app::numeros_absents::Issue::ClasseurVide => {
                println!("{code:10} classeur vide");
                continue;
            }
            ygo_app::numeros_absents::Issue::PageIntrouvable => {
                println!("{code:10} aucune Set Card List sur Yugipedia");
                continue;
            }
        };
        if bilan.absents == 0 && bilan.images == 0 {
            println!("{code:10} complet");
            continue;
        }
        println!(
            "{code:10} {} numéro(s) absent(s) : {} retrouvé(s), {} introuvable(s)",
            bilan.absents,
            bilan.ajouts.len(),
            bilan.introuvables.len()
        );
        for a in &bilan.ajouts {
            println!("    + {} {} ({} ligne(s))", a.numero, a.nom, a.lignes);
        }
        for (numero, nom) in &bilan.introuvables {
            println!("    ? {numero} « {nom} » — absente de la base, rien n'est créé");
        }
        numeros += bilan.ajouts.len();
        lignes += bilan.lignes();
        introuvables += bilan.introuvables.len();
        if bilan.images > 0 {
            println!(
                "    {} ligne(s) reçoivent l'image Yugipedia de leur tirage",
                bilan.images
            );
        }
        if bilan.enrichies > 0 {
            println!(
                "    {} ligne(s) complétées d'après leur fiche (nom FR, statistiques)",
                bilan.enrichies
            );
        }
        // Les tirages en variante des numéros ajoutés — maintenant ou lors
        // d'un passage précédent — passent par la passe artworks.
        if corriger && (!bilan.ajouts.is_empty() || bilan.images > 0) {
            match ygo_app::creation::completer_artworks(&paths, &client, &code, &raretes).await {
                Ok(_) => println!("    passe artworks refaite"),
                Err(e) => println!("    passe artworks : {e}"),
            }
        }
    }
    println!();
    println!(
        "{numeros} numéro(s) {} ({lignes} ligne(s)), {introuvables} introuvable(s).",
        if corriger { "ajouté(s)" } else { "à ajouter" }
    );
    if !corriger && numeros > 0 {
        println!("Relancer avec --corriger pour écrire.");
    }
    Ok(true)
}

/// `raretes-fantomes` — les raretés qu'aucune source n'atteste
/// (cf. `ygo_app::raretes::non_attestees`).
///
/// La Set list n'est lue que pour les classeurs qui portent un libellé
/// inconnu du référentiel : sur une installation saine, aucune requête.
async fn cmd_raretes_fantomes(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let corriger = args.iter().any(|a| a == "--corriger");
    let seul = args
        .iter()
        .position(|a| a == "--classeur")
        .and_then(|i| args.get(i + 1))
        .map(|c| c.to_uppercase());
    let paths = Paths::depuis_racine(installation);
    ygo_sources::cache::activer(&paths.cache_http());
    let raretes = Priorites::charger(paths.rarity_config());
    let client = ygo_sources::ClientHttp::new()?;
    println!("Installation : {}", installation.display());
    println!(
        "Mode         : {}",
        if corriger {
            "ÉCRITURE"
        } else {
            "analyse seule — rien ne sera modifié"
        }
    );
    println!();
    let (mut retirees, mut gardees) = (0usize, 0usize);
    for code in paths.classeurs_existants() {
        if seul.as_deref().is_some_and(|c| c != code) {
            continue;
        }
        let verdict = match ygo_app::numeros_absents::attester_raretes(
            &paths, &client, &code, &raretes, corriger,
        )
        .await
        {
            Ok(Some(v)) => v,
            Ok(None) => {
                println!("{code:10} non jugé — pas de Set list Yugipedia");
                continue;
            }
            Err(e) => {
                println!("{code:10} erreur : {e}");
                continue;
            }
        };
        if verdict.a_retirer.is_empty() && verdict.gardees.is_empty() {
            println!("{code:10} rien");
            continue;
        }
        println!(
            "{code:10} {} à retirer, {} possédée(s) à vérifier",
            verdict.a_retirer.len(),
            verdict.gardees.len()
        );
        for (rowid, f) in &verdict.a_retirer {
            println!(
                "    - {} « {} » [{}] — Yugipedia et la base : {} (ligne {rowid})",
                f.set_code,
                f.name,
                f.rarete,
                f.jumelles.join(", ")
            );
        }
        for f in &verdict.gardees {
            println!(
                "    ! {} « {} » [{}] — possédée, gardée ; Yugipedia et la base : {}",
                f.set_code,
                f.name,
                f.rarete,
                f.jumelles.join(", ")
            );
        }
        retirees += verdict.a_retirer.len();
        gardees += verdict.gardees.len();
    }
    println!();
    println!(
        "{retirees} ligne(s) {}, {gardees} possédée(s) à vérifier.",
        if corriger {
            "retirée(s)"
        } else {
            "à retirer"
        }
    );
    if !corriger && retirees > 0 {
        println!("Relancer avec --corriger pour écrire.");
    }
    Ok(true)
}

/// La place d'un numéro dans son set, langue retirée : `RA05-FR136` →
/// `RA05|136`, `LDK2-ENK01` → `LDK2|K01`, `LOB-F001` / `LOB-E001` /
/// `LOB-001` → `LOB|001`. C'est ce qui apparie une carte FR à sa jumelle EN.
fn place_du_numero(numero: &str) -> Option<String> {
    let numero = numero.trim().to_ascii_uppercase();
    let (prefixe, reste) = numero.rsplit_once('-')?;
    let mut place = reste;
    for langue in [
        "EN", "FR", "DE", "IT", "SP", "PT", "E", "F", "G", "I", "S", "P",
    ] {
        if let Some(apres) = reste.strip_prefix(langue) {
            if apres
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
            {
                place = apres;
                break;
            }
        }
    }
    (!prefixe.is_empty() && !place.is_empty()).then(|| format!("{prefixe}|{place}"))
}

/// Ce qu'une Set list dit d'un set : place → (numéro, raretés canoniques).
fn par_place(
    entrees: &[ygo_sources::yugipedia::EntreeSetList],
    raretes: &Priorites,
) -> BTreeMap<String, (String, BTreeSet<String>)> {
    let mut sortie: BTreeMap<String, (String, BTreeSet<String>)> = BTreeMap::new();
    for e in entrees {
        // Une entrée sans rareté n'est pas une carte : les « Strategy
        // Cards » des Duelist Packs (`DP07-FR01` « Extra draw with Rainbow
        // Ruins! »), simulation du 2026-10-29.
        if e.raretes.iter().all(|r| r.trim().is_empty()) {
            continue;
        }
        let Some(place) = place_du_numero(&e.numero) else {
            continue;
        };
        let entree = sortie
            .entry(place)
            .or_insert_with(|| (e.numero.trim().to_uppercase(), BTreeSet::new()));
        for r in &e.raretes {
            entree.1.insert(ygo_core::rarity::canon::cle(r, raretes));
        }
    }
    sortie
}

/// La page Set list d'une région précise — jamais celle d'une autre, à
/// l'inverse de `choisir_page_du_set` : on mesure ce qui existe.
fn page_de_region<'a>(titres: &'a [String], nom: &str, regions: &[&str]) -> Option<&'a str> {
    regions.iter().find_map(|r| {
        let exact = format!("Set Card Lists:{nom} ({r})");
        titres.iter().find(|t| **t == exact).map(String::as_str)
    })
}

/// `simuler-langue` — essai à blanc de la création en français, avec les
/// règles retenues le 2026-10-29 : la Set list FR croisée avec l'EN, et un
/// **bilan** où chaque numéro de la référence tombe dans une case.
///
/// - jumelle FR trouvée → ligne FR ;
/// - préfixe étranger au set (`TKN5-EN006` dans INFO) → code EN repris ;
/// - même préfixe, pas de jumelle FR → ligne gardée, « code FR à confirmer » ;
/// - numéro FR sans jumelle EN → ligne FR seule (exclusivité européenne) ;
/// - carte introuvable dans la base (jumelle, code FR, nom) → « sans fiche » ;
/// - moins de 90 % d'appariement → on proposerait l'EN.
///
/// Rien n'est écrit, hormis le rapport. Les requêtes passent par le client
/// de l'application : une par seconde, cache de trente jours.
async fn cmd_simuler_langue(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    use std::fmt::Write as _;
    use ygo_sources::yugipedia;

    let valeur = |cle: &str| {
        args.iter()
            .position(|a| a == cle)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let paths = Paths::depuis_racine(installation);
    ygo_sources::cache::activer(&paths.cache_http());
    let raretes = Priorites::charger(paths.rarity_config());
    let client = ygo_sources::ClientHttp::new()?;
    let cardinfo = connexion::ouvrir_lecture_seule(paths.cardinfo_db())?;

    // (étiquette, nom du set) : les classeurs TCG, les sets demandés, puis
    // un tirage au sort dans la base.
    let mut sets: Vec<(String, String)> = Vec::new();
    let mut ocg: Vec<String> = Vec::new();
    let mut deja: BTreeSet<String> = BTreeSet::new();
    for code in paths.classeurs_existants() {
        if code.ends_with("-JP") || code.ends_with("-KR") {
            ocg.push(code);
            continue;
        }
        let Ok(conn) = connexion::ouvrir_lecture_seule(paths.classeur_db(&code)) else {
            continue;
        };
        match artworks::lire_inventaire(&conn) {
            Ok((_, nom)) if !nom.is_empty() => {
                deja.insert(nom.clone());
                sets.push((code, nom));
            }
            _ => println!("{code:10} nom du set inconnu — sauté"),
        }
    }
    if let Some(liste) = valeur("--sets") {
        for nom in liste.split(';').map(str::trim).filter(|n| !n.is_empty()) {
            if deja.insert(nom.to_owned()) {
                sets.push(("demandé".to_owned(), nom.to_owned()));
            }
        }
    }
    let nombre: usize = valeur("--nombre").and_then(|n| n.parse().ok()).unwrap_or(0);
    if nombre > 0 {
        let graine: u64 = valeur("--graine")
            .and_then(|n| n.parse().ok())
            .unwrap_or(20_261_029);
        for nom in sets_tcg_au_hasard(&cardinfo, &deja, nombre, graine)? {
            sets.push(("tirage".to_owned(), nom));
        }
    }
    println!(
        "{} set(s) à simuler — environ {} s de requêtes Yugipedia",
        sets.len(),
        sets.len() * 3
    );

    // Ce que la base connaît, par langue, pour un nom de set.
    let en_base = |nom: &str, langue: &str| -> usize {
        cardinfo
            .query_row(
                "SELECT COUNT(DISTINCT sp.set_code) FROM set_prints sp
                   JOIN set_locales l ON l.id = sp.set_locale_id
                   JOIN sets s ON s.uuid = l.set_uuid
                  WHERE s.name_en = ?1 AND l.language = ?2",
                [nom, langue],
                |l| l.get::<_, i64>(0),
            )
            .map_or(0, |n| usize::try_from(n).unwrap_or(0))
    };
    let mut q_code = cardinfo.prepare("SELECT 1 FROM set_prints WHERE set_code = ?1 LIMIT 1")?;
    let mut q_nom = cardinfo.prepare(
        "SELECT 1 FROM card_texts WHERE language = 'en' AND name = ?1 COLLATE NOCASE LIMIT 1",
    )?;
    let mut a_une_fiche = |codes: &[&str], nom: &str| -> bool {
        codes.iter().any(|c| q_code.exists([c]).unwrap_or(false))
            || (!nom.is_empty() && q_nom.exists([nom]).unwrap_or(false))
    };

    let mut rapport = String::new();
    writeln!(rapport, "# Simulation — classeurs en français (bilan)\n")?;
    writeln!(
        rapport,
        "Essai à blanc du {} — {} set(s). Chaque numéro de la Set list EN et FR de \
         Yugipedia est classé : **FR** (jumelle trouvée), **EN repris** (préfixe \
         étranger au set, ex. tokens TKN5), **à confirmer** (pas encore de code FR), \
         **FR seule** (sans jumelle EN). « Sans fiche » : ni la jumelle, ni le code, \
         ni le nom ne sont dans la base (YGOPRODeck serait tenté). Rien n'a été \
         modifié.\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M"),
        sets.len()
    )?;
    writeln!(
        rapport,
        "| Origine | Set | Base EN / FR | Yugipedia EN / FR | FR | EN repris | \
         À confirmer | FR seule | Raretés ≠ | Sans fiche | Appariement | Verdict |"
    )?;
    writeln!(rapport, "|---|---|---|---|---|---|---|---|---|---|---|---|")?;
    let mut details = String::new();
    let mut verdicts: BTreeMap<String, usize> = BTreeMap::new();

    for (etiquette, nom) in &sets {
        let (base_en, base_fr) = (en_base(nom, "en"), en_base(nom, "fr"));
        let mut ligne_simple = |verdict: &str, rapport: &mut String| -> anyhow::Result<()> {
            *verdicts.entry(verdict.to_owned()).or_default() += 1;
            writeln!(
                rapport,
                "| {etiquette} | {nom} | {base_en} / {base_fr} | | | | | | | | | {verdict} |"
            )?;
            println!("{etiquette:8} {nom} — {verdict}");
            Ok(())
        };
        let titres = match yugipedia::resoudre_pages(&client, nom, None).await {
            Ok(t) => t,
            Err(_) => {
                ligne_simple("erreur Yugipedia", &mut rapport)?;
                continue;
            }
        };
        let page_en = page_de_region(&titres, nom, &["TCG-EN", "TCG-NA", "TCG-EU"]);
        let page_fr = page_de_region(&titres, nom, &["TCG-FR"]);
        let lire = |page: Option<&str>| {
            let client = &client;
            let page = page.map(str::to_owned);
            async move {
                match page {
                    Some(p) => yugipedia::lire_set_list(client, &p)
                        .await
                        .map(|(e, _)| Some(e)),
                    None => Ok(None),
                }
            }
        };
        // Une page qui existe mais ne se lit pas n'est pas une page absente.
        let (en, fr) = match (lire(page_en).await, lire(page_fr).await) {
            (Ok(en), Ok(fr)) => (en, fr),
            _ => {
                ligne_simple("Set list non lue", &mut rapport)?;
                continue;
            }
        };
        let Some(en_brut) = en else {
            ligne_simple("pas de Set list EN", &mut rapport)?;
            continue;
        };
        let Some(fr_brut) = fr else {
            let v = if base_fr > 0 {
                "pas de page FR (base seule)"
            } else {
                "pas de page FR"
            };
            ligne_simple(v, &mut rapport)?;
            continue;
        };
        let noms_en: BTreeMap<String, String> = en_brut
            .iter()
            .filter_map(|e| Some((place_du_numero(&e.numero)?, e.nom.clone())))
            .collect();
        let noms_fr: BTreeMap<String, String> = fr_brut
            .iter()
            .filter_map(|e| Some((place_du_numero(&e.numero)?, e.nom.clone())))
            .collect();
        let en = par_place(&en_brut, &raretes);
        let fr = par_place(&fr_brut, &raretes);

        // Le préfixe du set : le plus fréquent de la liste EN.
        let prefixe_de = |n: &str| n.split('-').next().unwrap_or_default().to_owned();
        let mut frequences: BTreeMap<String, usize> = BTreeMap::new();
        for (n, _) in en.values() {
            *frequences.entry(prefixe_de(n)).or_default() += 1;
        }
        let prefixe = frequences
            .iter()
            .max_by_key(|(_, n)| **n)
            .map(|(p, _)| p.clone())
            .unwrap_or_default();

        let (mut lignes_fr, mut repris, mut a_confirmer, mut fr_seules) = (0, 0, 0, 0);
        let (mut sans_fiche, mut differentes) = (Vec::new(), Vec::new());
        let (mut liste_confirmer, mut liste_seules) = (Vec::new(), Vec::new());
        for (place, (numero_en, r_en)) in &en {
            let nom_carte = noms_en.get(place).map_or("", String::as_str);
            match fr.get(place) {
                Some((numero_fr, r_fr)) => {
                    lignes_fr += 1;
                    if r_fr != r_en {
                        differentes.push(format!("{numero_fr} : FR {r_fr:?} / EN {r_en:?}"));
                    }
                    if !a_une_fiche(&[numero_en, numero_fr], nom_carte) {
                        sans_fiche.push(numero_fr.clone());
                    }
                }
                None if prefixe_de(numero_en) != prefixe => {
                    repris += 1;
                    if !a_une_fiche(&[numero_en], nom_carte) {
                        sans_fiche.push(numero_en.clone());
                    }
                }
                None => {
                    a_confirmer += 1;
                    liste_confirmer.push(numero_en.clone());
                    if !a_une_fiche(&[numero_en], nom_carte) {
                        sans_fiche.push(numero_en.clone());
                    }
                }
            }
        }
        for (place, (numero_fr, _)) in &fr {
            if en.contains_key(place) {
                continue;
            }
            fr_seules += 1;
            liste_seules.push(numero_fr.clone());
            let nom_carte = noms_fr.get(place).map_or("", String::as_str);
            if !a_une_fiche(&[numero_fr], nom_carte) {
                sans_fiche.push(numero_fr.clone());
            }
        }
        // Le bilan : chaque numéro est dans une case, et une seule.
        let classes = lignes_fr + repris + a_confirmer;
        let bilan_juste = classes == en.len() && lignes_fr + fr_seules == fr.len();
        let propres = en
            .values()
            .filter(|(n, _)| prefixe_de(n) == prefixe)
            .count()
            .max(1);
        #[allow(clippy::cast_precision_loss)]
        let appariement = lignes_fr as f64 * 100.0 / propres as f64;
        let verdict = if !bilan_juste {
            "BILAN FAUX"
        } else if appariement < 90.0 {
            "proposer l'EN (appariement < 90 %)"
        } else if a_confirmer == 0
            && fr_seules == 0
            && differentes.is_empty()
            && sans_fiche.is_empty()
        {
            "FR complet"
        } else {
            "FR avec signalements"
        };
        *verdicts.entry(verdict.to_owned()).or_default() += 1;
        writeln!(
            rapport,
            "| {etiquette} | {nom} | {base_en} / {base_fr} | {} / {} | {lignes_fr} | {repris} | \
             {a_confirmer} | {fr_seules} | {} | {} | {appariement:.0} % | {verdict} |",
            en.len(),
            fr.len(),
            differentes.len(),
            sans_fiche.len()
        )?;
        println!(
            "{etiquette:8} {nom} — FR {lignes_fr} · EN repris {repris} · à confirmer {a_confirmer} · \
             FR seule {fr_seules} · raretés ≠ {} · sans fiche {} · {appariement:.0} % · {verdict}",
            differentes.len(),
            sans_fiche.len()
        );
        let extrait = |v: &[String]| {
            let mut t: Vec<String> = v.iter().take(12).cloned().collect();
            if v.len() > 12 {
                t.push(format!("… (+{})", v.len() - 12));
            }
            t.join(", ")
        };
        if !liste_confirmer.is_empty()
            || !liste_seules.is_empty()
            || !differentes.is_empty()
            || !sans_fiche.is_empty()
        {
            writeln!(details, "\n### {nom} ({etiquette})\n")?;
            if !liste_confirmer.is_empty() {
                writeln!(details, "- à confirmer : {}", extrait(&liste_confirmer))?;
            }
            if !liste_seules.is_empty() {
                writeln!(details, "- FR seule : {}", extrait(&liste_seules))?;
            }
            for d in differentes.iter().take(12) {
                writeln!(details, "- rareté différente — {d}")?;
            }
            if !sans_fiche.is_empty() {
                writeln!(
                    details,
                    "- sans fiche dans la base : {}",
                    extrait(&sans_fiche)
                )?;
            }
        }
    }
    writeln!(rapport, "\n## Synthèse\n")?;
    for (v, n) in &verdicts {
        writeln!(rapport, "- {v} : {n}")?;
    }
    if !ocg.is_empty() {
        writeln!(
            rapport,
            "\nClasseurs japonais, sans objet (pas de version française) : {}.",
            ocg.join(", ")
        )?;
    }
    if !details.is_empty() {
        writeln!(rapport, "\n## Détail des signalements\n{details}")?;
    }
    let chemin = installation.join("simulation_langue.md");
    std::fs::write(&chemin, rapport)?;
    println!("\nSynthèse :");
    for (v, n) in &verdicts {
        println!("  {v} : {n}");
    }
    println!("Rapport : {}", chemin.display());
    Ok(true)
}

/// `ordres-cardmarket` — la règle des versions Cardmarket mesurée sur tout
/// le catalogue (cf. `ygo_app::ordres_cardmarket`).
fn cmd_ordres_cardmarket(installation: &Path) -> anyhow::Result<bool> {
    use ygo_app::ordres_cardmarket::{mesurer_installation, rapport};
    use ygo_core::cardmarket::Region;

    let paths = Paths::depuis_racine(installation);
    let depart = std::time::Instant::now();
    let Some(mesure) = mesurer_installation(&paths)? else {
        println!(
            "Pas d'index Cardmarket : lancez d'abord `ygo-cli cardmarket <installation> --telecharger`."
        );
        return Ok(false);
    };
    for (region, nom) in [(Region::Tcg, "TCG"), (Region::Ocg, "OCG")] {
        if let Some(c) = mesure.comptes.get(&region) {
            println!(
                "{nom} : {} cartes à plusieurs versions — ordre trouvé {}, paire non tranchée {}, \
                 contradiction {}, versions de même rareté {}, Cardmarket en a moins {}",
                c.cartes,
                c.ordonnees,
                c.indeterminees,
                c.contradictoires,
                c.versions_en_plus,
                c.versions_en_moins
            );
        }
    }
    println!("Paires les plus fréquentes :");
    for p in mesure.paires.iter().take(12) {
        println!(
            "  {:?} {} / {} : {} cartes ({} seule), {} sets — témoins sûrs {}/{}, supposés {}/{}",
            p.region,
            p.a,
            p.b,
            p.cartes,
            p.seule,
            p.extensions.len(),
            p.surs.a_avant_b,
            p.surs.b_avant_a,
            p.supposes.a_avant_b,
            p.supposes.b_avant_a
        );
    }
    let date = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let chemin = installation.join("ordres_cardmarket.md");
    std::fs::write(&chemin, rapport(&mesure, &date))
        .with_context(|| format!("écriture de {}", chemin.display()))?;
    println!("Rapport : {} ({:?})", chemin.display(), depart.elapsed());
    Ok(true)
}

/// `comparer-raretes` — chaque libellé de rareté que l'application peut
/// rencontrer, confronté à Yugipedia (2026-10-29).
///
/// Sur Yugipedia, une abréviation ou un ancien nom de rareté est une page qui
/// **redirige** vers la page de la rareté (`AltR` → « Starlight Rare ») : la
/// page d'arrivée dit le nom qui fait référence. Les libellés viennent de la
/// base (YGOJSON), des Options, du référentiel et de ses alias (dont ceux de
/// YGOPRODeck), et des Set lists déjà en cache. Une requête pour cinquante
/// libellés, gardée trente jours.
async fn cmd_comparer_raretes(installation: &Path) -> anyhow::Result<bool> {
    use std::fmt::Write as _;
    use ygo_core::rarity::canon::{canoniser, cle};

    let paths = Paths::depuis_racine(installation);
    ygo_sources::cache::activer(&paths.cache_http());
    let priorites = Priorites::charger(paths.rarity_config());
    let client = ygo_sources::ClientHttp::new()?;

    // libellé → sources où on l'a vu (et nombre d'occurrences).
    let mut vus: BTreeMap<String, BTreeMap<&'static str, usize>> = BTreeMap::new();
    let mut noter = |libelle: &str, source: &'static str, n: usize| {
        let l = libelle.trim();
        if !l.is_empty() {
            *vus.entry(l.to_owned())
                .or_default()
                .entry(source)
                .or_default() += n;
        }
    };
    if let Ok(cardinfo) = connexion::ouvrir_lecture_seule(paths.cardinfo_db()) {
        let mut q = cardinfo.prepare(
            "SELECT rarity, COUNT(*) FROM set_prints WHERE COALESCE(rarity, '') <> '' GROUP BY rarity",
        )?;
        let lignes = q.query_map([], |l| Ok((l.get::<_, String>(0)?, l.get::<_, i64>(1)?)))?;
        for l in lignes {
            let (r, n) = l?;
            noter(&r, "base", usize::try_from(n).unwrap_or(0));
        }
    }
    if let Ok(texte) = std::fs::read_to_string(paths.rarity_config()) {
        if let Ok(serde_json::Value::Object(o)) = serde_json::from_str::<serde_json::Value>(&texte)
        {
            for k in o.keys() {
                noter(k, "Options", 1);
            }
        }
    }
    for r in ygo_core::rarity::reference::table() {
        noter(&r.en, "référentiel", 1);
        for a in &r.alias {
            noter(a, "référentiel (alias)", 1);
        }
    }
    for a in ygo_core::rarity::canon::alias() {
        let source = if a.source == "ygoprodeck" {
            "YGOPRODeck"
        } else {
            "alias Yugipedia"
        };
        noter(&a.abreviation, source, 1);
        noter(&a.canonique, source, 1);
    }
    let mut pages = 0usize;
    if let Ok(dossier) = std::fs::read_dir(paths.cache_http().join("reponses")) {
        for f in dossier.flatten() {
            let Ok(texte) = std::fs::read_to_string(f.path()) else {
                continue;
            };
            if !texte.contains("Set Card Lists:") {
                continue;
            }
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&texte) else {
                continue;
            };
            let titre = v
                .pointer("/parse/title")
                .and_then(serde_json::Value::as_str);
            let wikitext = v
                .pointer("/parse/wikitext")
                .and_then(serde_json::Value::as_str);
            let (Some(titre), Some(wikitext)) = (titre, wikitext) else {
                continue;
            };
            if !titre.starts_with("Set Card Lists:") {
                continue;
            }
            pages += 1;
            for e in ygo_sources::yugipedia::parse_set_list(wikitext) {
                for r in &e.raretes {
                    noter(r, "Set lists", 1);
                }
            }
        }
    }
    let libelles: Vec<String> = vus.keys().cloned().collect();
    println!(
        "{} libellé(s) — {pages} Set list(s) en cache — {} requête(s) Yugipedia",
        libelles.len(),
        libelles.len().div_ceil(50)
    );
    let fiches = ygo_sources::yugipedia::fiches(&client, &libelles).await?;

    let mut rapport = String::new();
    writeln!(
        rapport,
        "# Raretés — l'application face à Yugipedia
"
    )?;
    writeln!(
        rapport,
        "Comparaison du {} : {} libellés vus dans la base, les Options, le \
         référentiel, ses alias (dont ceux de YGOPRODeck) et {pages} Set lists \
         en cache. **Yugipedia** : la page où mène le libellé, redirections \
         suivies. **Application** : ce que la canonisation en fait.\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M"),
        libelles.len()
    )?;
    let mut groupes: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for l in &libelles {
        let sources = vus
            .get(l)
            .into_iter()
            .flatten()
            .map(|(s, n)| {
                if *n > 1 {
                    format!("{s} ({n})")
                } else {
                    (*s).to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let appli = canoniser(l, &priorites).map(|c| c.libelle);
        let yp = fiches.get(l).map(|f| f.titre.clone());
        let verdict = match (&appli, &yp) {
            (Some(a), Some(y)) if cle(a, &priorites) == cle(y, &priorites) => "1. accord",
            (Some(_), Some(_)) => "2. désaccord",
            (None, Some(_)) => "3. inconnu de l'application, connu de Yugipedia",
            (Some(_), None) => "4. sans page Yugipedia",
            (None, None) => "5. inconnu des deux",
        };
        groupes.entry(verdict).or_default().push(format!(
            "| {l} | {} | {} | {sources} |",
            appli.as_deref().unwrap_or("—"),
            yp.as_deref().unwrap_or("—")
        ));
    }
    for (verdict, lignes) in &groupes {
        writeln!(rapport, "\n## {verdict} ({})\n", lignes.len())?;
        writeln!(rapport, "| Libellé | Application | Yugipedia | Vu dans |")?;
        writeln!(rapport, "|---|---|---|---|")?;
        for l in lignes {
            writeln!(rapport, "{l}")?;
        }
        println!("{verdict} : {}", lignes.len());
    }
    let chemin = installation.join("comparaison_raretes.md");
    std::fs::write(&chemin, rapport)?;
    println!("Rapport : {}", chemin.display());
    Ok(true)
}

/// Des sets TCG de la base, tirés au sort : au moins vingt tirages en
/// anglais, hors ceux déjà dans la liste. Un générateur congruentiel
/// suffit : la même graine redonne le même échantillon.
fn sets_tcg_au_hasard(
    cardinfo: &rusqlite::Connection,
    deja: &BTreeSet<String>,
    nombre: usize,
    graine: u64,
) -> anyhow::Result<Vec<String>> {
    let mut q = cardinfo.prepare(
        "SELECT DISTINCT s.name_en FROM sets s
           JOIN set_locales l ON l.set_uuid = s.uuid
           JOIN set_prints sp ON sp.set_locale_id = l.id
          WHERE l.language = 'en' AND COALESCE(s.name_en, '') <> ''
          GROUP BY l.id HAVING COUNT(sp.id) >= 20",
    )?;
    let mut noms: Vec<String> = q
        .query_map([], |l| l.get::<_, String>(0))?
        .collect::<rusqlite::Result<BTreeSet<String>>>()?
        .into_iter()
        .filter(|n| !deja.contains(n))
        .collect();
    let mut etat = graine
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1);
    for i in (1..noms.len()).rev() {
        etat = etat
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let j = usize::try_from((etat >> 33) % (i as u64 + 1)).unwrap_or(0);
        noms.swap(i, j);
    }
    noms.truncate(nombre);
    Ok(noms)
}

/// Les sets à simuler : ceux demandés, ou un tirage reproductible.
///
/// Le tirage prend des sets d'au moins vingt tirages, moitié anglais
/// (`RA04`), moitié japonais (`LOCH-JP`), en écartant ceux que l'installation
/// a déjà. Un générateur congruentiel suffit : il ne sert qu'à mélanger, et
/// la même graine redonne le même échantillon.
fn sets_a_simuler(
    cardinfo: &rusqlite::Connection,
    deja: &BTreeSet<String>,
    nombre: usize,
    graine: u64,
) -> anyhow::Result<Vec<String>> {
    let mut par_langue: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut requete = cardinfo.prepare(
        "SELECT sl.prefix, sl.language FROM set_locales sl \
           JOIN set_prints sp ON sp.set_locale_id = sl.id \
          WHERE sl.language IN ('en', 'jp') AND sl.prefix LIKE '%-%' \
          GROUP BY sl.id HAVING COUNT(sp.id) >= 20",
    )?;
    let lignes = requete.query_map([], |l| Ok((l.get::<_, String>(0)?, l.get::<_, String>(1)?)))?;
    for ligne in lignes {
        let (prefixe, langue) = ligne?;
        let code = if langue == "jp" {
            prefixe.to_uppercase()
        } else {
            prefixe.split('-').next().unwrap_or_default().to_uppercase()
        };
        // Un préfixe sans code de set (`302-`) ne nomme aucun classeur.
        let valide = !code.is_empty() && !code.ends_with('-') && !code.starts_with('-');
        if valide && !deja.contains(&code) {
            par_langue.entry(langue).or_default().insert(code);
        }
    }
    let mut etat = graine
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1);
    let mut tirer = |codes: &BTreeSet<String>, n: usize| -> Vec<String> {
        let mut v: Vec<String> = codes.iter().cloned().collect();
        for i in (1..v.len()).rev() {
            etat = etat
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let j = usize::try_from((etat >> 33) % (i as u64 + 1)).unwrap_or(0);
            v.swap(i, j);
        }
        v.truncate(n);
        v
    };
    let vide = BTreeSet::new();
    let moitie = nombre / 2;
    let mut choisis = tirer(par_langue.get("en").unwrap_or(&vide), nombre - moitie);
    choisis.extend(tirer(par_langue.get("jp").unwrap_or(&vide), moitie));
    Ok(choisis)
}

/// Un message d'erreur ramené à une cellule de tableau lisible.
fn court(message: &str) -> String {
    let une_ligne = message.replace(['|', '\n'], " ");
    if une_ligne.chars().count() > 100 {
        format!("{}…", une_ligne.chars().take(100).collect::<String>())
    } else {
        une_ligne
    }
}

/// `simuler-numeros` — la complétion des numéros absents, éprouvée sur des
/// classeurs créés pour l'occasion, **à part** de ceux de l'utilisateur.
///
/// Chaque set est créé comme l'interface le crée (lignes locales, ou
/// YGOPRODeck à défaut), puis passe par `numeros_absents` et la passe
/// artworks. Le rapport, `simulation_numeros.md` à la racine de
/// l'installation, liste chaque ajout avec son mode de rapprochement — c'est
/// ce qu'on relit pour juger le garde-fou — et chaque numéro laissé de côté.
///
/// Les requêtes passent par le même client que l'application : quotas et
/// cache sont ceux de l'installation, une seconde par requête Yugipedia.
async fn cmd_simuler_numeros(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    use std::fmt::Write as _;
    let valeur = |cle: &str| {
        args.iter()
            .position(|a| a == cle)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let nombre: usize = valeur("--nombre")
        .and_then(|n| n.parse().ok())
        .unwrap_or(50);
    let graine: u64 = valeur("--graine")
        .and_then(|n| n.parse().ok())
        .unwrap_or(20_261_010);

    let reelle = Paths::depuis_racine(installation);
    ygo_sources::cache::activer(&reelle.cache_http());
    let raretes = Priorites::charger(reelle.rarity_config());

    // L'installation d'essai : une copie de la base, aucun classeur réel.
    let racine_essai = installation.join("simulation_numeros_tmp");
    if racine_essai.exists() {
        std::fs::remove_dir_all(&racine_essai)?;
    }
    let essai = Paths::depuis_racine(&racine_essai);
    std::fs::create_dir_all(essai.bdd())?;
    std::fs::copy(reelle.cardinfo_db(), essai.cardinfo_db()).context("copie de cardinfo.db")?;
    if reelle.rarity_config().is_file() {
        std::fs::copy(reelle.rarity_config(), essai.rarity_config())?;
    }

    let codes: Vec<String> = match valeur("--codes") {
        Some(liste) => liste
            .split(',')
            .map(|c| c.trim().to_uppercase())
            .filter(|c| !c.is_empty())
            .collect(),
        None => {
            let deja: BTreeSet<String> = reelle.classeurs_existants().into_iter().collect();
            let cardinfo = connexion::ouvrir_lecture_seule(essai.cardinfo_db())?;
            sets_a_simuler(&cardinfo, &deja, nombre, graine)?
        }
    };
    println!("Installation d'essai : {}", racine_essai.display());
    println!(
        "{} set(s) — environ 5 requêtes Yugipedia chacun, une par seconde : ~{} min",
        codes.len(),
        (codes.len() * 6).div_ceil(60)
    );
    println!();

    let client = ygo_sources::ClientHttp::new()?;
    let mut rapport = String::new();
    let mut detail = String::new();
    let _ = writeln!(rapport, "# Simulation — numéros absents\n");
    let _ = writeln!(
        rapport,
        "| Set | Lignes créées | Absents | Ajoutés | Introuvables | Images posées | Passe : illustrations | Remarque |"
    );
    let _ = writeln!(rapport, "|---|---|---|---|---|---|---|---|");
    let (mut t_ajouts, mut t_introuvables, mut t_password, mut t_fiche) =
        (0usize, 0usize, 0usize, 0usize);

    for (i, code) in codes.iter().enumerate() {
        print!("[{}/{}] {code:10} ", i + 1, codes.len());
        let creation =
            creation::creer(&essai, &client, code, false, &creation::Greffons::default()).await;
        let lignes = match creation {
            Ok(creation::Issue::Cree { lignes, .. }) => lignes,
            Ok(creation::Issue::DejaExistant) => {
                println!("déjà là");
                continue;
            }
            Err(e) => {
                println!("création impossible : {e}");
                let _ = writeln!(
                    rapport,
                    "| {code} | — | | | | | | création impossible : {} |",
                    court(&e.to_string())
                );
                continue;
            }
        };
        let issue =
            ygo_app::numeros_absents::completer(&essai, &client, code, &raretes, true).await;
        let bilan = match issue {
            Ok(ygo_app::numeros_absents::Issue::Fait(b)) => b,
            Ok(ygo_app::numeros_absents::Issue::PageIntrouvable) => {
                println!("{lignes} lignes, pas de Set Card List");
                let _ = writeln!(
                    rapport,
                    "| {code} | {lignes} | | | | | | pas de Set Card List |"
                );
                continue;
            }
            Ok(ygo_app::numeros_absents::Issue::ClasseurVide) => {
                println!("classeur vide");
                continue;
            }
            Err(e) => {
                println!("erreur : {e}");
                let _ = writeln!(
                    rapport,
                    "| {code} | {lignes} | | | | | | erreur : {} |",
                    court(&e.to_string())
                );
                continue;
            }
        };
        let passe = creation::completer_artworks(&essai, &client, code, &raretes).await;
        let (illustrations, remarque) = match &passe {
            Ok(a) => (a.bilan.illustrations.to_string(), String::new()),
            Err(e) => (
                String::from("—"),
                format!("passe : {}", court(&e.to_string())),
            ),
        };
        println!(
            "{lignes} lignes, {} absent(s), {} ajouté(s), {} introuvable(s), {} image(s)",
            bilan.absents,
            bilan.ajouts.len(),
            bilan.introuvables.len(),
            bilan.images
        );
        let _ = writeln!(
            rapport,
            "| {code} | {lignes} | {} | {} | {} | {} | {illustrations} | {remarque} |",
            bilan.absents,
            bilan.ajouts.len(),
            bilan.introuvables.len(),
            bilan.images
        );
        t_ajouts += bilan.ajouts.len();
        t_introuvables += bilan.introuvables.len();
        if bilan.ajouts.is_empty() && bilan.introuvables.is_empty() {
            continue;
        }
        let _ = writeln!(detail, "\n### {code}\n");
        for a in &bilan.ajouts {
            match a.via {
                ygo_app::numeros_absents::Rapprochement::Password => t_password += 1,
                ygo_app::numeros_absents::Rapprochement::Fiche => t_fiche += 1,
                ygo_app::numeros_absents::Rapprochement::Nom
                | ygo_app::numeros_absents::Rapprochement::HorsBase => {}
            }
            let _ = writeln!(
                detail,
                "- + `{}` **{}** — Set list : « {} » — via {} — {} ligne(s)",
                a.numero,
                a.nom,
                a.nom_set_list,
                a.via.libelle(),
                a.lignes
            );
        }
        for (numero, nom) in &bilan.introuvables {
            let _ = writeln!(detail, "- ? `{numero}` « {nom} » — introuvable, rien créé");
        }
    }

    let _ = writeln!(
        rapport,
        "\n**Total** : {t_ajouts} numéro(s) ajouté(s) — dont {t_fiche} par la fiche, \
         {t_password} par le password — et {t_introuvables} introuvable(s).\n\
         \nÀ relire en priorité : les ajouts « via password » (le nom diffère de la base).\n"
    );
    let _ = writeln!(rapport, "## Détail{detail}");
    let chemin = installation.join("simulation_numeros.md");
    std::fs::write(&chemin, &rapport)?;
    if let Err(e) = std::fs::remove_dir_all(&racine_essai) {
        println!("(installation d'essai non supprimée : {e})");
    }
    println!();
    println!(
        "{t_ajouts} ajouté(s) ({t_fiche} par la fiche, {t_password} par le password), \
         {t_introuvables} introuvable(s)."
    );
    println!("Rapport : {}", chemin.display());
    Ok(true)
}

async fn cmd_reprise_images(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let corriger = args.iter().any(|a| a == "--corriger");
    let paths = Paths::depuis_racine(installation);
    ygo_sources::cache::activer(&paths.cache_http());
    println!("Installation : {}", installation.display());
    println!(
        "Mode         : {}",
        if corriger {
            "ÉCRITURE"
        } else {
            "analyse seule — rien ne sera modifié"
        }
    );
    let replis = ygo_app::replis::connus(&paths);
    let noms = ygo_app::replis::noms_a_verifier(&replis);
    println!();
    println!("Replis connus : {}", replis.len());
    for r in replis.iter().take(10) {
        println!("  {}", r.destination);
    }
    if replis.len() > 10 {
        println!("  … et {} autre(s)", replis.len() - 10);
    }
    if noms.is_empty() {
        return Ok(true);
    }
    // Une requête pour 50 fichiers, sous quota et une à la fois.
    let client = ygo_sources::ClientHttp::new()?;
    let presents = ygo_sources::yugipedia::fichiers_existants(&client, &noms).await?;
    println!(
        "Yugipedia     : {} fichier(s) sur {} existent désormais ({} requête(s))",
        presents.len(),
        noms.len(),
        noms.len()
            .div_ceil(ygo_sources::yugipedia::TITRES_PAR_REQUETE)
    );
    for n in &presents {
        println!("  + {n}");
    }
    if corriger {
        let mut bilan = ygo_app::replis::Reprise::default();
        ygo_app::replis::rouvrir(&paths, &replis, &presents, &mut bilan)?;
        println!();
        println!(
            "{} rouvert(s), {} fichier(s) effacé(s) ; {} restent en repli jusqu'à la prochaine mise à jour.",
            bilan.presents, bilan.effaces, bilan.absents
        );
        if bilan.presents > 0 {
            println!("Les vraies images arriveront à la prochaine ouverture de leur classeur.");
        }
    } else if !presents.is_empty() {
        println!();
        println!("Relancer avec --corriger pour rouvrir ceux-là.");
    }
    Ok(true)
}

/// `etats-defaut` — pose l'état par défaut (Mint) et l'édition connue sur les
/// cartes **déjà possédées** qui n'en ont pas.
///
/// Les cartes qui entrent dans la collection depuis le 2026-10-01 les
/// reçoivent d'elles-mêmes ; celles d'avant, par cette commande. Rien de ce
/// qui est renseigné n'est touché, et une édition n'est posée que si la base
/// de cartes n'en connaît qu'une pour ce tirage. Sans `--corriger`, elle
/// **n'écrit rien**.
fn cmd_etats_defaut(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let corriger = args.iter().any(|a| a == "--corriger");
    let seul = args
        .iter()
        .position(|a| a == "--classeur")
        .and_then(|i| args.get(i + 1))
        .map(|c| c.to_uppercase());

    let paths = Paths::depuis_racine(installation);
    println!("Installation : {}", installation.display());
    println!(
        "Mode         : {}",
        if corriger {
            "ÉCRITURE"
        } else {
            "analyse seule — rien ne sera modifié"
        }
    );
    println!(
        "Défaut       : état « {} », édition quand la base n'en connaît qu'une",
        ygo_app::exemplaires::QUALITE_PAR_DEFAUT
    );
    println!();
    println!(
        "{:10} {:>9} {:>8} {:>8} {:>10}",
        "classeur", "possédées", "état", "édition", "éd. ?"
    );

    let mut total = ygo_app::exemplaires::Completion::default();
    for classeur in accueil::lister(&paths, (3, 3)) {
        if seul.as_deref().is_some_and(|c| c != classeur.code) {
            continue;
        }
        let db = paths.classeur_db(&classeur.code);
        if !db.is_file() {
            continue;
        }
        let mut conn = rusqlite::Connection::open(&db)?;
        let defauts = ygo_app::exemplaires::Defauts::charger(&paths, &conn);
        let c = ygo_app::exemplaires::completer_classeur(&mut conn, &defauts, corriger)?;
        if c.possedees == 0 {
            continue;
        }
        println!(
            "{:10} {:>9} {:>8} {:>8} {:>10}",
            classeur.code, c.possedees, c.qualites, c.editions, c.editions_inconnues
        );
        total.possedees += c.possedees;
        total.qualites += c.qualites;
        total.editions += c.editions;
        total.editions_inconnues += c.editions_inconnues;
    }
    println!();
    println!(
        "{} possédée(s) : {} reçoivent l'état « {} », {} leur édition ; \
         {} restent sans édition (la base en connaît plusieurs, ou aucune)",
        total.possedees,
        total.qualites,
        ygo_app::exemplaires::QUALITE_PAR_DEFAUT,
        total.editions,
        total.editions_inconnues
    );
    if corriger {
        println!("Écrit.");
    } else if total.qualites + total.editions > 0 {
        println!("Relancer avec --corriger pour écrire.");
    }
    Ok(true)
}

/// `images-tirage` — pose l'image Yugipedia de chaque tirage dans les classeurs
/// déjà créés.
///
/// Les classeurs créés depuis le 2026-09-30 la reçoivent à la création ; ceux
/// d'avant, par cette commande. Sans `--corriger`, elle **n'écrit rien**. Seule
/// `card_image_url` change — ni possession, ni quantité, ni état, ni édition.
/// Les images elles-mêmes arrivent à la prochaine ouverture du classeur.
fn cmd_images_tirage(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let corriger = args.iter().any(|a| a == "--corriger");
    let seul = args
        .iter()
        .position(|a| a == "--classeur")
        .and_then(|i| args.get(i + 1))
        .map(|c| c.to_uppercase());

    let paths = Paths::depuis_racine(installation);
    let reference = Priorites::charger(paths.rarity_config());
    let cardinfo = ygo_db::connexion::ouvrir_lecture_seule(paths.cardinfo_db())
        .context("cardinfo.db illisible")?;
    println!("Installation : {}", installation.display());
    println!(
        "Mode         : {}",
        if corriger {
            "ÉCRITURE"
        } else {
            "analyse seule — rien ne sera modifié"
        }
    );
    println!();
    println!(
        "{:10} {:>6} {:>7} {:>6} {:>8} {:>8} {:>8} {:>7} {:>7}",
        "classeur",
        "lignes",
        "à poser",
        "déjà",
        "artworks",
        "sans tir",
        "sans img",
        "ambigu",
        "rendues"
    );

    let mut total = images_tirage::Rapport::default();
    for classeur in accueil::lister(&paths, (3, 3)) {
        if seul.as_deref().is_some_and(|c| c != classeur.code) {
            continue;
        }
        let db = paths.classeur_db(&classeur.code);
        if !db.is_file() {
            continue;
        }
        let mut conn = rusqlite::Connection::open(&db)?;
        let r = images_tirage::analyser(&conn, &cardinfo, &reference)?;
        println!(
            "{:10} {:>6} {:>7} {:>6} {:>8} {:>8} {:>8} {:>7} {:>7}",
            classeur.code,
            r.lues,
            r.a_poser.len() - r.rendues,
            r.deja,
            r.servies_artworks,
            r.sans_tirage,
            r.sans_image,
            r.ambigues,
            r.rendues
        );
        if corriger && !r.a_poser.is_empty() {
            images_tirage::appliquer(&mut conn, &r)?;
        }
        total.lues += r.lues;
        total.a_poser.extend(r.a_poser);
        total.deja += r.deja;
        total.servies_artworks += r.servies_artworks;
        total.sans_tirage += r.sans_tirage;
        total.sans_image += r.sans_image;
        total.ambigues += r.ambigues;
        total.rendues += r.rendues;
    }
    println!();
    println!(
        "{} ligne(s) : {} avec l'image de leur tirage, {} déjà servies par la passe artworks, \
         {} gardent leur image actuelle",
        total.lues,
        total.couvertes(),
        total.servies_artworks,
        total.lues - total.couvertes() - total.servies_artworks
    );
    if corriger {
        println!("Écrit. Les images arriveront à la prochaine ouverture de chaque classeur.");
    } else if !total.a_poser.is_empty() {
        println!("Relancer avec --corriger pour écrire.");
    }
    Ok(true)
}

/// `images` — télécharge les images manquantes.
///
/// Sans `--telecharger`, la commande **ne va pas sur le réseau** : elle dit ce
/// qui manque. C'est la forme par défaut parce qu'un classeur neuf peut
/// demander plusieurs centaines de requêtes, et qu'il vaut mieux le savoir
/// avant.
async fn cmd_images(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let telecharger = args.iter().any(|a| a == "--telecharger");
    let seul = args
        .iter()
        .position(|a| a == "--classeur")
        .and_then(|i| args.get(i + 1))
        .map(|c| c.to_uppercase());

    let paths = Paths::depuis_racine(installation);
    let config = Config::charger(paths.app_config());
    let source = config.source_image();
    let client = ygo_sources::ClientHttp::new()?;
    let telechargeur = ygo_images::Telechargeur::nouveau(&client, &paths.image_par_defaut());

    println!("Installation : {}", installation.display());
    println!("Source       : {source:?}");
    println!(
        "Substitut    : {}",
        if telechargeur.signature().is_some() {
            "img/notfound.jpg présent — les substituts posés seront retentés"
        } else {
            "img/notfound.jpg ABSENT — un échec laissera le fichier absent"
        }
    );
    println!(
        "Mode         : {}",
        if telecharger {
            "TÉLÉCHARGEMENT"
        } else {
            "analyse seule — aucune requête réseau"
        }
    );
    println!();

    let classeurs = accueil::lister(&paths, (3, 3));
    let mut total_manquantes = 0_usize;
    let mut bilan_total = ygo_images::Bilan::default();

    for classeur in &classeurs {
        if seul.as_deref().is_some_and(|c| c != classeur.code) {
            continue;
        }
        if !paths.classeur_db(&classeur.code).is_file() {
            continue;
        }
        let (cibles, deja, lignes) =
            images::a_faire(&paths, &classeur.code, source, &telechargeur)?;
        if cibles.is_empty() {
            continue;
        }
        total_manquantes += cibles.len();
        println!(
            "{} — {lignes} ligne(s), {deja} image(s) présente(s), {} manquante(s)",
            classeur.code,
            cibles.len()
        );
        for cible in cibles.iter().take(5) {
            println!("     {}", cible.url_primaire);
        }
        if cibles.len() > 5 {
            println!("     … et {} autre(s)", cibles.len() - 5);
        }

        if telecharger {
            let issue = images::passe(&paths, &client, &classeur.code, source, |faites, total| {
                if faites % 10 == 0 || faites == total {
                    println!("     {faites}/{total}");
                }
            })
            .await?;
            println!(
                "  {} téléchargée(s), {} indisponible(s)",
                issue.bilan.reussies, issue.bilan.echecs
            );
            bilan_total.reussies += issue.bilan.reussies;
            bilan_total.echecs += issue.bilan.echecs;
        }
        println!();
    }

    if total_manquantes == 0 {
        println!("Toutes les images sont présentes.");
    } else if telecharger {
        println!(
            "{} téléchargée(s), {} indisponible(s)",
            bilan_total.reussies, bilan_total.echecs
        );
    } else {
        println!("{total_manquantes} image(s) manquante(s).");
        println!("Relancer avec --telecharger pour les récupérer.");
    }
    Ok(true)
}

/// `doublons` — retire les lignes que la passe artworks a insérées à tort.
///
/// Sans `--corriger`, la commande **ne supprime rien**. Vu ce qu'elle retire
/// — 751 lignes sur la V1.0.4 — c'est la forme par défaut qui s'impose.
/// `anomalies` — les artworks manquants d'un classeur.
///
/// Trois gestes, dans l'ordre où ils se pensent : **scanner** relit
/// `cardinfo.db` et remplit la table ; sans `--corriger`, la commande ne fait
/// que dire ce qu'elle ferait ; avec, elle écrit dans les classeurs.
fn cmd_anomalies(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let scanner = args.iter().any(|a| a == "--scanner");
    let corriger = args.iter().any(|a| a == "--corriger");
    let detail = args.iter().any(|a| a == "--detail");
    let seul = args
        .iter()
        .position(|a| a == "--classeur")
        .and_then(|i| args.get(i + 1))
        .map(|c| c.to_uppercase());

    let paths = Paths::depuis_racine(installation);
    println!("Installation : {}", installation.display());
    println!(
        "Mode         : {}",
        if corriger {
            "ÉCRITURE dans les classeurs"
        } else {
            "lecture seule — rien ne sera modifié"
        }
    );
    println!();

    if scanner {
        let bilan = anomalies::scanner(&paths)?;
        println!(
            "Scan : {} détectée(s), {} nouvelle(s), {} retirée(s) — {} en base",
            bilan.detectees, bilan.ajoutees, bilan.retirees, bilan.total
        );
        println!();
    }

    let liste = anomalies::lire(&paths, seul.as_deref())?;
    if liste.is_empty() {
        println!("Aucune anomalie connue. Lancez avec --scanner pour en chercher.");
        return Ok(true);
    }

    let mut par_classeur: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for a in &liste {
        let e = par_classeur.entry(a.set_code_prefix.as_str()).or_default();
        e.0 += 1;
        if a.corrige {
            e.1 += 1;
        }
    }
    for (classeur, (total, corrigees)) in &par_classeur {
        println!("{classeur:10} {total:4} anomalie(s), {corrigees} déjà corrigée(s)");
        if detail {
            for a in liste.iter().filter(|a| a.set_code_prefix == *classeur) {
                println!(
                    "  {}{} {} · art {} · {}",
                    if a.corrige { "✓ " } else { "  " },
                    a.missing_set_code,
                    a.missing_set_rarity,
                    a.art_index,
                    a.nom
                );
            }
        }
    }
    println!();

    if !corriger {
        let restantes = liste.iter().filter(|a| !a.corrige).count();
        println!(
            "{} anomalie(s) à corriger. Relancez avec --corriger.",
            restantes
        );
        return Ok(true);
    }

    let mut ajoutees = 0_usize;
    let mut deja = 0_usize;
    let mut sans_temoin = 0_usize;
    let mut touches: BTreeSet<String> = BTreeSet::new();
    for a in &liste {
        match anomalies::corriger(&paths, a)? {
            anomalies::Correction::Ajoutee { classeur, .. } => {
                ajoutees += 1;
                touches.insert(classeur);
            }
            anomalies::Correction::DejaPresente => deja += 1,
            anomalies::Correction::SansTemoin | anomalies::Correction::ClasseurAbsent => {
                sans_temoin += 1;
            }
        }
    }
    println!(
        "{ajoutees} ligne(s) ajoutée(s) dans {} classeur(s) : {}",
        touches.len(),
        touches.into_iter().collect::<Vec<_>>().join(", ")
    );
    if deja > 0 {
        println!("{deja} déjà présente(s) — rien à faire.");
    }
    if sans_temoin > 0 {
        println!("{sans_temoin} sans ligne d'où hériter — non corrigée(s).");
    }
    Ok(true)
}

fn cmd_doublons(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let corriger = args.iter().any(|a| a == "--corriger");
    let seul = args
        .iter()
        .position(|a| a == "--classeur")
        .and_then(|i| args.get(i + 1))
        .map(|c| c.to_uppercase());

    let paths = Paths::depuis_racine(installation);
    let reference = Priorites::charger(paths.rarity_config());
    println!("Installation : {}", installation.display());
    println!(
        "Référence    : {} raretés dans rarity_config.json",
        reference.len()
    );
    if reference.is_empty() {
        anyhow::bail!(
            "rarity_config.json vide ou illisible — sans la liste des Options, \
             aucune ligne ne peut être déclarée canonique, et supprimer à l'aveugle \
             est hors de question"
        );
    }
    println!(
        "Mode         : {}",
        if corriger {
            "SUPPRESSION"
        } else {
            "analyse seule — rien ne sera supprimé"
        }
    );
    println!();

    let classeurs = accueil::lister(&paths, (3, 3));
    let mut total_suppressions = 0_usize;
    let mut total_bloquees = 0_usize;

    for classeur in &classeurs {
        if seul.as_deref().is_some_and(|c| c != classeur.code) {
            continue;
        }
        let db = paths.classeur_db(&classeur.code);
        if !db.is_file() {
            continue;
        }
        let mut conn = rusqlite::Connection::open(&db)?;
        let rapport = doublons::analyser(&conn, &reference)?;
        if rapport.vide() && rapport.bloquees.is_empty() && rapport.sans_temoin.is_empty() {
            continue;
        }

        println!(
            "{} — {} ligne(s) → {} après",
            classeur.code,
            rapport.lues,
            rapport.lues - rapport.suppressions.len()
        );
        for (libelle, n) in rapport.par_libelle() {
            println!("  {n:5}  {libelle}  →  supprimée, doublée par une ligne canonique");
        }
        for (libelle, n) in &rapport.sans_temoin {
            println!("  {n:5}  {libelle}  →  GARDÉE, elle ne double personne");
        }
        for b in &rapport.bloquees {
            println!(
                "  ATTENTION  {} « {} » rowid {} porte une quantité de {} — laissée en place",
                b.set_code, b.rarity, b.rowid, b.quantite
            );
        }
        total_suppressions += rapport.suppressions.len();
        total_bloquees += rapport.bloquees.len();

        if corriger && !rapport.vide() {
            let supprimees = doublons::appliquer(&mut conn, &rapport)?;
            println!("  {supprimees} ligne(s) supprimée(s)");
        }
        println!();
    }

    println!(
        "{} classeur(s), {total_suppressions} ligne(s) en trop, {total_bloquees} bloquée(s) par une quantité",
        classeurs.len()
    );
    if !corriger && total_suppressions > 0 {
        println!();
        println!("Relancer avec --corriger pour supprimer.");
        println!("À faire ensuite, dans cet ordre : `raretes --corriger`, puis `artworks`.");
    }
    Ok(true)
}

/// Une ligne de classeur, réduite à ce que la passe artworks peut changer.
type EtatLigne = (i64, String, String, i64, i64, String);

fn etat_lignes(conn: &rusqlite::Connection) -> anyhow::Result<Vec<EtatLigne>> {
    let mut requete = conn.prepare(
        "SELECT rowid, COALESCE(set_code, ''), COALESCE(rarity, ''), \
                COALESCE(extended_art, 0), COALESCE(card_image_id, 0), \
                COALESCE(card_image_uuid, '') \
         FROM cards ORDER BY rowid",
    )?;
    let lignes = requete
        .query_map([], |l| {
            Ok((
                l.get(0)?,
                l.get(1)?,
                l.get(2)?,
                l.get(3)?,
                l.get(4)?,
                l.get(5)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(lignes)
}

/// Dit, ligne par ligne, ce que la passe a changé.
///
/// Trois catégories, et c'est la troisième qui compte :
/// - **créée** : une ligne de variante que le classeur n'avait pas ;
/// - **illustration posée** : une ligne qui n'en avait pas de Yugipedia ;
/// - **illustration REMPLACÉE** : une ligne qui en avait déjà une autre. Sur un
///   classeur fraîchement dédoublonné, cette catégorie doit rester vide.
fn detailler(conn: &rusqlite::Connection, avant: &[EtatLigne]) -> anyhow::Result<()> {
    use std::collections::HashMap;

    let apres = etat_lignes(conn)?;
    let index: HashMap<i64, &EtatLigne> = avant.iter().map(|l| (l.0, l)).collect();

    let mut creees = Vec::new();
    let mut posees = Vec::new();
    let mut remplacees = Vec::new();

    for ligne in &apres {
        let (rowid, set_code, rarity, ext, image, _uuid) = ligne;
        match index.get(rowid) {
            None => creees.push(ligne),
            Some(vieille) if vieille.4 != *image => {
                // Un identifiant négatif désigne un artwork Yugipedia.
                if vieille.4 < 0 {
                    remplacees.push((ligne, vieille.4));
                } else {
                    posees.push(ligne);
                }
            }
            Some(vieille) if vieille.3 != *ext => posees.push(ligne),
            Some(_) => {}
        }
        let _ = (set_code, rarity);
    }

    println!();
    println!("  ── détail ──");
    println!("  lignes créées                {}", creees.len());
    for l in creees.iter().take(20) {
        println!(
            "     {} {} {}  image {}",
            l.1,
            if l.3 == 1 {
                "[Overframe]"
            } else {
                "[normal]  "
            },
            l.2,
            l.4
        );
    }
    if creees.len() > 20 {
        println!("     … et {} autre(s)", creees.len() - 20);
    }

    println!("  illustrations posées         {}", posees.len());
    let mut par_numero: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for l in &posees {
        *par_numero.entry(l.1.as_str()).or_insert(0) += 1;
    }
    for (numero, n) in &par_numero {
        println!("     {numero}  {n} ligne(s)");
    }

    println!("  illustrations REMPLACÉES     {}", remplacees.len());
    for (l, ancienne) in remplacees.iter().take(20) {
        println!("     {} {}  {} → {}", l.1, l.2, ancienne, l.4);
    }
    if remplacees.is_empty() {
        println!("     (aucune : rien d'existant n'a été écrasé)");
    }
    Ok(())
}

/// Retrouve la liste des Options depuis le chemin d'un classeur.
///
/// Un classeur vit en `<installation>/bdd/classeur_creer/<CODE>/<CODE>.db` ;
/// on remonte donc jusqu'à trouver un `bdd/rarity_config.json`. À défaut, une
/// table vide : la canonisation continue alors de fonctionner par la table
/// d'abréviations et le référentiel, elle perd seulement l'arbitrage des
/// orthographes.
fn raretes_pour_classeur(classeur: &Path) -> Priorites {
    let mut dossier = classeur.parent();
    while let Some(d) = dossier {
        let candidat = d.join("bdd").join("rarity_config.json");
        if candidat.is_file() {
            return Priorites::charger(candidat);
        }
        dossier = d.parent();
    }
    Priorites::default()
}

fn cmd_comparer(reference: &Path, candidate: &Path) -> anyhow::Result<bool> {
    use ygo_db::init::TABLES_HORS_INIT;

    let a = connexion::ouvrir_lecture_seule(reference)
        .with_context(|| format!("ouverture de {}", reference.display()))?;
    let b = connexion::ouvrir_lecture_seule(candidate)
        .with_context(|| format!("ouverture de {}", candidate.display()))?;

    println!("Référence : {}", reference.display());
    println!("Candidate : {}", candidate.display());
    println!();

    let mut toutes: Vec<String> = tables_de(&a)?.into_iter().chain(tables_de(&b)?).collect();
    toutes.sort();
    toutes.dedup();

    println!(
        "{:<24} {:>10} {:>10}   écart",
        "table", "référence", "candidate"
    );
    println!("{}", "─".repeat(60));

    let mut ecarts_init: Vec<&str> = Vec::new();
    let mut hors_init_absentes: Vec<&str> = Vec::new();

    for table in &toutes {
        let nom = table.as_str();
        let hors_init = TABLES_HORS_INIT.contains(&nom);
        let na = compter(&a, nom);
        let nb = compter(&b, nom);

        let ecart = match (na, nb) {
            (Some(x), Some(y)) if x == y => "=".to_owned(),
            (Some(x), Some(y)) => {
                if !hors_init {
                    ecarts_init.push(nom);
                }
                format!("{:+}", y - x)
            }
            (Some(_), None) if hors_init => {
                // Une base fraîchement initialisée n'a pas ces tables : elles
                // sont créées par les fonctionnalités qui les possèdent.
                hors_init_absentes.push(nom);
                "hors init".to_owned()
            }
            (Some(_), None) => {
                ecarts_init.push(nom);
                "absente cand.".to_owned()
            }
            (None, Some(_)) => {
                if !hors_init {
                    ecarts_init.push(nom);
                }
                "absente réf.".to_owned()
            }
            (None, None) => "—".to_owned(),
        };

        let ta = na.map_or_else(|| "—".to_owned(), |n| n.to_string());
        let tb = nb.map_or_else(|| "—".to_owned(), |n| n.to_string());
        println!("{nom:<24} {ta:>10} {tb:>10}   {ecart}");
    }

    println!();
    if !hors_init_absentes.is_empty() {
        println!(
            "Hors périmètre : {} — créée(s) après l'initialisation, par la",
            hors_init_absentes.join(", ")
        );
        println!("détection d'anomalies, la passe Overframe et les artworks Yugipedia.");
    }

    // Un écart sur `set_prints` alors que la passe Overframe n'a pas tourné côté
    // candidate s'explique de lui-même : c'est elle qui ajoute ces lignes après
    // l'initialisation. On le signale, on ne le compte pas comme une divergence
    // — mais uniquement si c'est le SEUL écart, sans quoi on masquerait un vrai
    // problème derrière une explication commode.
    let overframe_manquant = hors_init_absentes.contains(&"overframe_sync");
    let ecart_prints_seul = ecarts_init == ["set_prints"] && overframe_manquant;

    if ecart_prints_seul {
        let delta = compter(&b, "set_prints").unwrap_or(0) - compter(&a, "set_prints").unwrap_or(0);
        println!();
        println!("Note : l'écart de {delta:+} sur `set_prints` correspond aux tirages ajoutés par");
        println!("la passe Overframe, qui n'a pas tourné sur la candidate — sa table de suivi");
        println!("`overframe_sync` y est absente. Ce n'est donc pas une divergence de");
        println!("l'initialisation, mais une fonctionnalité qui reste à porter.");
    }

    println!();
    let conclusion = if ecarts_init.is_empty() {
        "Conclusion : le schéma d'initialisation concorde intégralement."
    } else if ecart_prints_seul {
        "Conclusion : l'initialisation concorde ; seul subsiste l'apport de la passe Overframe."
    } else {
        "Conclusion : au moins une table du schéma d'initialisation diverge."
    };
    println!("{conclusion}");
    Ok(ecarts_init.is_empty() || ecart_prints_seul)
}

fn tables_de(conn: &rusqlite::Connection) -> anyhow::Result<Vec<String>> {
    let mut requete = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let noms = requete
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(noms)
}

fn compter(conn: &rusqlite::Connection, table: &str) -> Option<i64> {
    conn.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |r| {
        r.get(0)
    })
    .ok()
}

// ─────────────────────────────────────────────────────────────────────────────
// overframe — complétion des tirages Overframe
// ─────────────────────────────────────────────────────────────────────────────

/// Applique la passe Overframe à une `cardinfo.db`.
///
/// **Écrit dans la base indiquée** — sauf `--simuler`, qui déroule tout puis
/// annule la transaction. C'est la commande qui permet de vérifier, sur les
/// données réelles, que le portage produit les 36 tirages qui manquaient à la
/// base construite par le Rust.
async fn cmd_overframe(base: &Path, args: &[String]) -> anyhow::Result<bool> {
    let force = args.iter().any(|a| a == "--force");
    let simuler = args.iter().any(|a| a == "--simuler");

    if !base.is_file() {
        bail!("base introuvable : {}", base.display());
    }
    println!("Base      : {}", base.display());
    println!(
        "Mode      : {}{}",
        if force {
            "forcé (révision ignorée)"
        } else {
            "idempotent (révision respectée)"
        },
        if simuler { ", SIMULATION" } else { "" }
    );

    let client = ygo_sources::ClientHttp::new()?;
    let mut conn = rusqlite::Connection::open(base)?;
    let horodatage = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let tx = conn.transaction()?;

    let rapports = overframe::enrichir_whitelist(&tx, &client, force, &horodatage).await;

    let mut total_ajoutes = 0usize;
    let mut total_corriges = 0usize;
    let mut echec = false;
    println!();
    for rapport in &rapports {
        match &rapport.issue {
            Ok(overframe::Issue::Fait { bilan, revid }) => {
                total_ajoutes += bilan.ajoutes;
                total_corriges += bilan.corriges;
                println!(
                    "  {:9} +{} tirage(s), {} drapeau(x) corrigé(s)  (révision {revid})",
                    rapport.prefixe, bilan.ajoutes, bilan.corriges
                );
            }
            Ok(overframe::Issue::DejaAJour { revid }) => {
                println!(
                    "  {:9} déjà à jour (révision {revid}) — relancer avec --force pour réappliquer",
                    rapport.prefixe
                );
            }
            Ok(overframe::Issue::AucunOverframe { revid }) => {
                println!(
                    "  {:9} aucun tirage Overframe déclaré (révision {revid})",
                    rapport.prefixe
                );
            }
            Ok(overframe::Issue::PageIntrouvable) => {
                println!("  {:9} aucune page « Set Card Lists »", rapport.prefixe);
            }
            Ok(overframe::Issue::AbsentCardinfo) => {
                println!("  {:9} absent de cette base", rapport.prefixe);
            }
            Err(e) => {
                echec = true;
                println!("  {:9} ÉCHEC — {e}", rapport.prefixe);
            }
        }
    }

    if simuler {
        tx.rollback()?;
        println!("\nSimulation : rien n'a été écrit.");
    } else {
        tx.commit()?;
    }
    println!("\nTotal : +{total_ajoutes} tirage(s), {total_corriges} drapeau(x) corrigé(s).");
    Ok(!echec)
}

// ─────────────────────────────────────────────────────────────────────────────
// creer — la création complète d'un classeur
// ─────────────────────────────────────────────────────────────────────────────

/// Crée le classeur d'un set dans l'installation indiquée.
///
/// C'est le `create_classeur` du Python : cascade local/API, écriture, puis
/// passe artworks. Un classeur déjà peuplé n'est jamais retouché.
async fn cmd_creer(installation: &Path, code: &str, args: &[String]) -> anyhow::Result<bool> {
    let sans_artworks = args.iter().any(|a| a == "--sans-artworks");
    let paths = Paths::depuis_racine(installation);
    let base = paths.cardinfo_db();
    if !base.is_file() {
        bail!("cardinfo.db introuvable : {}", base.display());
    }
    let code = code.trim().to_uppercase();
    println!("Installation : {}", installation.display());
    println!("Classeur     : {code}");
    if sans_artworks {
        println!("Artworks     : passe désactivée");
    }

    let client = ygo_sources::ClientHttp::new()?;
    let issue = creation::creer(
        &paths,
        &client,
        &code,
        !sans_artworks,
        &creation::Greffons::default(),
    )
    .await?;

    println!();
    match issue {
        creation::Issue::DejaExistant => {
            println!("  Le classeur existe déjà et contient des cartes — rien n'a été touché.");
        }
        creation::Issue::Cree {
            source,
            lignes,
            artworks,
            raretes: bilan_raretes,
        } => {
            println!(
                "  {lignes} ligne(s) écrite(s) dans {}",
                paths.classeur_db(&code).display()
            );
            println!(
                "  source           {}",
                match source {
                    creation::Source::Local => "cardinfo.db",
                    creation::Source::Api => "YGOPRODeck",
                    creation::Source::LocalApresEchecApi =>
                        "cardinfo.db — APRÈS ÉCHEC de YGOPRODeck, données possiblement partielles",
                    creation::Source::Yugipedia =>
                        "Set list Yugipedia — set OCG absent de la base et d'YGOPRODeck",
                }
            );
            match artworks {
                creation::Artworks::Faite(bilan) => {
                    println!(
                        "  artworks         {} illustration(s), {} tirage(s) ajouté(s), \
                         {} drapeau(x), {} numéro(s) absent(s)",
                        bilan.illustrations, bilan.ajoutes, bilan.flags, bilan.absents
                    );
                }
                creation::Artworks::Ignoree(raison) => {
                    println!("  artworks         IGNORÉE — {raison}");
                    println!(
                        "                   (le classeur est créé ; relancez `artworks` plus tard)"
                    );
                }
                creation::Artworks::NonDemandee => {}
            }
            if bilan_raretes.corrigees > 0 {
                println!(
                    "  raretés          {} libellé(s) ramené(s) à la forme des Options",
                    bilan_raretes.corrigees
                );
            }
            for (libelle, n) in &bilan_raretes.inconnues {
                println!(
                    "  raretés          {n} ligne(s) « {libelle} » — non reconnu, laissé tel quel"
                );
            }
        }
    }
    Ok(true)
}

// ─────────────────────────────────────────────────────────────────────────────
// artworks — alignement d'un classeur sur la Set list
// ─────────────────────────────────────────────────────────────────────────────

/// Exécute la passe artworks sur le classeur indiqué.
///
/// Cette commande ÉCRIT dans le classeur. `--simuler` annule la transaction à
/// la fin : le compte rendu est le vrai, la base est intacte.
async fn cmd_artworks(classeur: &Path, args: &[String]) -> anyhow::Result<bool> {
    let simuler = args.iter().any(|a| a == "--simuler");
    let langue = args
        .iter()
        .position(|a| a == "--langue")
        .and_then(|i| args.get(i + 1))
        .map(|l| l.to_uppercase())
        .unwrap_or_default();

    if !classeur.is_file() {
        bail!("classeur introuvable : {}", classeur.display());
    }
    println!("Classeur : {}", classeur.display());
    if !langue.is_empty() {
        println!("Langue   : {langue} (forcée)");
    }
    if simuler {
        println!("Mode     : SIMULATION — rien ne sera écrit");
    }

    let detail = args.iter().any(|a| a == "--detail");

    let client = ygo_sources::ClientHttp::new()?;
    let mut conn = rusqlite::Connection::open(classeur)?;
    let tx = conn.transaction()?;

    // L'état d'avant, pour dire ligne par ligne ce que la passe a changé.
    // Sans ça, un bilan chiffré laisse la question ouverte : « 49
    // illustrations pour 14 lignes créées » ne dit pas sur QUOI les 35 autres
    // se posent, et une illustration de variante posée sur la ligne du tirage
    // normal serait une régression invisible au décompte.
    let avant = if detail {
        etat_lignes(&tx)?
    } else {
        Vec::new()
    };

    let raretes = raretes_pour_classeur(classeur);
    println!(
        "Raretés  : {} entrée(s) dans rarity_config.json",
        raretes.len()
    );
    let issue = artworks::passe(&tx, &client, &langue, &raretes).await?;
    println!();
    let succes = match &issue {
        artworks::Issue::Fait {
            bilan,
            revid,
            titre,
            replis,
        } => {
            println!("  page             {titre}");
            match revid {
                Some(r) => println!("  révision         {r}"),
                None => println!("  révision         inconnue"),
            }
            println!("  tirages ajoutés  {}", bilan.ajoutes);
            println!("  illustrations    {}", bilan.illustrations);
            println!("  drapeaux montés  {}", bilan.flags);
            println!(
                "  images réutilisées d'une autre rareté  {}",
                bilan.reutilisees
            );
            println!("  numéros absents du classeur            {}", bilan.absents);
            println!("  images de repli (lignes sans image)    {replis}");
            if detail {
                detailler(&tx, &avant)?;
            }
            if bilan.illustrations == 0 && bilan.ajoutes == 0 && bilan.flags == 0 && *replis == 0 {
                println!(
                    "\n  Rien à faire — soit la passe a déjà tourné (les lignes servies\n  \
                     sont protégées), soit ce set n'a aucune variante d'illustration."
                );
            }
            true
        }
        artworks::Issue::ClasseurVide => {
            println!("  Classeur vide ou sans nom de set — rien à aligner.");
            true
        }
        artworks::Issue::PageIntrouvable => {
            println!("  Aucune page « Set Card Lists » pour ce set.");
            false
        }
        artworks::Issue::StructureSterile { titre } => {
            println!("  {titre} — aucun tirage exploitable dans la page.");
            false
        }
    };

    if simuler {
        tx.rollback()?;
        println!("\nSimulation : rien n'a été écrit.");
    } else {
        tx.commit()?;
    }
    Ok(succes)
}

// ─────────────────────────────────────────────────────────────────────────────
// classeur — construction des lignes depuis cardinfo.db
// ─────────────────────────────────────────────────────────────────────────────

/// Construit les lignes d'un classeur et rend compte de la décision.
///
/// Aucune requête réseau : c'est le chemin local, celui que l'application tente
/// toujours en premier. Sert à comparer, sur les données réelles, ce que le
/// portage produit à ce que produit la V1.0.4.
fn cmd_classeur(installation: &Path, code: &str, args: &[String]) -> anyhow::Result<bool> {
    let code = code.trim().to_uppercase();
    let paths = Paths::depuis_racine(installation);
    let base = paths.cardinfo_db();
    if !base.is_file() {
        bail!("cardinfo.db introuvable : {}", base.display());
    }
    println!("Base     : {}", base.display());
    println!("Classeur : {code}");

    let conn = connexion::ouvrir_lecture_seule(&base)?;
    let lignes = match creation::construire_lignes_locales(&conn, &code) {
        Ok(lignes) => lignes,
        Err(e) => {
            println!("\nConstruction locale impossible : {e}");
            println!(
                "Décision : {:?}",
                creation::decider(false, &code, Err(e.to_string()))
            );
            return Ok(false);
        }
    };

    let verdict = creation::locales_semblent_incompletes(&lignes);
    let overframe = lignes.iter().filter(|l| l.extended_art != 0).count();
    println!("\n{} ligne(s)", lignes.len());
    println!(
        "  {} carte(s) distincte(s), moyenne {:.2} rareté(s)/carte{}",
        verdict.cartes_uniques,
        verdict.moyenne,
        if verdict.suspect {
            "  — SOUS LE SEUIL, l'application basculerait sur YGOPRODeck"
        } else {
            ""
        }
    );
    if overframe > 0 {
        println!("  {overframe} tirage(s) Overframe");
    }
    println!(
        "  décision : {:?}",
        creation::decider(false, &code, Ok(&lignes))
    );

    println!("\nPremières lignes :");
    for l in lignes.iter().take(5) {
        let nom = if l.name.is_empty() {
            &l.name_fr
        } else {
            &l.name
        };
        println!(
            "  {:>4}  {:14} {:24} {nom}",
            l.sort_order, l.set_code, l.rarity
        );
    }

    if let Some(i) = args.iter().position(|a| a == "--ecrire") {
        let dest = PathBuf::from(args.get(i + 1).context("chemin de destination attendu")?);
        let n = creation::ecrire_classeur(&dest, &lignes, &ygo_app::classeur::Ecarts::default())?;
        println!("\n{n} ligne(s) écrite(s) dans {}", dest.display());
    }
    Ok(true)
}

// ─────────────────────────────────────────────────────────────────────────────
// importer / exporter / inventaire
// ─────────────────────────────────────────────────────────────────────────────

/// `envies` : les listes d'envies Cardmarket des cartes manquantes
/// (`ygo_app::envies`) — le banc de l'écran « Listes d'envies », sans écran.
///
/// Sans `--classeur`, tous les classeurs, comme l'accueil ; avec, ceux-là
/// seulement (l'option se répète). Une liste par classeur ; `--par-rarete`,
/// une par rareté dans chaque classeur. `--sortie` écrit un fichier `.txt`
/// par liste à créer sur Cardmarket — 150 entrées au plus chacun —, nommé
/// comme elle.
fn cmd_envies(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    use ygo_app::cardmarket::euros;
    use ygo_app::envies;

    let paths = Paths::depuis_racine(installation);
    let mut codes: Vec<String> = args
        .windows(2)
        .filter(|p| p.first().is_some_and(|a| a == "--classeur"))
        .filter_map(|p| p.get(1).map(|c| c.trim().to_uppercase()))
        .collect();
    if codes.is_empty() {
        codes = paths.classeurs_existants();
    }
    let texte = args.iter().any(|a| a == "--texte");
    let sortie = valeur(args, "--sortie").map(PathBuf::from);

    let regroupement = if args.iter().any(|a| a == "--par-rarete") {
        envies::Regroupement::ParRarete
    } else {
        envies::Regroupement::ParClasseur
    };

    let Some(e) = envies::preparer(&paths, &codes, regroupement)? else {
        println!("Pas d'index Cardmarket ou de base des cartes : lancez d'abord `cardmarket --telecharger`.");
        return Ok(false);
    };
    println!(
        "{} classeur(s) · {} carte(s) manquante(s) · {} à coller en {} entrée(s), {} liste(s) Cardmarket · {} à vérifier · prix du {}",
        e.classeurs.len(),
        e.manquantes(),
        e.cartes(),
        e.entrees(),
        e.listes(),
        e.a_verifier.len(),
        e.prix_du
    );
    for code in &e.illisibles {
        println!("  illisible : {code}");
    }
    if let Some(dossier) = &sortie {
        std::fs::create_dir_all(dossier)
            .with_context(|| format!("dossier {} non créé", dossier.display()))?;
    }
    for groupe in &e.groupes {
        let prix = groupe.extremes().map_or_else(
            || "aucun prix".to_owned(),
            |(bas, haut)| format!("de {} à {}", euros(bas.into()), euros(haut.into())),
        );
        println!(
            "{} · langue « {} » · {} carte(s) en {} entrée(s) · {prix} · ≈ {}{}",
            groupe.nom,
            groupe.langue.libelle(),
            groupe.cartes(),
            groupe.entrees.len(),
            euros(groupe.valeur()),
            match groupe.sans_prix() {
                0 => String::new(),
                n => format!(" · {n} sans prix"),
            }
        );
        for (i, tranche) in groupe.tranches().enumerate() {
            let nom = groupe.nom_de_tranche(i);
            if groupe.listes() > 1 {
                println!(
                    "  liste Cardmarket « {nom} » : {} / {} entrées",
                    tranche.len(),
                    envies::ENTREES_PAR_LISTE
                );
            }
            if let Some(dossier) = &sortie {
                let fichier = dossier.join(nom_de_fichier_d_envies(&nom));
                std::fs::write(&fichier, envies::texte_de(tranche))
                    .with_context(|| format!("{} non écrit", fichier.display()))?;
                println!("  → {}", fichier.display());
            }
            if texte {
                print!("{}", envies::texte_de(tranche));
                if i + 1 < groupe.listes() {
                    println!(
                        "--- Cardmarket s'arrête ici ({} entrées) : la suite dans « {} » ---",
                        envies::ENTREES_PAR_LISTE,
                        groupe.nom_de_tranche(i + 1)
                    );
                }
            }
        }
    }
    if !e.a_verifier.is_empty() {
        println!("À vérifier :");
        for a in &e.a_verifier {
            println!(
                "  {:8} {:14} {:40} {} — {}",
                a.origine.classeur,
                a.origine.set_code,
                traquer(&a.origine.version, 40),
                traquer(&a.nom, 40),
                a.motif.explication()
            );
        }
    }
    Ok(true)
}

/// Le fichier d'une liste d'envies : son nom, sans les caractères que
/// Windows refuse, `.txt` — 70 caractères au plus, extension comprise.
fn nom_de_fichier_d_envies(nom: &str) -> String {
    let propre: String = nom
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            '·' => '-',
            c => c,
        })
        .collect();
    let propre: String = propre
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_")
        .chars()
        .take(66)
        .collect();
    format!("{propre}.txt")
}

/// L'argument qui suit `nom`, s'il existe.
fn valeur<'a>(args: &'a [String], nom: &str) -> Option<&'a String> {
    args.iter()
        .position(|a| a == nom)
        .and_then(|i| args.get(i + 1))
}

async fn cmd_importer(
    installation: &Path,
    fichier: &Path,
    args: &[String],
) -> anyhow::Result<bool> {
    let ecrire = args.iter().any(|a| a == "--ecrire");
    let creer_classeurs = args.iter().any(|a| a == "--creer-classeurs");
    let detail = args.iter().any(|a| a == "--detail");
    let seul = valeur(args, "--classeur").map(|c| c.to_uppercase());

    let paths = Paths::depuis_racine(installation);
    let lecture = ygo_app::scanflip::lire(fichier)?;
    println!("Installation : {}", installation.display());
    println!("Fichier      : {}", fichier.display());
    println!(
        "Mode         : {}",
        if ecrire {
            "ÉCRITURE"
        } else {
            "analyse seule — rien ne sera modifié"
        }
    );
    println!();

    let mut lignes = lecture.lignes;
    if let Some(code) = &seul {
        lignes.retain(|l| &l.extension == code);
    }
    println!("{} ligne(s) lue(s)", lignes.len());
    for i in &lecture.illisibles {
        println!("  ligne {} illisible : {}", i.numero, i.raison);
    }

    // Créer AVANT d'apparier : un classeur absent fait refuser toutes ses
    // lignes, et le créer ensuite obligerait à tout recommencer.
    let manquants = ygo_app::import::classeurs_manquants(&paths, &lignes);
    if !manquants.is_empty() {
        println!(
            "\n{} classeur(s) du CSV absent(s) de l'installation : {}",
            manquants.len(),
            manquants.join(", ")
        );
        if creer_classeurs {
            anyhow::ensure!(
                ecrire,
                "--creer-classeurs écrit dans l'installation : ajoutez --ecrire"
            );
            let client = ygo_sources::ClientHttp::new()?;
            for code in &manquants {
                print!("  {code} … ");
                use std::io::Write as _;
                std::io::stdout().flush().ok();
                match ygo_app::creation::creer(
                    &paths,
                    &client,
                    code,
                    true,
                    &ygo_app::creation::Greffons::default(),
                )
                .await
                {
                    Ok(ygo_app::creation::Issue::Cree { lignes, .. }) => {
                        println!("créé, {lignes} ligne(s)");
                    }
                    Ok(ygo_app::creation::Issue::DejaExistant) => println!("existait déjà"),
                    Err(e) => println!("ÉCHEC : {e}"),
                }
            }
        } else {
            println!("  (relancez avec --creer-classeurs --ecrire pour les créer)");
        }
        println!();
    }

    let bases = ygo_app::import::bases_pour(&paths, &lignes);
    let rapport = ygo_app::import::planifier(&lignes, &bases);

    println!(
        "{} appariée(s), {} refusée(s) — {} ligne(s) de classeur à écrire",
        rapport.appariees(),
        rapport.refusees.len(),
        rapport.ecritures.len()
    );
    if lecture.application {
        println!("Format Application : rareté exacte et illustration comparées.");
    }
    for r in &rapport.resolues {
        let motif = match r.motif {
            ygo_app::import::Motif::SousJeu => "lettre de sous-jeu retrouvée par le nom",
            ygo_app::import::Motif::LangueDuClasseur => "langue du classeur, confirmée par le nom",
        };
        if detail || r.motif == ygo_app::import::Motif::LangueDuClasseur {
            println!(
                "  ligne {:4}  {} → {} · {} ({motif})",
                r.numero, r.code_csv, r.code_retenu, r.nom
            );
        }
    }
    if !rapport.redirigees.is_empty() {
        println!(
            "{} ligne(s) posée(s) d'après leur illustration, sur une autre ligne que leur N° Artwork",
            rapport.redirigees.len()
        );
    }

    if !rapport.refusees.is_empty() {
        println!("\nRefusées :");
        let mut par_cause: std::collections::BTreeMap<&str, Vec<&ygo_app::import::Refusee>> =
            std::collections::BTreeMap::new();
        for r in &rapport.refusees {
            par_cause.entry(r.refus.libelle()).or_default().push(r);
        }
        for (cause, lignes) in par_cause {
            println!("  {:5}  {cause}", lignes.len());
            if detail {
                for r in lignes {
                    println!(
                        "         ligne {:4}  {} {} artwork {} — {}",
                        r.numero, r.code, r.rarete, r.artwork, r.nom
                    );
                }
            }
        }
    }

    let avec_perte = rapport.fusions_avec_perte().count();
    if avec_perte > 0 {
        println!(
            "\n{avec_perte} fusion(s) effacent une information que la base ne sait pas garder :"
        );
        for f in rapport.fusions_avec_perte() {
            let mut quoi = Vec::new();
            if f.perte.langue {
                quoi.push("langue");
            }
            println!(
                "  {} {} — lignes {:?} sur une seule ligne de base ({})",
                f.classeur,
                f.code,
                f.numeros,
                quoi.join(", ")
            );
        }
    }

    if ecrire {
        let bilan = ygo_app::import::appliquer(&paths, &rapport)?;
        println!(
            "\n{} ligne(s) écrite(s) dans {} classeur(s) : {}",
            bilan.ecrites,
            bilan.classeurs.len(),
            bilan.classeurs.join(", ")
        );
    } else {
        println!("\nRien n'a été modifié. Relancez avec --ecrire pour appliquer.");
    }
    Ok(true)
}

fn cmd_exporter(installation: &Path, fichier: &Path, args: &[String]) -> anyhow::Result<bool> {
    let langue = if args.iter().any(|a| a == "--anglais") {
        ygo_app::export::Langue::Anglais
    } else {
        ygo_app::export::Langue::Francais
    };
    let format = if args.iter().any(|a| a == "--application") {
        ygo_app::export::Format::Application
    } else {
        ygo_app::export::Format::Scanflip
    };
    let seul = valeur(args, "--classeur").map(|c| c.to_uppercase());

    let paths = Paths::depuis_racine(installation);
    let mut classeurs = paths.classeurs_existants();
    if let Some(code) = &seul {
        classeurs.retain(|c| c == code);
        anyhow::ensure!(!classeurs.is_empty(), "classeur {code} introuvable");
    }
    let export = ygo_app::export::preparer(&paths, &classeurs, format, langue)?;
    ygo_app::scanflip::ecrire(fichier, &export.lignes)?;
    let bilan = export.bilan;

    println!(
        "{} ligne(s), {} exemplaire(s), {} classeur(s), format {} → {}",
        bilan.lignes,
        bilan.exemplaires,
        classeurs.len() - bilan.ecartes.len(),
        format.libelle(),
        fichier.display()
    );
    if !bilan.ecartes.is_empty() {
        println!(
            "{} classeur(s) OCG non exporté(s) : {} — Scanflip ne connaît pas l'OCG.\n\
             --application les exporte, pour une autre installation.",
            bilan.ecartes.len(),
            bilan.ecartes.join(", ")
        );
    }
    if !bilan.ocg.is_empty() {
        println!(
            "{} classeur(s) OCG inclus : {} — codes natifs, langue de la carte.",
            bilan.ocg.len(),
            bilan.ocg.join(", ")
        );
    }
    if !bilan.raretes_refusees.is_empty() {
        println!(
            "ATTENTION — {} rareté(s) hors des règles d'import de Scanflip : {}.\n\
             Ces lignes seront rejetées à l'arrivée.",
            bilan.raretes_refusees.len(),
            bilan.raretes_refusees.join(", ")
        );
    }
    if bilan.sans_etat > 0 {
        println!(
            "{} ligne(s) sortent sans état — aucune colonne d\'édition remplie.\n\
             Pour le renseigner en masse : ygo-cli etat <installation> NM --sans-etat --ecrire",
            bilan.sans_etat
        );
    }
    Ok(true)
}

fn cmd_inventaire(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let paths = Paths::depuis_racine(installation);
    let filtre = ygo_app::inventaire::Filtre {
        nom: valeur(args, "--nom").cloned().unwrap_or_default(),
        code: valeur(args, "--code").cloned().unwrap_or_default(),
        rarete: valeur(args, "--rarete").cloned().unwrap_or_default(),
        set_nom: String::new(),
        classeur: valeur(args, "--classeur")
            .map(|c| c.to_uppercase())
            .unwrap_or_default(),
        qualite: if args.iter().any(|a| a == "--sans-etat") {
            ygo_app::inventaire::Filtre::SANS_QUALITE.to_owned()
        } else {
            valeur(args, "--qualite").cloned().unwrap_or_default()
        },
        sous_playset: args.iter().any(|a| a == "--sous-playset"),
    };

    let debut = std::time::Instant::now();
    let mut cartes = ygo_app::inventaire::lister(&paths);
    let lecture = debut.elapsed();
    ygo_app::inventaire::trier(&mut cartes, ygo_app::inventaire::Colonne::Nom, false, true);
    let vues = ygo_app::inventaire::filtrer(&cartes, &filtre, true);
    let t = ygo_app::inventaire::totaux(&vues);

    println!("Installation : {}", installation.display());
    println!(
        "{} ligne(s) possédée(s) lues en {lecture:?}{}",
        cartes.len(),
        if filtre.actif() {
            format!(" — {} après filtre", vues.len())
        } else {
            String::new()
        }
    );
    println!(
        "{} exemplaire(s) · {} playset(s) complet(s) · {} en surplus",
        t.exemplaires, t.playsets, t.surplus
    );
    println!();
    for c in vues.iter().take(200) {
        let variante = if c.variantes > 1 {
            format!(" [art {}/{}]", c.variante, c.variantes)
        } else {
            String::new()
        };
        println!(
            "  {:<14} {:<28} {:<28} ×{:<3} {:<3} {}{}",
            c.set_code,
            traquer(c.nom_affiche(true), 28),
            traquer(&c.rarete, 28),
            c.quantite,
            c.qualite,
            c.classeur,
            variante
        );
    }
    if vues.len() > 200 {
        println!("  … et {} de plus", vues.len() - 200);
    }
    Ok(true)
}

/// Tronque une chaîne à `n` caractères — pas à `n` octets, sans quoi un
/// « é » coupé en deux ferait paniquer le formatage.
fn traquer(texte: &str, n: usize) -> String {
    if texte.chars().count() <= n {
        return texte.to_owned();
    }
    texte.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
}

fn cmd_etat(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let etat = args
        .get(1)
        .filter(|a| !a.starts_with("--"))
        .context("état attendu (NM, M, EX…) — passez \"\" pour effacer")?;
    let ecrire = args.iter().any(|a| a == "--ecrire");
    let edition = valeur(args, "--edition");

    let paths = Paths::depuis_racine(installation);
    let filtre = ygo_app::inventaire::Filtre {
        nom: valeur(args, "--nom").cloned().unwrap_or_default(),
        code: valeur(args, "--code").cloned().unwrap_or_default(),
        rarete: valeur(args, "--rarete").cloned().unwrap_or_default(),
        set_nom: String::new(),
        classeur: valeur(args, "--classeur")
            .map(|c| c.to_uppercase())
            .unwrap_or_default(),
        qualite: if args.iter().any(|a| a == "--sans-etat") {
            ygo_app::inventaire::Filtre::SANS_QUALITE.to_owned()
        } else {
            String::new()
        },
        sous_playset: false,
    };

    let cartes = ygo_app::inventaire::lister(&paths);
    let vues = ygo_app::inventaire::filtrer(&cartes, &filtre, true);
    let cibles: Vec<(String, i64)> = vues.iter().map(|c| (c.classeur.clone(), c.rowid)).collect();

    let mut par_classeur: std::collections::BTreeMap<&str, usize> =
        std::collections::BTreeMap::new();
    for c in &vues {
        *par_classeur.entry(c.classeur.as_str()).or_default() += 1;
    }

    println!("Installation : {}", installation.display());
    println!(
        "Mode         : {}",
        if ecrire {
            "ÉCRITURE"
        } else {
            "analyse seule — rien ne sera modifié"
        }
    );
    println!(
        "\n{} carte(s) visée(s) sur {} possédée(s) — état « {etat} »{}",
        cibles.len(),
        cartes.len(),
        edition.map_or_else(String::new, |e| format!(", édition « {e} »"))
    );
    for (classeur, n) in &par_classeur {
        println!("  {n:5}  {classeur}");
    }

    if cibles.is_empty() {
        println!("\nRien à faire.");
        return Ok(true);
    }
    if ecrire {
        let touchees = ygo_app::inventaire::definir_qualite(&paths, &cibles, etat)?;
        println!(
            "\n{} ligne(s) mise(s) à jour dans {}",
            touchees.lignes,
            touchees.classeurs.join(", ")
        );
        if let Some(e) = edition {
            let t = ygo_app::inventaire::definir_edition(&paths, &cibles, e)?;
            println!("{} ligne(s) ont reçu l\'édition « {e} »", t.lignes);
        }
    } else {
        println!("\nRien n\'a été modifié. Relancez avec --ecrire pour appliquer.");
    }
    Ok(true)
}

fn cmd_stats(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    let detail = args.iter().any(|a| a == "--raretes");
    let seul = valeur(args, "--classeur").map(|c| c.to_uppercase());

    let paths = Paths::depuis_racine(installation);
    let debut = std::time::Instant::now();
    let tous = ygo_app::statistiques::lister(&paths);
    let lecture = debut.elapsed();
    let classeurs: Vec<&ygo_app::statistiques::Classeur> = match &seul {
        Some(code) => tous.iter().filter(|c| &c.nom == code).collect(),
        None => tous.iter().collect(),
    };
    anyhow::ensure!(!classeurs.is_empty(), "aucun classeur à montrer");

    let vus: Vec<ygo_app::statistiques::Classeur> =
        classeurs.iter().map(|c| (*c).clone()).collect();
    let t = ygo_app::statistiques::totaux(&vus);

    println!("Installation : {}", installation.display());
    println!(
        "{} classeur(s) lus en {lecture:?} — {} carte(s), {} possédée(s) ({:.1} %), \
         {} classeur(s) complet(s)",
        t.classeurs,
        t.total,
        t.possedees,
        t.pourcentage(),
        t.complets
    );
    println!();

    for c in &vus {
        let jauge = jauge(c.pourcentage());
        println!(
            "  {:<9} {jauge} {:>5.1} %   {:>4} / {:<4} — il en manque {}",
            c.nom,
            c.pourcentage(),
            c.possedees,
            c.total,
            c.manquantes()
        );
        if detail {
            for r in &c.raretes {
                println!(
                    "      {:<30} {:>4} / {:<4} ({:>5.1} %)",
                    r.rarete,
                    r.possedees,
                    r.total,
                    r.pourcentage()
                );
            }
        }
    }

    if detail {
        println!("\n  Toutes raretés confondues :");
        for r in ygo_app::statistiques::raretes_cumulees(&vus) {
            println!(
                "      {:<30} {:>4} / {:<4} ({:>5.1} %)   il en manque {}",
                r.rarete,
                r.possedees,
                r.total,
                r.pourcentage(),
                r.manquantes()
            );
        }
    }
    Ok(true)
}

// ─────────────────────────────────────────────────────────────────────────────
// cardmarket
// ─────────────────────────────────────────────────────────────────────────────

/// Le lien et le prix Cardmarket de chaque ligne de classeur, et le bilan.
///
/// Sans `--telecharger`, aucune requête : on travaille sur les fichiers déjà
/// dans `bdd/cardmarket/` — c'est ce qui permet de rejouer le calcul sur des
/// fichiers figés.
async fn cmd_cardmarket(installation: &Path, args: &[String]) -> anyhow::Result<bool> {
    use ygo_app::cardmarket::{self as cm, Couverture, Demande};
    use ygo_core::cardmarket::{Region, Sens};

    let telecharger = args.iter().any(|a| a == "--telecharger");
    let forcer = args.iter().any(|a| a == "--forcer");
    let reconstruire = args.iter().any(|a| a == "--reconstruire");
    let detail = args.iter().any(|a| a == "--detail");
    let possedees_seules = args.iter().any(|a| a == "--possedees");
    let lourdes = args.iter().any(|a| a == "--valeur");
    let seul = valeur(args, "--classeur").map(|c| c.to_uppercase());
    let paths = Paths::depuis_racine(installation);
    println!("Installation : {}", installation.display());
    println!("Dossier      : {}", cm::dossier(&paths).display());

    if telecharger {
        let client = ygo_sources::ClientHttp::new()?;
        let bilan =
            ygo_sources::cardmarket::telecharger(&client, &cm::dossier(&paths), forcer).await?;
        for (fichier, issue) in &bilan.fichiers {
            println!("  {:28} {issue:?}", fichier.nom());
        }
    }
    let depart = std::time::Instant::now();
    let etat = cm::reconstruire_si_besoin(&paths, reconstruire)?;
    println!("Index        : {etat:?} ({:?})", depart.elapsed());
    let Some(index) = cm::charge(&paths) else {
        println!("Pas d'index : téléchargez d'abord les fichiers (--telecharger).");
        return Ok(false);
    };
    let i = &index.index;
    println!(
        "Extensions   : {} rapprochées, {} non rapprochées ; {} produits avec un prix ; prix du {}",
        i.extensions.len(),
        i.non_rapprochees,
        i.prix.len(),
        i.empreinte.prix
    );
    for region in [Region::Tcg, Region::Ocg] {
        let mut par_sens: BTreeMap<String, usize> = BTreeMap::new();
        for e in i.extensions.iter().filter(|e| e.region == region) {
            let cle = match e.sens {
                Sens::DansLOrdre => "dans l'ordre",
                Sens::Inverse => "à l'envers",
                Sens::Melange => "mélangée",
                Sens::Inconnu => "sans assez de prix",
            };
            *par_sens.entry(cle.to_owned()).or_default() += 1;
        }
        println!("  {region:?} : saisie {par_sens:?}");
    }
    if detail {
        for e in i.extensions.iter().filter(|e| e.sens == Sens::Inverse) {
            println!(
                "    à l'envers : {} {} ({:?}) témoins {:?}",
                e.id,
                e.libelle.as_deref().unwrap_or("?"),
                e.region,
                e.temoins
            );
        }
    }

    if !paths.cardinfo_db().is_file() {
        println!("cardinfo.db absente : pas de classeur à examiner.");
        return Ok(true);
    }
    let cardinfo = connexion::ouvrir_lecture_seule(paths.cardinfo_db())?;

    // `--code` : un numéro de la base, toutes ses raretés, sans classeur.
    if let Some(code) = valeur(args, "--code") {
        let mut q = cardinfo.prepare(
            "SELECT DISTINCT sp.rarity, sp.card_uuid, COALESCE(ct.name, '') \
             FROM set_prints sp LEFT JOIN card_texts ct \
               ON ct.card_uuid = sp.card_uuid AND ct.language = 'en' \
             WHERE sp.set_code = ?1 AND COALESCE(sp.rarity, '') <> '' ORDER BY sp.rarity",
        )?;
        let tirages = q
            .query_map([code], |l| {
                Ok((
                    l.get::<_, String>(0)?,
                    l.get::<_, String>(1)?,
                    l.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if tirages.is_empty() {
            println!("{code} : inconnu de cardinfo.db");
            return Ok(false);
        }
        let raretes: Vec<String> = tirages.iter().map(|(r, ..)| r.clone()).collect();
        for (rarete, uuid, nom) in &tirages {
            let offre = index.offre(
                &cardinfo,
                &Demande {
                    set_code: code,
                    rarete,
                    nom,
                    card_uuid: Some(uuid),
                    raretes: &raretes,
                },
            )?;
            println!(
                "{code} | {rarete} | {nom} | {} | {} | {} | {}",
                offre.url("fr"),
                offre.version.as_deref().unwrap_or("—"),
                offre
                    .prix_affiche()
                    .unwrap_or_else(|| "pas de prix".to_owned()),
                offre.raison.explication()
            );
        }
        return Ok(true);
    }
    println!();
    println!(
        "{:12} {:>6} {:>8} {:>9} {:>11} {:>10} {:>14} {:>9}",
        "classeur",
        "lignes",
        "directes",
        "supposées",
        "recherche+V",
        "recherche",
        "valeur",
        "sans prix"
    );
    let mut total = Couverture::default();
    let mut valeur_totale = cm::Valeur::default();
    // (montant, ligne) des possédées chiffrées, pour `--valeur`.
    let mut poids: Vec<(u64, String)> = Vec::new();
    for code in paths.classeurs_existants() {
        if seul.as_deref().is_some_and(|c| c != code) {
            continue;
        }
        let conn = connexion::ouvrir_lecture_seule(paths.classeur_db(&code))?;
        // Les mêmes offres que les fiches, et la valeur des possédées que
        // l'accueil affiche.
        let mut couverture = Couverture::default();
        let mut valeur = cm::Valeur::default();
        for l in cm::offres_du_classeur(&index, &cardinfo, &conn, false)? {
            let unitaire = l.offre.prix_unitaire();
            valeur.ajouter(l.quantite, unitaire);
            if let (true, Some(p), Ok(q)) = (lourdes, unitaire, u64::try_from(l.quantite)) {
                if q > 0 {
                    poids.push((
                        q.saturating_mul(u64::from(p)),
                        format!(
                            "{code:8} {:14} {:40} {:32} {q} × {} | {}",
                            l.set_code,
                            traquer(&l.version, 40),
                            traquer(&l.nom, 32),
                            cm::euros(p.into()),
                            l.offre
                                .prix_affiche()
                                .unwrap_or_else(|| "pas de prix".to_owned()),
                        ),
                    ));
                }
            }
            if possedees_seules && l.quantite <= 0 {
                continue;
            }
            let offre = &l.offre;
            couverture.compter(offre);
            total.compter(offre);
            if detail {
                println!(
                    "  {:14} {:44} {:36} {:>4} {} | {} | {}",
                    l.set_code,
                    traquer(&l.version, 44),
                    traquer(&l.nom, 36),
                    match offre.cible {
                        cm::Cible::Produit(_) => "page",
                        cm::Cible::Recherche { .. } => "rech",
                        cm::Cible::Numero(_) => "num",
                    },
                    offre.version.as_deref().unwrap_or("—"),
                    offre
                        .prix_affiche()
                        .unwrap_or_else(|| "pas de prix".to_owned()),
                    offre.raison.explication()
                );
                println!("      {}", offre.url("fr"));
            }
        }
        valeur_totale.cumuler(valeur);
        println!(
            "{:12} {:>6} {:>8} {:>9} {:>11} {:>10} {:>14} {:>9}",
            code,
            couverture.lignes,
            couverture.directes_sures,
            couverture.directes_supposees,
            couverture.recherches_avec_version,
            couverture.recherches,
            cm::euros(valeur.centimes),
            valeur.non_chiffres
        );
    }
    println!(
        "{:12} {:>6} {:>8} {:>9} {:>11} {:>10} {:>14} {:>9}",
        "TOTAL",
        total.lignes,
        total.directes_sures,
        total.directes_supposees,
        total.recherches_avec_version,
        total.recherches,
        cm::euros(valeur_totale.centimes),
        valeur_totale.non_chiffres
    );
    println!(
        "Valeur des possédées : {} pour {} exemplaire(s) chiffré(s) · {} sans prix sûr",
        cm::euros(valeur_totale.centimes),
        valeur_totale.chiffres,
        valeur_totale.non_chiffres
    );
    if lourdes {
        poids.sort_by_key(|p| std::cmp::Reverse(p.0));
        println!("Les lignes qui pèsent le plus :");
        for (montant, ligne) in poids.iter().take(30) {
            println!("  {:>12}  {ligne}", cm::euros(*montant));
        }
    }
    if total.lignes > 0 {
        let pct = |n: usize| 100.0 * n as f64 / total.lignes as f64;
        println!(
            "Lien direct : {:.1} % (dont supposé {:.1} %) · recherche avec version : {:.1} % · recherche seule : {:.1} %",
            pct(total.directes_sures + total.directes_supposees),
            pct(total.directes_supposees),
            pct(total.recherches_avec_version),
            pct(total.recherches)
        );
    }
    println!("Raisons : {:?}", total.raisons);
    Ok(true)
}

/// Une jauge de vingt caractères — les polices de terminal ont `█` et `░`.
fn jauge(pourcentage: f64) -> String {
    const LARGEUR: usize = 20;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let pleines = ((pourcentage / 100.0) * LARGEUR as f64)
        .round()
        .clamp(0.0, LARGEUR as f64) as usize;
    format!("[{}{}]", "█".repeat(pleines), "░".repeat(LARGEUR - pleines))
}

#[cfg(test)]
mod tests {
    use super::{nom_de_fichier_d_envies, place_du_numero};

    /// Une carte FR et sa jumelle EN ont la même place, quels que soient
    /// l'époque et le format du code.
    #[test]
    fn une_carte_fr_et_sa_jumelle_en_ont_la_meme_place() {
        assert_eq!(place_du_numero("RA05-FR136"), place_du_numero("RA05-EN136"));
        assert_eq!(place_du_numero("RA05-FR136").as_deref(), Some("RA05|136"));
        assert_eq!(place_du_numero("LDK2-FRK01"), place_du_numero("LDK2-ENK01"));
        assert_eq!(place_du_numero("LDK2-ENK01").as_deref(), Some("LDK2|K01"));
        assert_eq!(place_du_numero("LOB-F001"), place_du_numero("LOB-E001"));
        assert_eq!(place_du_numero("LOB-F001"), place_du_numero("LOB-001"));
        assert_ne!(place_du_numero("RA05-FR136"), place_du_numero("RA05-FR137"));
        assert_eq!(place_du_numero("PROMO"), None);
    }

    /// Le fichier d'une liste porte son nom, lisible sous Windows.
    #[test]
    fn le_fichier_d_une_liste_d_envies_porte_son_nom() {
        assert_eq!(nom_de_fichier_d_envies("LOCH-JP 1/2"), "LOCH-JP_1_2.txt");
        assert_eq!(
            nom_de_fichier_d_envies("RA02 · Secret Rare 2/3"),
            "RA02_-_Secret_Rare_2_3.txt"
        );
        assert!(nom_de_fichier_d_envies(&"X".repeat(200)).chars().count() <= 70);
    }
}
