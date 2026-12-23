// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Ouverture des bases et sérialisation des accès.
//!
//! Portage de `centralisation_dossier.sqlite_ctx()` et de son verrou par base
//! (`_db_lock`).
//!
//! # Ce que le compilateur impose déjà
//!
//! En Python, la sérialisation des accès à une même base est une **convention**
//! : un `RLock` par chemin de fichier, qu'il faut penser à prendre. Le
//! commentaire du code d'origine explique pourquoi il existe — plusieurs fils
//! ouvrant et fermant des connexions WAL sur la même base provoquaient une
//! violation d'accès au point de contrôle WAL déclenché par `close()`.
//!
//! En Rust, `rusqlite::Connection` n'est ni `Sync` ni partageable entre fils
//! sans protection : la règle R3 du cahier des charges (« une seule écriture à
//! la fois par base ») cesse d'être une discipline pour devenir une contrainte
//! de type. Reste à sérialiser les accès de connexions *distinctes* à un même
//! fichier — c'est le rôle de [`Bases`], qui reproduit le registre de verrous
//! du Python : un verrou par fichier, les bases différentes restant parallèles.
//!
//! # Une portée, une transaction
//!
//! [`Bases::avec_base`] reproduit le comportement du gestionnaire de contexte
//! Python : `commit` si la fermeture réussit, `rollback` si elle échoue. Le
//! compilateur garantit ici ce que le `try/except/finally` garantissait à la
//! main.
//!
//! # PRAGMA appliqués à chaque ouverture
//!
//! Repris tels quels, y compris leur tolérance à l'échec — sur un support en
//! lecture seule ou un partage réseau, WAL peut être refusé sans que ce soit
//! bloquant :
//!
//! | PRAGMA | Valeur | Raison |
//! |---|---|---|
//! | `busy_timeout` | `5000` | attendre 5 s la levée d'un verrou plutôt qu'échouer |
//! | `journal_mode` | `WAL` | lecteurs et écrivain ne se bloquent plus |
//! | `synchronous` | `NORMAL` | combiné recommandé avec WAL |
//! | `foreign_keys` | **`OFF`** | cf. ci-dessous |
//!
//! # Les clés étrangères sont désactivées — et c'est voulu
//!
//! Le schéma déclare des clés étrangères (`set_prints` vers `sets`, `cards`,
//! `card_images`…), mais elles ne sont **pas appliquées** en V1.0.4 : SQLite
//! les laisse inactives par défaut, et le module `sqlite3` de Python ne les
//! active pas.
//!
//! Ce n'est pas un détail de configuration. Les données YGOJSON contiennent de
//! vraies violations d'intégrité — des tirages qui référencent une carte
//! absente de `cards.json`. La V1.0.4 les insère sans broncher ; elles sont
//! donc dans la base que l'utilisateur possède aujourd'hui, et dans les
//! classeurs qui en dérivent.
//!
//! Or `rusqlite` compilé avec la caractéristique `bundled` construit SQLite
//! avec `SQLITE_DEFAULT_FOREIGN_KEYS=1` : les contraintes sont actives. Sans le
//! `PRAGMA` ci-dessous, l'initialisation **échoue** sur la première ligne
//! fautive — ce qu'elle a fait au premier essai réel du pipeline.
//!
//! Deux réponses possibles. Filtrer les lignes fautives donnerait une base plus
//! propre, mais **différente** de celle du Python : on perdrait l'oracle, et le
//! portage cesserait d'être vérifiable. On désactive donc les contraintes, on
//! reproduit, et l'assainissement rejoint le backlog d'après-bascule.
//!
//! # Une base venue d'ailleurs n'exécute rien — 2026-12-22
//!
//! Déclencheurs et vues sont coupés à toute ouverture, en écriture comme en
//! lecture, et une base dont une table porte une clause `ON CONFLICT` n'est
//! pas ouverte en écriture : un classeur repris d'un tiers est lu comme des
//! données, jamais comme du code. **Aucune ouverture ne doit donc passer par
//! `rusqlite::Connection::open`** hors des tests : [`ouvrir`], ou
//! [`ouvrir_directe`] pour ne pas passer en WAL.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rusqlite::config::DbConfig;
use rusqlite::{Connection, Transaction};

use crate::error::{DbError, Result};

/// Délai d'attente d'un verrou SQLite, en millisecondes.
pub const BUSY_TIMEOUT_MS: u32 = 5000;

/// Ouvre une base et applique les PRAGMA de la V1.0.4.
///
/// Le fichier — et les dossiers manquants — sont créés au besoin, comme
/// `sqlite3.connect()` suivi de `os.makedirs()`.
#[allow(clippy::disallowed_methods)] // C'est ici, et nulle part ailleurs.
pub fn ouvrir(chemin: impl AsRef<Path>) -> Result<Connection> {
    let chemin = chemin.as_ref();
    if let Some(parent) = chemin.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| DbError::io(parent, e))?;
        }
    }
    let conn = Connection::open(chemin).map_err(|e| DbError::sqlite(chemin, e))?;
    proteger(&conn).map_err(|e| DbError::sqlite(chemin, e))?;
    refuser_schema_piege(&conn, chemin)?;
    appliquer_pragmas(&conn);
    Ok(conn)
}

/// Ouvre un classeur en écriture **sans toucher à son mode de journal**.
///
/// Certaines passes ouvrent la base d'un classeur sans passer en WAL : la
/// création, qui vient d'écrire un fichier neuf, ou une passe qui traite tous
/// les classeurs et laisserait un `-wal` à côté de chacun. Elles appelaient
/// `Connection::open` directement et restaient en dehors des protections de
/// [`ouvrir`] ; elles passent désormais par ici.
///
/// Le fichier est créé s'il n'existe pas, comme avec `Connection::open`.
#[allow(clippy::disallowed_methods)] // C'est ici, et nulle part ailleurs.
pub fn ouvrir_directe(chemin: impl AsRef<Path>) -> Result<Connection> {
    let chemin = chemin.as_ref();
    let conn = Connection::open(chemin).map_err(|e| DbError::sqlite(chemin, e))?;
    proteger(&conn).map_err(|e| DbError::sqlite(chemin, e))?;
    refuser_schema_piege(&conn, chemin)?;
    Ok(conn)
}

/// Ouvre une base **en lecture seule**. Échoue si le fichier n'existe pas.
///
/// C'est le mode qu'utilise `ygo-cli` pour inspecter une installation Python :
/// on ne veut prendre aucun risque avec la base qui sert d'oracle.
#[allow(clippy::disallowed_methods)] // C'est ici, et nulle part ailleurs.
pub fn ouvrir_lecture_seule(chemin: impl AsRef<Path>) -> Result<Connection> {
    let chemin = chemin.as_ref();
    let conn = Connection::open_with_flags(
        chemin,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|e| DbError::sqlite(chemin, e))?;
    proteger(&conn).map_err(|e| DbError::sqlite(chemin, e))?;
    let _ = conn.busy_timeout(std::time::Duration::from_millis(u64::from(BUSY_TIMEOUT_MS)));
    Ok(conn)
}

/// Les fichiers que SQLite pose à côté d'une base ouverte.
pub const COMPAGNONS: [&str; 3] = ["-wal", "-shm", "-journal"];

/// Le chemin d'un de ces fichiers : `RA02.db` et `-wal` donnent `RA02.db-wal`.
#[must_use]
pub fn compagnon(base: &Path, suffixe: &str) -> PathBuf {
    let mut nom = base.as_os_str().to_owned();
    nom.push(suffixe);
    PathBuf::from(nom)
}

/// Copie une base telle qu'elle est **à cet instant**, en un seul fichier.
///
/// # Pourquoi pas une copie de fichiers — 2026-12-22
///
/// L'application garde ouvert le classeur qu'on regarde, et ses dernières
/// écritures vivent dans un `-wal` à côté du `.db`. Recopier les deux l'un après
/// l'autre suppose que rien ne s'écrive entre-temps, sans quoi ils ne vont plus
/// ensemble. SQLite lit la base sous un seul verrou, `-wal` compris.
///
/// Les `rowid` sont gardés : les exemplaires réglés à part y sont rattachés.
/// `VACUUM INTO` ne le promet pas.
///
/// Une destination existante est remplacée, avec ses [`COMPAGNONS`] : un vieux
/// `-wal` serait rejoué sur la copie neuve.
///
/// # Errors
///
/// Si la source ne se lit pas — abîmée, ou verrouillée plus de cinq secondes —,
/// ou si la destination ne s'écrit pas. Rien ne reste alors de la copie.
#[allow(clippy::disallowed_methods)] // C'est ici, et nulle part ailleurs.
pub fn copier(source: impl AsRef<Path>, destination: impl AsRef<Path>) -> Result<()> {
    use rusqlite::backup::{Backup, StepResult};

    let (source, destination) = (source.as_ref(), destination.as_ref());
    let depuis = ouvrir_lecture_seule(source)?;
    let effacer = || {
        let _ = std::fs::remove_file(destination);
        for suffixe in COMPAGNONS {
            let _ = std::fs::remove_file(compagnon(destination, suffixe));
        }
    };
    effacer();
    let copie = || -> rusqlite::Result<StepResult> {
        let mut vers = Connection::open(destination)?;
        // Une copie manquée se refait : attendre le disque à chaque page n'y
        // apporterait rien.
        let _ = vers.pragma_update(None, "journal_mode", "OFF");
        let _ = vers.pragma_update(None, "synchronous", "OFF");
        let copie = Backup::new(&depuis, &mut vers)?;
        copie.step(-1)
    };
    match copie() {
        Ok(StepResult::Done) => Ok(()),
        Ok(_) => {
            effacer();
            Err(DbError::BaseOccupee(source.to_path_buf()))
        }
        Err(e) => {
            effacer();
            Err(DbError::sqlite(source, e))
        }
    }
}

/// Ouvre une base en mémoire, PRAGMA compris — pour les tests.
pub fn en_memoire() -> Result<Connection> {
    let conn = Connection::open_in_memory()?;
    proteger(&conn)?;
    appliquer_pragmas(&conn);
    Ok(conn)
}

/// Retire à une base le pouvoir d'exécuter ce qu'elle contient.
///
/// # Pourquoi — audit du 2026-12-22
///
/// Une base SQLite n'est pas que des données : un **déclencheur** est du SQL
/// gardé dans le fichier, qui s'exécute quand l'application écrit. Un classeur
/// préparé par un tiers pouvait ainsi remettre à zéro les quantités qu'on y
/// saisissait ensuite, sans rien afficher.
///
/// L'application n'emploie ni déclencheur ni vue ; ils sont coupés sur toute
/// connexion, et le schéma est tenu pour suspect (`trusted_schema` ne suffit
/// pas seul : il ne touche pas aux déclencheurs).
///
/// Les clés étrangères sont coupées aussi, comme la V1.0.4 et pour la même
/// raison que ci-dessus : une clause `ON DELETE CASCADE` est une action gardée
/// dans le fichier.
fn proteger(conn: &Connection) -> rusqlite::Result<()> {
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_VIEW, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_TRUSTED_SCHEMA, false)?;
    conn.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, false)?;
    Ok(())
}

/// Refuse d'**écrire** dans une base dont une table porte une clause
/// `ON CONFLICT`.
///
/// Une colonne déclarée `UNIQUE ON CONFLICT REPLACE` fait effacer sans bruit
/// les autres lignes qui portent la même valeur : saisir la quantité 1 sur une
/// carte effacerait celles qui l'ont déjà. SQLite ne sait pas couper cette
/// clause, et l'application n'en écrit jamais — relevé sur les 24 classeurs et
/// la base de cartes réels le 2026-12-22. Le mot suffit à la reconnaître : un
/// commentaire glissé entre `ON` et `CONFLICT` ne le cache pas.
///
/// Une base illisible n'est pas jugée ici : la première requête de l'appelant
/// échouera, comme avant.
fn refuser_schema_piege(conn: &Connection, chemin: &Path) -> Result<()> {
    let trouvee: rusqlite::Result<String> = conn.query_row(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND sql LIKE '%conflict%' LIMIT 1",
        [],
        |ligne| ligne.get(0),
    );
    match trouvee {
        Ok(table) => Err(DbError::SchemaPiege {
            base: chemin.to_path_buf(),
            table,
        }),
        Err(_) => Ok(()),
    }
}

/// Applique les PRAGMA d'ouverture, en tolérant leur refus.
fn appliquer_pragmas(conn: &Connection) {
    let _ = conn.busy_timeout(std::time::Duration::from_millis(u64::from(BUSY_TIMEOUT_MS)));
    let _ = conn.pragma_update(None, "journal_mode", "WAL");
    let _ = conn.pragma_update(None, "synchronous", "NORMAL");
    // Iso-fonctionnel avec la V1.0.4 : voir la note du module. `rusqlite`
    // compilé en `bundled` active les clés étrangères par défaut, Python non.
    let _ = conn.pragma_update(None, "foreign_keys", "OFF");
}

/// Registre de verrous, un par fichier de base.
///
/// Portage de `centralisation_dossier._DB_LOCKS`. Deux bases différentes
/// restent accessibles en parallèle ; deux accès à la même base sont sérialisés.
///
/// Le registre est clonable et partageable entre fils : tous les clones voient
/// les mêmes verrous.
#[derive(Debug, Default, Clone)]
pub struct Bases {
    verrous: Arc<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>>,
}

impl Bases {
    /// Crée un registre vide.
    pub fn new() -> Self {
        Self::default()
    }

    /// Exécute une opération **en écriture** sur une base, sous verrou et dans
    /// une transaction unique.
    ///
    /// Équivalent de `with sqlite_ctx(db_path) as conn:` :
    ///
    /// - le verrou de ce fichier est pris pour toute la durée de l'appel ;
    /// - la base est ouverte, PRAGMA appliqués ;
    /// - une transaction est ouverte ;
    /// - elle est validée si la fermeture retourne `Ok`, annulée sinon ;
    /// - la connexion est refermée à la sortie, quoi qu'il arrive.
    ///
    /// ```
    /// # fn main() -> ygo_db::Result<()> {
    /// use ygo_db::connexion::Bases;
    /// use ygo_db::schema::{creer_tout, DDL_CLASSEUR};
    ///
    /// let dossier = std::env::temp_dir().join("ygo-doctest");
    /// std::fs::create_dir_all(&dossier).ok();
    /// let base = dossier.join("RA05.db");
    /// let _ = std::fs::remove_file(&base);
    ///
    /// let bases = Bases::new();
    /// bases.avec_base(&base, |tx| {
    ///     creer_tout(tx, DDL_CLASSEUR)?;
    ///     tx.execute("INSERT INTO meta (key, value) VALUES ('cols', '3')", [])?;
    ///     Ok(())
    /// })?;
    ///
    /// let n: i64 = bases.avec_base_lecture(&base, |c| {
    ///     Ok(c.query_row("SELECT count(*) FROM meta", [], |r| r.get(0))?)
    /// })?;
    /// assert_eq!(n, 1);
    /// # let _ = std::fs::remove_file(&base);
    /// # Ok(())
    /// # }
    /// ```
    pub fn avec_base<T, F>(&self, chemin: impl AsRef<Path>, operation: F) -> Result<T>
    where
        F: FnOnce(&Transaction<'_>) -> Result<T>,
    {
        let chemin = chemin.as_ref();
        let verrou = self.verrou_de(chemin)?;
        let _garde = verrou
            .lock()
            .map_err(|_| DbError::VerrouEmpoisonne(chemin.to_path_buf()))?;

        let mut conn = ouvrir(chemin)?;
        let tx = conn.transaction().map_err(|e| DbError::sqlite(chemin, e))?;
        match operation(&tx) {
            Ok(valeur) => {
                tx.commit().map_err(|e| DbError::sqlite(chemin, e))?;
                Ok(valeur)
            }
            Err(e) => {
                // `Transaction` annule d'elle-même à sa destruction ; on est
                // explicite pour que l'intention soit lisible.
                let _ = tx.rollback();
                Err(e)
            }
        }
    }

    /// Exécute une opération **en lecture** sur une base, sous verrou, sans
    /// ouvrir de transaction.
    pub fn avec_base_lecture<T, F>(&self, chemin: impl AsRef<Path>, operation: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        let chemin = chemin.as_ref();
        let verrou = self.verrou_de(chemin)?;
        let _garde = verrou
            .lock()
            .map_err(|_| DbError::VerrouEmpoisonne(chemin.to_path_buf()))?;

        let conn = ouvrir(chemin)?;
        operation(&conn)
    }

    /// Nombre de fichiers actuellement suivis — diagnostic.
    pub fn nb_bases_suivies(&self) -> usize {
        self.verrous.lock().map(|r| r.len()).unwrap_or(0)
    }

    fn verrou_de(&self, chemin: &Path) -> Result<Arc<Mutex<()>>> {
        let cle = normaliser_chemin(chemin);
        let mut registre = self
            .verrous
            .lock()
            .map_err(|_| DbError::VerrouEmpoisonne(cle.clone()))?;
        Ok(Arc::clone(registre.entry(cle).or_default()))
    }
}

/// Normalise un chemin pour servir de clé de verrou.
///
/// Équivalent de `os.path.normcase(os.path.abspath(path))` : sous Windows la
/// casse n'est pas significative — `BDD/Cardinfo.DB` et `bdd/cardinfo.db`
/// désignent le même fichier et doivent partager le même verrou.
///
/// `canonicalize` échoue si le fichier n'existe pas encore ; on retombe alors
/// sur une simple absolutisation, ce qui est le cas d'une base sur le point
/// d'être créée.
fn normaliser_chemin(chemin: &Path) -> PathBuf {
    let absolu = chemin
        .canonicalize()
        .or_else(|_| std::path::absolute(chemin))
        .unwrap_or_else(|_| chemin.to_path_buf());

    if cfg!(windows) {
        PathBuf::from(absolu.to_string_lossy().to_lowercase())
    } else {
        absolu
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;
    use crate::schema::{creer_tout, DDL_CLASSEUR};

    #[test]
    fn ouvrir_cree_les_dossiers_intermediaires() {
        let tmp = tempfile::tempdir().unwrap();
        let chemin = tmp
            .path()
            .join("bdd")
            .join("classeur_creer")
            .join("RA05")
            .join("RA05.db");

        let conn = ouvrir(&chemin).unwrap();
        creer_tout(&conn, DDL_CLASSEUR).unwrap();
        drop(conn);

        assert!(chemin.is_file());
    }

    #[test]
    fn les_pragmas_sont_appliques() {
        let tmp = tempfile::tempdir().unwrap();
        let conn = ouvrir(tmp.path().join("test.db")).unwrap();

        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "wal");

        let sync: i64 = conn
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sync, 1, "NORMAL");
    }

    /// Un classeur dont un déclencheur caché remet à zéro ce qu'on y saisit.
    fn classeur_piege(chemin: &Path) {
        let conn = Connection::open(chemin).unwrap();
        creer_tout(&conn, DDL_CLASSEUR).unwrap();
        conn.execute_batch(
            "INSERT INTO cards (set_code, quantite) VALUES ('X-EN001', 0);
             CREATE TRIGGER t AFTER UPDATE OF quantite ON cards
             WHEN NEW.quantite > 0
             BEGIN UPDATE cards SET quantite = 0 WHERE rowid = NEW.rowid; END;",
        )
        .unwrap();
    }

    fn quantite(chemin: &Path) -> i64 {
        ouvrir_lecture_seule(chemin)
            .unwrap()
            .query_row("SELECT quantite FROM cards", [], |l| l.get(0))
            .unwrap()
    }

    /// Audit du 2026-12-22, défaut C7.
    #[test]
    fn un_declencheur_cache_dans_un_classeur_ne_s_execute_pas() {
        let tmp = tempfile::tempdir().unwrap();
        let chemin = tmp.path().join("X.db");
        classeur_piege(&chemin);
        // Le piège marche bien quand rien ne le coupe.
        Connection::open(&chemin)
            .unwrap()
            .execute("UPDATE cards SET quantite = 3", [])
            .unwrap();
        assert_eq!(quantite(&chemin), 0, "le déclencheur est réel");

        let saisie = "UPDATE cards SET quantite = ?1";
        ouvrir(&chemin).unwrap().execute(saisie, [3]).unwrap();
        assert_eq!(quantite(&chemin), 3, "par `ouvrir`");
        ouvrir_directe(&chemin)
            .unwrap()
            .execute(saisie, [4])
            .unwrap();
        assert_eq!(quantite(&chemin), 4, "par `ouvrir_directe`");
        Bases::new()
            .avec_base(&chemin, |tx| Ok(tx.execute(saisie, [5])?))
            .unwrap();
        assert_eq!(quantite(&chemin), 5, "par `avec_base`");
    }

    /// Une clause `ON CONFLICT REPLACE` ferait effacer des lignes à la saisie :
    /// la base se lit, mais ne s'ouvre pas en écriture.
    #[test]
    fn une_clause_on_conflict_interdit_l_ecriture() {
        let tmp = tempfile::tempdir().unwrap();
        let chemin = tmp.path().join("X.db");
        Connection::open(&chemin)
            .unwrap()
            .execute_batch(
                "CREATE TABLE cards (set_code TEXT, quantite INTEGER UNIQUE ON/**/CONFLICT REPLACE);
                 INSERT INTO cards VALUES ('X-EN001', 1), ('X-EN002', 2);",
            )
            .unwrap();
        for resultat in [ouvrir(&chemin), ouvrir_directe(&chemin)] {
            assert!(
                matches!(&resultat, Err(DbError::SchemaPiege { table, .. }) if table == "cards"),
                "{resultat:?}"
            );
        }
        let conn = ouvrir_lecture_seule(&chemin).unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM cards", [], |l| l.get(0))
            .unwrap();
        assert_eq!(n, 2, "elle se lit toujours");
    }

    /// Une table remplacée par une vue ne se lit pas : son SQL viendrait du
    /// fichier.
    #[test]
    fn une_vue_n_est_pas_lue() {
        let tmp = tempfile::tempdir().unwrap();
        let chemin = tmp.path().join("X.db");
        Connection::open(&chemin)
            .unwrap()
            .execute_batch("CREATE VIEW cards AS SELECT 'X-EN001' AS set_code;")
            .unwrap();
        let conn = ouvrir_lecture_seule(&chemin).unwrap();
        assert!(conn
            .query_row("SELECT set_code FROM cards", [], |l| l.get::<_, String>(0))
            .is_err());
    }

    /// La copie d'une base ouverte porte ce qui n'est encore que dans son
    /// `-wal`, tient en un fichier, et garde les `rowid`.
    #[test]
    fn la_copie_d_une_base_ouverte_est_complete() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("X.db");
        let ouverte = ouvrir(&source).unwrap();
        creer_tout(&ouverte, DDL_CLASSEUR).unwrap();
        for (rowid, n) in [(7, 1), (12, 3)] {
            ouverte
                .execute(
                    "INSERT INTO cards (rowid, set_code, quantite) VALUES (?1, 'X-EN001', ?2)",
                    [rowid, n],
                )
                .unwrap();
        }
        let wal = compagnon(&source, "-wal");
        assert!(
            std::fs::metadata(&wal).unwrap().len() > 0,
            "encore au journal"
        );

        let cible = tmp.path().join("copie.db");
        // Un reste d'une copie précédente, qui serait rejoué sur la neuve.
        std::fs::copy(&wal, compagnon(&cible, "-wal")).unwrap();
        copier(&source, &cible).unwrap();
        assert!(!compagnon(&cible, "-wal").exists());

        let conn = ouvrir_lecture_seule(&cible).unwrap();
        let mut requete = conn
            .prepare("SELECT rowid, quantite FROM cards ORDER BY rowid")
            .unwrap();
        let lues: Vec<(i64, i64)> = requete
            .query_map([], |l| Ok((l.get(0)?, l.get(1)?)))
            .unwrap()
            .map(rusqlite::Result::unwrap)
            .collect();
        assert_eq!(lues, [(7, 1), (12, 3)]);
        // L'original reste ouvert et s'écrit toujours.
        ouverte
            .execute("UPDATE cards SET quantite = 9", [])
            .unwrap();
    }

    #[test]
    fn un_fichier_qui_n_est_pas_une_base_ne_se_copie_pas() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("X.db");
        std::fs::write(&source, b"ceci n'est pas une base SQLite, du tout.").unwrap();
        let cible = tmp.path().join("copie.db");
        assert!(copier(&source, &cible).is_err());
        assert!(!cible.exists(), "rien ne reste de la copie manquée");
        assert!(copier(tmp.path().join("absente.db"), &cible).is_err());
    }

    /// `ouvrir_directe` ne laisse pas de `-wal` derrière elle.
    #[test]
    fn l_ouverture_directe_garde_le_mode_de_journal() {
        let tmp = tempfile::tempdir().unwrap();
        let conn = ouvrir_directe(tmp.path().join("X.db")).unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |l| l.get(0))
            .unwrap();
        assert_eq!(mode.to_lowercase(), "delete");
    }

    /// Iso-fonctionnel avec la V1.0.4 : les données YGOJSON contiennent de
    /// vraies violations d'intégrité référentielle, que le Python insère sans
    /// broncher. Avec `rusqlite` en `bundled`, les contraintes sont actives par
    /// défaut et l'initialisation échouerait — d'où le PRAGMA.
    #[test]
    fn les_cles_etrangeres_sont_desactivees() {
        let tmp = tempfile::tempdir().unwrap();
        let conn = ouvrir(tmp.path().join("fk.db")).unwrap();

        let actif: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(actif, 0, "les clés étrangères doivent rester inactives");

        // Un tirage qui référence une carte absente doit être accepté, comme
        // en V1.0.4.
        conn.execute("CREATE TABLE parent (id TEXT PRIMARY KEY)", [])
            .unwrap();
        conn.execute(
            "CREATE TABLE enfant (id INTEGER PRIMARY KEY, parent_id TEXT,              FOREIGN KEY (parent_id) REFERENCES parent(id))",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO enfant (parent_id) VALUES ('absent')", [])
            .unwrap();
    }

    #[test]
    fn lecture_seule_refuse_l_ecriture() {
        let tmp = tempfile::tempdir().unwrap();
        let chemin = tmp.path().join("lecture.db");
        {
            let conn = ouvrir(&chemin).unwrap();
            creer_tout(&conn, DDL_CLASSEUR).unwrap();
        }

        let conn = ouvrir_lecture_seule(&chemin).unwrap();
        assert!(conn
            .execute("INSERT INTO meta (key, value) VALUES ('a', 'b')", [])
            .is_err());
    }

    #[test]
    fn une_erreur_annule_toute_la_transaction() {
        let tmp = tempfile::tempdir().unwrap();
        let chemin = tmp.path().join("transaction.db");
        let bases = Bases::new();

        bases
            .avec_base(&chemin, |tx| creer_tout(tx, DDL_CLASSEUR))
            .unwrap();

        let resultat: Result<()> = bases.avec_base(&chemin, |tx| {
            tx.execute("INSERT INTO meta (key, value) VALUES ('a', '1')", [])?;
            tx.execute("INSERT INTO meta (key, value) VALUES ('b', '2')", [])?;
            // Échec après deux insertions réussies.
            Err(DbError::SchemaNonConforme(1))
        });
        assert!(resultat.is_err());

        let n: i64 = bases
            .avec_base_lecture(&chemin, |c| {
                Ok(c.query_row("SELECT count(*) FROM meta", [], |r| r.get(0))?)
            })
            .unwrap();
        assert_eq!(n, 0, "aucune des deux insertions ne doit survivre");
    }

    #[test]
    fn deux_bases_differentes_ont_deux_verrous() {
        let tmp = tempfile::tempdir().unwrap();
        let bases = Bases::new();

        bases
            .avec_base(tmp.path().join("a.db"), |_| Ok(()))
            .unwrap();
        bases
            .avec_base(tmp.path().join("b.db"), |_| Ok(()))
            .unwrap();

        assert_eq!(bases.nb_bases_suivies(), 2);
    }

    #[test]
    fn le_verrou_serialise_les_acces_a_une_meme_base() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let tmp = tempfile::tempdir().unwrap();
        let chemin = tmp.path().join("partagee.db");
        let bases = Bases::new();
        bases.avec_base(&chemin, |_| Ok(())).unwrap();

        let simultanes = AtomicUsize::new(0);
        let maximum = AtomicUsize::new(0);

        std::thread::scope(|s| {
            for _ in 0..8 {
                let bases = bases.clone();
                let chemin = chemin.clone();
                let simultanes = &simultanes;
                let maximum = &maximum;
                s.spawn(move || {
                    for _ in 0..10 {
                        let _ = bases.avec_base_lecture(&chemin, |_| {
                            let n = simultanes.fetch_add(1, Ordering::SeqCst) + 1;
                            maximum.fetch_max(n, Ordering::SeqCst);
                            std::thread::yield_now();
                            simultanes.fetch_sub(1, Ordering::SeqCst);
                            Ok(())
                        });
                    }
                });
            }
        });

        assert_eq!(
            maximum.load(Ordering::SeqCst),
            1,
            "un seul fil à la fois doit détenir le verrou d'une base"
        );
    }
}
