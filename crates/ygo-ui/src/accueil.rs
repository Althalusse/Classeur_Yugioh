// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! L'écran d'accueil : la grille des classeurs.
//!
//! Toute la matière vient de [`ygo_app::accueil`], éprouvé sur les 26
//! classeurs réels des deux installations. Ici, il ne reste que les pixels —
//! et une seule règle, [`inscrire`], qui est pure et testée.
//!
//! # Le défaut des couvertures paysage
//!
//! Le prototype d'arbitrage inscrivait la couverture avec
//! `fit_to_exact_size` à l'intérieur d'un `allocate_ui_with_layout`. Pour une
//! image portrait — huit des neuf boosters — l'image remplit la hauteur et
//! tout va bien. Pour `LDK2`, qui est en **paysage** (997 × 692, ratio 1,44),
//! l'image ne fait plus que 153 points de haut dans une zone qui en réserve
//! 230 : le `Ui` ne consomme que la hauteur réellement employée, et **tout le
//! texte de la tuile remonte de 77 points**. Une tuile sur neuf n'était pas
//! alignée avec ses voisines.
//!
//! La correction tient en deux temps : la zone est réservée en entier par
//! `allocate_exact_size`, puis l'image est peinte dans le rectangle que
//! [`inscrire`] calcule, centré dedans. La géométrie ne dépend plus de ce que
//! l'image mesure, et `paint_at` — qui déforme quand on lui donne un
//! rectangle au mauvais ratio — reçoit ici un rectangle au **bon** ratio par
//! construction.
//!
//! # Les feuilles (2026-11-03)
//!
//! Chaque tuile dit combien de feuilles recto verso son classeur demande, et
//! sur combien de pages — le détail au survol —, et la ligne des compteurs
//! les additionne **par grille** : de quoi dimensionner l'achat des vrais
//! classeurs. Les chiffres viennent de [`ygo_app::accueil::Classeur::feuilles`]
//! et de [`ygo_app::accueil::texte_feuilles_par_grille`].
//!
//! # Retirer une rareté d'un seul classeur (2026-12-22)
//!
//! « Grandmaster, j'en veux plus, mais uniquement sur le display que j'ai
//! choisi » : le clic droit sur une tuile liste les raretés de son classeur.
//! Un clic en retire une, de lui seul ; celles déjà retirées s'y remettent.
//! La règle est celle de [`ygo_app::raretes_retirees`] — masquée, jamais
//! effacée, et une carte possédée garde sa case.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use crate::csv::{Face, PanneauCsv};
use crate::valeur::{self, Calcul};
use eframe::egui;
use ygo_app::accueil::{self, Classeur, Ordre, OrigineCouverture};
use ygo_app::cardmarket::{Valeur, Valorisation};
use ygo_app::raretes_retirees::{self, Choix, Retiree};
use ygo_core::config::Config;
use ygo_core::paths::Paths;

/// Largeur d'une tuile, en points.
const LARGEUR_TUILE: f32 = 220.0;
/// Hauteur réservée à la couverture — **toujours** consommée en entier.
const HAUTEUR_COUVERTURE: f32 = 230.0;
/// Hauteur totale d'une tuile, fixe, pour que les rangées s'alignent.
const HAUTEUR_TUILE: f32 = 336.0;
/// Espacement entre tuiles.
const ESPACE: f32 = 12.0;
/// Tous les combien l'accueil regarde si l'index Cardmarket a changé — les
/// prix du jour arrivent après le démarrage, sur le fil Cardmarket.
const CONTROLE_INDEX: Duration = Duration::from_secs(20);

/// La taille à donner à une image pour l'inscrire dans une zone **sans la
/// déformer**.
///
/// Le facteur d'échelle est le plus petit des deux rapports : l'image touche
/// la zone par sa dimension contraignante et laisse du vide sur l'autre. Elle
/// est agrandie si elle est plus petite que la zone — une couverture de 338
/// points de large doit remplir la tuile comme les autres, sinon la grille a
/// l'air trouée.
///
/// Une dimension nulle, d'un côté ou de l'autre, rend une taille nulle : une
/// image que le décodeur n'a pas su mesurer ne doit pas produire un rectangle
/// infini.
///
/// ```
/// use ygo_ui::accueil::inscrire;
/// // Portrait dans une zone portrait : la hauteur contraint.
/// assert_eq!(inscrire((100, 200), (220.0, 230.0)), (115.0, 230.0));
/// // Paysage : c'est la largeur qui contraint, et il reste du vide en haut
/// // et en bas — que la tuile réserve quand même.
/// assert_eq!(inscrire((200, 100), (220.0, 230.0)), (220.0, 110.0));
/// ```
#[must_use]
pub fn inscrire(image: (u32, u32), zone: (f32, f32)) -> (f32, f32) {
    let (largeur, hauteur) = image;
    if largeur == 0 || hauteur == 0 || zone.0 <= 0.0 || zone.1 <= 0.0 {
        return (0.0, 0.0);
    }
    #[allow(clippy::cast_precision_loss)]
    let (l, h) = (largeur as f32, hauteur as f32);
    let echelle = (zone.0 / l).min(zone.1 / h);
    (l * echelle, h * echelle)
}

/// Une couverture chargée : ses octets, et ce qu'elle mesure.
///
/// La taille est lue à part, par [`crate::images::dimensions`], qui ne décode que
/// l'en-tête. C'est elle qui permet à [`inscrire`] de faire son calcul avant
/// qu'egui n'ait décodé quoi que ce soit — sans quoi la première image
/// s'afficherait avec une géométrie, et la seconde avec une autre.
struct Couverture {
    octets: Arc<[u8]>,
    taille: (u32, u32),
}

/// Ce que le menu d'une tuile lit dans la base de son classeur.
///
/// Lu à l'ouverture du menu et gardé tant qu'il reste ouvert : egui rejoue
/// le contenu d'un menu à chaque image.
struct MenuTuile {
    code: String,
    etat: ygo_app::possession::Etat,
    raretes: Choix,
}

impl MenuTuile {
    fn lire(paths: &Paths, code: &str) -> Self {
        Self {
            code: code.to_owned(),
            etat: ygo_app::possession::etat_du_classeur(paths, code),
            raretes: raretes_retirees::choix_du_classeur(paths, code),
        }
    }
}

/// Ce qu'un clic dans « Retirer une rareté » demande.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Geste {
    /// Retirer cette rareté du classeur.
    Retirer(Retiree),
    /// L'y remettre.
    Remettre(Retiree),
}

/// L'écran d'accueil.
pub struct EcranAccueil {
    racine: PathBuf,
    paths: Paths,
    grille_defaut: (u8, u8),

    classeurs: Vec<Classeur>,
    couvertures: HashMap<String, Couverture>,
    total: usize,
    possedees: usize,
    /// Les feuilles à prévoir pour tous les classeurs, par grille — relues
    /// avec les compteurs, jamais à chaque image.
    feuilles: String,

    francais: bool,
    filtre: String,
    ordre: Ordre,

    /// Le classeur qu'un clic demande à ouvrir. Lu et repris par l'application,
    /// jamais par l'écran lui-même : c'est ce qui garde la navigation hors
    /// d'ici.
    ouvrir: Option<String>,
    /// Un passage aux options a été demandé.
    options: bool,
    /// La création d'un classeur a été demandée.
    creation: bool,
    /// Le classeur dont la suppression est en cours de confirmation.
    ///
    /// La conséquence est calculée **une fois**, à l'ouverture de la boîte :
    /// la recalculer à chaque image rouvrirait la base soixante fois par
    /// seconde.
    a_supprimer: Option<ygo_app::suppression::Consequence>,
    /// La case « j'ai compris » d'une suppression définitive qui détruit des
    /// quantités saisies. Remise à zéro à chaque ouverture de la boîte.
    perte_acceptee: bool,
    /// Une suppression confirmée, à exécuter par l'application.
    supprimer: Option<(String, ygo_app::suppression::Mode)>,
    /// La bascule de masse en cours de confirmation : le classeur, ce qu'elle
    /// ferait, et l'état lu **une fois** à l'ouverture de la boîte.
    a_basculer: Option<(
        String,
        ygo_app::possession::Bascule,
        ygo_app::possession::Etat,
    )>,
    /// Le menu de tuile ouvert, s'il y en a un.
    menu: Option<MenuTuile>,
    /// Ce que la corbeille contient, compté à la lecture.
    ///
    /// Recompté à chaque `recharger`, jamais à chaque image : c'est un
    /// listage de dossier, et il n'a rien à faire dans une boucle de rendu.
    corbeille: usize,
    /// Un passage à la corbeille a été demandé.
    voir_corbeille: bool,
    /// Les artworks alternatifs d'un classeur, ou de toute l'installation.
    voir_artworks: Option<Option<String>>,
    /// Un passage à l'inventaire a été demandé.
    inventaire: bool,
    /// Un passage aux statistiques a été demandé.
    stats: bool,
    /// L'import/export, le même que celui de l'inventaire.
    ///
    /// # Pourquoi ici aussi
    ///
    /// Il ne vivait que dans l'écran de l'inventaire, derrière un bouton
    /// nommé « Toutes mes cartes » : rien sur l'accueil ne laissait deviner
    /// que l'application savait importer. Le panneau est un composant
    /// partagé, pas une copie — une seule implémentation, deux endroits où
    /// l'atteindre.
    csv: PanneauCsv,
    /// Les classeurs dont la création a été demandée depuis l'import.
    creations_csv: Vec<String>,
    /// Ce que le panneau a fait, à afficher.
    message_csv: Option<(String, bool)>,
    /// Un passage aux listes d'envies Cardmarket a été demandé.
    envies: bool,

    /// La valeur des possédées de chaque classeur, au dernier chiffrage.
    valeurs: Option<Valorisation>,
    /// Le chiffrage en cours, sur son fil.
    chiffrage: Calcul<Option<Valorisation>>,
    /// Les quantités ont changé pendant un chiffrage : il est à refaire.
    rechiffrer: bool,
    /// La date de l'index Cardmarket au lancement du dernier chiffrage.
    index_chiffre: Option<SystemTime>,
    /// Le dernier coup d'œil à cette date.
    controle_index: Instant,

    duree_lecture: Duration,
    duree_couvertures: Duration,
    depart: Instant,
    premier_rendu: Option<Duration>,
}

impl std::fmt::Debug for EcranAccueil {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EcranAccueil")
            .field("classeurs", &self.classeurs.len())
            .field("total", &self.total)
            .field("possedees", &self.possedees)
            .finish()
    }
}

impl EcranAccueil {
    /// Lit l'installation et prépare l'écran.
    #[must_use]
    pub fn ouvrir(racine: PathBuf) -> Self {
        let depart = Instant::now();
        let paths = Paths::depuis_racine(&racine);
        let config = Config::charger(paths.app_config());
        let grille_defaut = config.grille_defaut();
        let francais = config.langue().code() == "FR";

        let paths_corbeille = paths.clone();

        let lecture = Instant::now();
        let classeurs = accueil::lister(&paths, grille_defaut);
        let duree_lecture = lecture.elapsed();
        let (total, possedees) = accueil::totaux(&classeurs);
        let feuilles = accueil::texte_feuilles_par_grille(&classeurs);

        let images = Instant::now();
        let couvertures = charger_couvertures(&classeurs);
        let duree_couvertures = images.elapsed();

        println!(
            "accueil — {} classeurs lus en {duree_lecture:?}, {} couverture(s) en {duree_couvertures:?}",
            classeurs.len(),
            couvertures.len()
        );

        let mut ecran = Self {
            racine,
            paths,
            grille_defaut,
            classeurs,
            couvertures,
            total,
            possedees,
            feuilles,
            francais,
            filtre: String::new(),
            ordre: Ordre::default(),
            ouvrir: None,
            options: false,
            creation: false,
            a_supprimer: None,
            perte_acceptee: false,
            supprimer: None,
            a_basculer: None,
            menu: None,
            corbeille: ygo_app::suppression::contenu_corbeille(&paths_corbeille).len(),
            voir_corbeille: false,
            voir_artworks: None,
            inventaire: false,
            stats: false,
            csv: PanneauCsv::nouveau("accueil", &paths_corbeille),
            creations_csv: Vec::new(),
            message_csv: None,
            envies: false,
            valeurs: None,
            chiffrage: Calcul::default(),
            rechiffrer: false,
            index_chiffre: None,
            controle_index: Instant::now(),
            duree_lecture,
            duree_couvertures,
            depart,
            premier_rendu: None,
        };
        accueil::trier(&mut ecran.classeurs, ecran.ordre);
        ecran.chiffrer();
        ecran
    }

    /// La racine de l'installation, pour ouvrir un classeur.
    #[must_use]
    pub fn racine(&self) -> &PathBuf {
        &self.racine
    }

    /// Reprend la demande d'ouverture, s'il y en a une.
    ///
    /// L'appelant la consomme : deux lectures d'affilée ne rouvrent pas deux
    /// fois le même classeur.
    pub fn demande_ouverture(&mut self) -> Option<String> {
        self.ouvrir.take()
    }

    /// Reprend la demande d'ouverture des options.
    pub fn demande_options(&mut self) -> bool {
        std::mem::take(&mut self.options)
    }

    /// Reprend la demande de création d'un classeur.
    pub fn demande_creation(&mut self) -> bool {
        std::mem::take(&mut self.creation)
    }

    /// Reprend la demande d'ouverture des listes d'envies Cardmarket.
    pub fn demande_envies(&mut self) -> bool {
        std::mem::take(&mut self.envies)
    }

    /// Reprend la demande d'ouverture des statistiques.
    pub fn demande_stats(&mut self) -> bool {
        std::mem::take(&mut self.stats)
    }

    /// Reprend les créations de classeur demandées depuis l'import.
    pub fn creations_csv_demandees(&mut self) -> Vec<String> {
        std::mem::take(&mut self.creations_csv)
    }

    /// Reprend la demande d'ouverture de l'inventaire.
    pub fn demande_inventaire(&mut self) -> bool {
        std::mem::take(&mut self.inventaire)
    }

    /// Reprend la demande d'ouverture de la corbeille.
    pub fn demande_corbeille(&mut self) -> bool {
        std::mem::take(&mut self.voir_corbeille)
    }

    /// Reprend la demande d'ouverture des artworks alternatifs.
    ///
    /// `Some(Some(code))` pour un classeur, `Some(None)` pour toute
    /// l'installation, `None` si rien n'a été demandé.
    pub fn demande_artworks(&mut self) -> Option<Option<String>> {
        std::mem::take(&mut self.voir_artworks)
    }

    /// Combien d'entrées la corbeille contient, telle qu'elle a été lue.
    #[must_use]
    pub fn corbeille(&self) -> usize {
        self.corbeille
    }

    /// Reprend la suppression **confirmée** d'un classeur, et son mode.
    ///
    /// Rendue seulement après confirmation : l'écran ne demande jamais une
    /// suppression que l'utilisateur n'a pas approuvée dans la boîte.
    pub fn suppression_confirmee(&mut self) -> Option<(String, ygo_app::suppression::Mode)> {
        self.supprimer.take()
    }

    /// Les chemins de l'installation.
    #[must_use]
    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// Relit les classeurs **et leurs couvertures**.
    ///
    /// À appeler quand un classeur vient d'être créé, ou qu'une couverture
    /// vient d'être téléchargée : [`recharger`](Self::recharger) seul relirait
    /// les compteurs sans jamais aller chercher la nouvelle image.
    pub fn recharger_tout(&mut self) {
        self.recharger();
        let debut = Instant::now();
        self.couvertures = charger_couvertures(&self.classeurs);
        self.duree_couvertures = debut.elapsed();
    }

    /// Relit les classeurs — à faire au retour d'un classeur, dont les
    /// quantités ont pu changer.
    ///
    /// Les couvertures ne sont **pas** rechargées : elles ne bougent pas, et
    /// les relire coûterait le seul temps sensible de cet écran. Un classeur
    /// neuf, lui, en a une à découvrir — c'est [`recharger_tout`](Self::recharger_tout).
    pub fn recharger(&mut self) {
        let lecture = Instant::now();
        self.classeurs = accueil::lister(&self.paths, self.grille_defaut);
        self.duree_lecture = lecture.elapsed();
        let (total, possedees) = accueil::totaux(&self.classeurs);
        self.total = total;
        self.possedees = possedees;
        // Un classeur créé, supprimé, ou dont la grille a changé dans ses
        // réglages, change les feuilles.
        self.feuilles = accueil::texte_feuilles_par_grille(&self.classeurs);
        // Une suppression vient d'y déposer un classeur, une restauration
        // vient d'en retirer un : le bouton doit suivre.
        self.corbeille = ygo_app::suppression::contenu_corbeille(&self.paths).len();
        accueil::trier(&mut self.classeurs, self.ordre);
        // Les quantités ont pu changer : la valeur aussi.
        self.chiffrer();
    }

    /// Chiffre les possédées de chaque classeur, sur un fil. Un chiffrage
    /// déjà en cours est refait à son retour : il a pu lire les quantités
    /// d'avant.
    fn chiffrer(&mut self) {
        if self.chiffrage.en_cours() {
            self.rechiffrer = true;
            return;
        }
        let paths = self.paths.clone();
        let codes: Vec<String> = self.classeurs.iter().map(|c| c.code.clone()).collect();
        self.index_chiffre = ygo_app::cardmarket::date_de_l_index(&paths);
        self.controle_index = Instant::now();
        self.chiffrage = Calcul::lancer("ygo-valeurs", move || {
            let debut = Instant::now();
            let valeurs = ygo_app::cardmarket::valoriser(&paths, &codes).unwrap_or_else(|e| {
                tracing::warn!(erreur = %e, "valeur des classeurs non calculée");
                None
            });
            println!(
                "accueil — valeur de {} classeur(s) en {:?}",
                valeurs.as_ref().map_or(0, |v| v.classeurs.len()),
                debut.elapsed()
            );
            valeurs
        });
    }

    /// Relève le chiffrage s'il est arrivé ; le relance si l'index
    /// Cardmarket a changé depuis (les prix du jour).
    fn relever_les_valeurs(&mut self, ctx: &egui::Context) {
        if let Some(valeurs) = self.chiffrage.relever() {
            // Sans index, rien n'est effacé : un chiffrage précédent vaut
            // mieux que des pastilles qui disparaissent.
            if valeurs.is_some() {
                self.valeurs = valeurs;
            }
            if std::mem::take(&mut self.rechiffrer) {
                self.chiffrer();
            }
        }
        if self.chiffrage.en_cours() {
            ctx.request_repaint_after(Duration::from_millis(150));
        } else if self.controle_index.elapsed() >= CONTROLE_INDEX {
            self.controle_index = Instant::now();
            if ygo_app::cardmarket::date_de_l_index(&self.paths) != self.index_chiffre {
                self.chiffrer();
            }
        }
    }

    /// La valeur des possédées d'un classeur, si elle est chiffrée.
    fn valeur_de(&self, code: &str) -> Option<Valeur> {
        self.valeurs.as_ref()?.classeurs.get(code).copied()
    }
}

/// Lit les octets et les dimensions de chaque couverture.
///
/// Les images sont passées à egui en **octets**, pas en URI `file://` : sous
/// Windows, `file://H:\…` donne deux barres au lieu de trois et des
/// antislashs, où egui ne voit qu'un hôte réseau inconnu — dix-sept triangles
/// d'erreur au premier essai.
fn charger_couvertures(classeurs: &[Classeur]) -> HashMap<String, Couverture> {
    classeurs
        .iter()
        .filter_map(|c| {
            let chemin = c.couverture.as_ref()?;
            let octets = std::fs::read(chemin).ok()?;
            // Une couverture que la carte graphique refuserait fermait
            // l'application à **chaque** lancement (audit du 2026-12-22, défaut
            // C6) : elle vaut une couverture absente. Une image illisible suit
            // le même chemin : egui ne saurait pas l'afficher non plus.
            let Some(taille) = crate::images::dimensions(&octets) else {
                tracing::warn!(fichier = %chemin.display(),
                    "couverture illisible ou démesurée, ignorée");
                return None;
            };
            Some((
                c.code.clone(),
                Couverture {
                    octets: Arc::from(octets.into_boxed_slice()),
                    taille,
                },
            ))
        })
        .collect()
}

impl eframe::App for EcranAccueil {
    fn ui(&mut self, racine: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.premier_rendu.is_none() {
            let ecoule = self.depart.elapsed();
            self.premier_rendu = Some(ecoule);
            println!("accueil — premier rendu à {ecoule:?}");
        }
        let paths = self.paths.clone();
        self.relever_les_valeurs(racine.ctx());
        // Un CSV déposé ouvre l'import : un seul panneau à droite à la fois.
        self.csv.capter_depot(racine.ctx(), &paths);
        self.barre_du_haut(racine);
        self.barre_du_bas(racine);
        let retour = self.csv.afficher(racine, &paths, self.francais);
        if !retour.vide() {
            if let Some(m) = retour.message {
                self.message_csv = Some(m);
            }
            if !retour.creations.is_empty() {
                self.creations_csv = retour.creations;
            }
            // Un import change les quantités de plusieurs classeurs : les
            // compteurs de chaque tuile sont à relire.
            if retour.importe {
                self.recharger();
            }
        }
        self.grille(racine);
        self.confirmation_suppression(racine.ctx());
        self.confirmation_bascule(racine.ctx());
    }
}

impl EcranAccueil {
    /// Les bascules de masse, confirmées avant d'écrire.
    ///
    /// # Pourquoi confirmer « Tout possédé » aussi
    ///
    /// Cocher 698 lignes ne détruit rien en soi — mais l'annuler demande de
    /// tout décocher, ce qui emporte alors les quantités qu'on avait
    /// vraiment saisies. Les deux sens se confirment donc, et la boîte dit
    /// combien de lignes changeraient.
    fn confirmation_bascule(&mut self, ctx: &egui::Context) {
        use ygo_app::possession::Bascule;
        let Some((code, bascule, etat)) = self.a_basculer.clone() else {
            return;
        };
        let mut ouverte = true;
        let mut confirme = false;
        egui::Window::new(format!("{} — {code} ?", bascule.libelle()))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .open(&mut ouverte)
            .show(ctx, |ui| {
                ui.set_min_width(440.0);
                ui.add_space(4.0);
                match bascule {
                    Bascule::ToutPosseder => {
                        ui.label(format!(
                            "{} ligne(s) passeraient à ×1. Les {} déjà possédée(s) \
                             gardent leur quantité.",
                            etat.lignes.saturating_sub(etat.possedees),
                            etat.possedees
                        ));
                        ui.small("L'état et l'édition ne sont pas touchés.");
                    }
                    Bascule::ToutRemettreAZero => {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            format!(
                                "{} ligne(s) possédée(s), {} exemplaire(s) — \
                                 ils n'existent nulle part ailleurs.",
                                etat.possedees, etat.exemplaires
                            ),
                        );
                        ui.add_space(4.0);
                        ui.small(
                            "L'état et l'édition partent avec : ils décrivent des \
                             exemplaires. Les cartes du classeur, elles, restent.",
                        );
                    }
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Annuler").clicked() {
                        self.a_basculer = None;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(bascule.libelle()).clicked() {
                            confirme = true;
                        }
                    });
                });
                ui.add_space(4.0);
            });
        if confirme {
            match ygo_app::possession::appliquer_au_classeur(&self.paths, &code, bascule) {
                Ok(touchees) => {
                    self.message_csv =
                        Some((format!("{code} — {} ligne(s) modifiée(s)", touchees), false));
                    self.recharger();
                }
                Err(e) => self.message_csv = Some((e.to_string(), true)),
            }
            self.a_basculer = None;
        } else if !ouverte {
            self.a_basculer = None;
        }
    }

    /// La boîte qui demande confirmation avant de retirer un classeur.
    ///
    /// Elle **nomme ce qui se perd** : le nombre d'exemplaires possédés, qui
    /// n'existent nulle part ailleurs que dans cette base. Un classeur vide le
    /// dit aussi — inutile d'alarmer pour rien.
    ///
    /// # Deux sorties, parce que la question se pose ici — 2026-09-20
    ///
    /// Le Python n'offrait que la corbeille, puis un second passage par
    /// l'écran de la corbeille pour effacer. Deux gestes séparés dans le temps
    /// pour un classeur dont on sait déjà, en cliquant « Supprimer », qu'on
    /// n'en veut plus. L'utilisateur l'a demandé, et il a raison : le choix
    /// appartient au moment où l'on décide, pas à un écran qu'il faudra
    /// rouvrir.
    ///
    /// La corbeille reste le bouton de droite — celui que la main trouve, et
    /// celui qu'on peut défaire. « Supprimer définitivement » est à sa gauche,
    /// et **quand il y a des quantités saisies, il est verrouillé derrière une
    /// case à cocher** : un classeur vide s'efface d'un clic, un classeur
    /// peuplé demande qu'on dise qu'on a lu.
    fn confirmation_suppression(&mut self, ctx: &egui::Context) {
        use ygo_app::suppression::Mode;

        let Some(consequence) = self.a_supprimer.clone() else {
            return;
        };
        let mut ouverte = true;
        let mut choisi: Option<Mode> = None;
        egui::Window::new(format!("Supprimer {} ?", consequence.code))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .open(&mut ouverte)
            .show(ctx, |ui| {
                ui.set_min_width(460.0);
                ui.add_space(4.0);
                if consequence.irreversible() {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!(
                            "{} exemplaire(s) possédé(s) sur {} carte(s) — \
                             ils n'existent nulle part ailleurs.",
                            consequence.exemplaires, consequence.lignes_possedees
                        ),
                    );
                } else {
                    ui.label(format!(
                        "{} ligne(s), aucune carte possédée.",
                        consequence.lignes
                    ));
                }
                ui.add_space(10.0);

                // Les deux issues, dites avant d'être cliquées : le bouton
                // seul ne dit pas ce qu'il fait du dossier.
                ui.label(egui::RichText::new(Mode::Corbeille.consequence()).weak());
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(Mode::Definitif.consequence())
                        .weak()
                        .color(ui.visuals().warn_fg_color),
                );
                ui.add_space(8.0);
                ui.small("Les images de cartes et la couverture ne sont pas touchées.");

                // La case n'apparaît que s'il y a quelque chose à perdre.
                // L'afficher sur un classeur vide, ce serait demander de
                // confirmer un risque qui n'existe pas — et apprendre à
                // cocher sans lire.
                if consequence.irreversible() {
                    ui.add_space(8.0);
                    ui.checkbox(
                        &mut self.perte_acceptee,
                        format!(
                            "Je veux perdre les {} exemplaire(s) saisi(s)",
                            consequence.exemplaires
                        ),
                    );
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Annuler").clicked() {
                        self.a_supprimer = None;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(Mode::Corbeille.libelle()).clicked() {
                            choisi = Some(Mode::Corbeille);
                        }
                        ui.add_space(8.0);
                        let permis = !consequence.irreversible() || self.perte_acceptee;
                        let bouton = ui.add_enabled(
                            permis,
                            egui::Button::new(
                                egui::RichText::new(Mode::Definitif.libelle())
                                    .color(ui.visuals().error_fg_color),
                            ),
                        );
                        if bouton.clicked() {
                            choisi = Some(Mode::Definitif);
                        }
                        if !permis {
                            bouton.on_disabled_hover_text(
                                "Cochez la case : ce classeur porte des quantités saisies",
                            );
                        }
                    });
                });
                ui.add_space(4.0);
            });
        if let Some(mode) = choisi {
            self.supprimer = Some((consequence.code, mode));
            self.a_supprimer = None;
        } else if !ouverte {
            self.a_supprimer = None;
        }
    }

    fn barre_du_haut(&mut self, racine: &mut egui::Ui) {
        egui::Panel::top("entete-accueil").show(racine, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.heading("Mes classeurs");

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("⚙ Options").clicked() {
                        self.options = true;
                    }
                    ui.add_space(8.0);
                    if ui.button("+ Nouveau classeur").clicked() {
                        self.creation = true;
                    }
                    ui.add_space(8.0);
                    if ui
                        .button("Statistiques")
                        .on_hover_text("Où en est chaque classeur, et sur quelles raretés")
                        .clicked()
                    {
                        self.stats = true;
                    }
                    ui.add_space(8.0);
                    if ui
                        .button("Listes d'envies…")
                        .on_hover_text(
                            "Les cartes qui manquent aux classeurs, prêtes à coller dans une \
                             liste d'envies Cardmarket — de la moins chère à la plus chère",
                        )
                        .clicked()
                    {
                        self.envies = true;
                    }
                    ui.add_space(8.0);
                    if ui
                        .button("Exporter…")
                        .on_hover_text(
                            "Vers Scanflip, ou vers une autre installation de \
                             l'application (format Application : tout, tel quel)",
                        )
                        .clicked()
                    {
                        self.csv.basculer(Face::Export);
                    }
                    ui.add_space(8.0);
                    if ui
                        .button("Importer…")
                        .on_hover_text(
                            "Un CSV Scanflip ou Application — vous pouvez aussi le \
                             déposer directement sur la fenêtre",
                        )
                        .clicked()
                    {
                        self.csv.basculer(Face::Import);
                    }
                    ui.add_space(8.0);
                    // L'inventaire est la vue transverse : un bouton fixe,
                    // parce qu'il est utile quel que soit l'état de la
                    // collection — contrairement à la corbeille.
                    if ui
                        .button("Toutes mes cartes")
                        .on_hover_text(
                            "Les cartes possédées, tous classeurs confondus —                              filtres, état en masse, import et export",
                        )
                        .clicked()
                    {
                        self.inventaire = true;
                    }
                    // Le bouton ne paraît que si la corbeille contient
                    // quelque chose, et il dit combien : c'est le seul moment
                    // où le chiffre renseigne.
                    if self.corbeille > 0 {
                        ui.add_space(8.0);
                        if ui
                            .button(format!("🗑 Corbeille ({})", self.corbeille))
                            .on_hover_text(
                                "Voir les classeurs supprimés, les remettre ou les effacer",
                            )
                            .clicked()
                        {
                            self.voir_corbeille = true;
                        }
                    }
                    ui.add_space(8.0);
                    if ui.checkbox(&mut self.francais, "FR").changed() {
                        // Le filtre porte sur le nom affiché : changer de
                        // langue change ce qu'il retient.
                    }
                    ui.add_space(8.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.filtre)
                            .hint_text("filtrer…")
                            .desired_width(180.0),
                    );
                    ui.add_space(8.0);
                    let mut ordre = self.ordre;
                    egui::ComboBox::from_id_salt("ordre-accueil")
                        .selected_text(ordre.libelle())
                        .show_ui(ui, |ui| {
                            for o in Ordre::tous() {
                                ui.selectable_value(&mut ordre, o, o.libelle());
                            }
                        });
                    if ordre != self.ordre {
                        self.ordre = ordre;
                        accueil::trier(&mut self.classeurs, ordre);
                    }
                    ui.label("Trier par");
                });
            });
            // Les compteurs ont leur propre ligne.
            //
            // Ils partageaient celle du titre, à gauche des commandes
            // alignées à droite. Sur une fenêtre où la somme des deux
            // dépassait la largeur, egui ne rétrécit pas : il superpose.
            // « 550 possédée(s) (33,8 %) » s'écrivait par-dessus « Trier
            // par », et les deux devenaient illisibles.
            ui.add_space(2.0);
            let compteurs = format!(
                "{} classeur(s) · {} cartes · {} possédée(s) ({:.1} %)",
                self.classeurs.len(),
                self.total,
                self.possedees,
                part(self.possedees, self.total)
            );
            // La valeur de tous les classeurs, au bout de la ligne ; son
            // détail au survol.
            let total = self.valeurs.as_ref().map(|v| (v.total(), v.prix_du.as_str()));
            let valeur =
                total.and_then(|(v, du)| Some((valeur::montant(&v)?, valeur::detail(&v, du))));
            // Des libellés côte à côte plutôt qu'une seule chaîne : chacun
            // garde son infobulle — les feuilles, ce qu'elles comptent ; la
            // valeur, son détail. L'espacement nul les lit comme une ligne.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.label(compteurs);
                ui.label(format!(" · {}", self.feuilles)).on_hover_text(
                    "Les feuilles à prévoir pour ranger tous les classeurs : une feuille \
                     porte deux pages, recto et verso. Comptées par grille — une feuille \
                     3×3 n'est pas une feuille 4×3.",
                );
                if let Some((montant, detail)) = valeur {
                    ui.label(format!(" · {montant}")).on_hover_text(detail);
                }
            });
            if let Some((texte, erreur)) = self.message_csv.clone() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let couleur = if erreur {
                        ui.visuals().error_fg_color
                    } else {
                        ui.visuals().hyperlink_color
                    };
                    ui.colored_label(couleur, texte);
                    if ui.small_button("✖").clicked() {
                        self.message_csv = None;
                    }
                });
            }
            ui.add_space(8.0);
        });
    }

    fn barre_du_bas(&mut self, racine: &mut egui::Ui) {
        egui::Panel::bottom("mesures-accueil").show(racine, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.small(format!("{}", self.racine.display()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.small(format!(
                        "lecture {:?} · couvertures {:?}{}",
                        self.duree_lecture,
                        self.duree_couvertures,
                        match self.premier_rendu {
                            Some(t) => format!(" · premier rendu {t:?}"),
                            None => String::new(),
                        }
                    ));
                });
            });
            ui.add_space(4.0);
        });
    }

    fn grille(&mut self, racine: &mut egui::Ui) {
        // Repris ici, rendu par le menu s'il est encore ouvert : fermé, il se
        // relit à la prochaine ouverture.
        let mut lu = self.menu.take();
        let mut geste: Option<(String, Geste)> = None;
        egui::CentralPanel::default().show(racine, |ui| {
            let visibles: Vec<Classeur> =
                accueil::filtrer(&self.classeurs, &self.filtre, self.francais)
                    .into_iter()
                    .cloned()
                    .collect();

            if visibles.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(96.0);
                    if self.classeurs.is_empty() {
                        ui.heading("Aucun classeur dans cette installation.");
                        ui.add_space(8.0);
                        if ui.button("+ Créer un classeur").clicked() {
                            self.creation = true;
                        }
                    } else {
                        ui.heading(format!(
                            "Aucun classeur ne correspond à « {} ».",
                            self.filtre.trim()
                        ));
                        ui.add_space(8.0);
                        if ui.button("Effacer le filtre").clicked() {
                            self.filtre.clear();
                        }
                    }
                });
                return;
            }

            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let par_ligne = (((ui.available_width() - ESPACE) / (LARGEUR_TUILE + ESPACE)).floor()
                as usize)
                .max(1);

            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(ESPACE);
                for tranche in visibles.chunks(par_ligne) {
                    ui.horizontal_top(|ui| {
                        ui.add_space(ESPACE);
                        for classeur in tranche {
                            let reponse = self.tuile(ui, classeur);
                            if reponse.clicked() {
                                self.ouvrir = Some(classeur.code.clone());
                            }
                            // Le clic droit, comme dans le classeur : la
                            // suppression n'a pas de bouton visible, elle se
                            // demande. Un bouton « ✕ » sur chaque tuile
                            // s'attraperait du coin de la souris.
                            reponse.context_menu(|ui| {
                                ui.label(egui::RichText::new(&classeur.code).strong());
                                ui.separator();
                                if ui.button("Ouvrir").clicked() {
                                    self.ouvrir = Some(classeur.code.clone());
                                    ui.close();
                                }
                                ui.separator();
                                let menu = match lu.take() {
                                    Some(menu) if menu.code == classeur.code => menu,
                                    _ => MenuTuile::lire(&self.paths, &classeur.code),
                                };
                                // Les deux bascules de masse.
                                let etat = menu.etat;
                                for (bascule, actif) in [
                                    (ygo_app::possession::Bascule::ToutPosseder, etat.incomplet()),
                                    (
                                        ygo_app::possession::Bascule::ToutRemettreAZero,
                                        etat.a_quelque_chose(),
                                    ),
                                ] {
                                    let bouton = ui.add_enabled(
                                        actif,
                                        egui::Button::new(format!("{}…", bascule.libelle())),
                                    );
                                    if bouton.clicked() {
                                        self.a_basculer =
                                            Some((classeur.code.clone(), bascule, etat));
                                        ui.close();
                                    }
                                    if !actif {
                                        bouton.on_disabled_hover_text(match bascule {
                                            ygo_app::possession::Bascule::ToutPosseder => {
                                                "Tout est déjà possédé"
                                            }
                                            ygo_app::possession::Bascule::ToutRemettreAZero => {
                                                "Rien n'est possédé"
                                            }
                                        });
                                    }
                                }
                                // « Artworks alternatifs… » se lisait comme une
                                // action sur la **couverture** : le menu est
                                // celui de la tuile, et la tuile, à l'œil,
                                // c'est la cover. Le mot « cartes » lève
                                // l'ambiguïté sans rien changer d'autre.
                                if ui
                                    .button("Artworks des cartes…")
                                    .on_hover_text(
                                        "Les illustrations alternatives des cartes de ce \
                                         classeur — la couverture n'est pas concernée",
                                    )
                                    .clicked()
                                {
                                    self.voir_artworks = Some(Some(classeur.code.clone()));
                                    ui.close();
                                }
                                if let Some(g) = menu_des_raretes(ui, &menu.raretes) {
                                    geste = Some((classeur.code.clone(), g));
                                    ui.close();
                                }
                                self.menu = Some(menu);
                                ui.separator();
                                if ui.button("Supprimer…").clicked() {
                                    self.perte_acceptee = false;
                                    self.a_supprimer = Some(ygo_app::suppression::consequence(
                                        &self.paths,
                                        &classeur.code,
                                    ));
                                    ui.close();
                                }
                            });
                        }
                    });
                    ui.add_space(ESPACE);
                }
            });
        });
        if let Some((code, geste)) = geste {
            self.changer_rarete(&code, &geste);
        }
    }

    /// Retire une rareté du classeur d'une tuile, ou l'y remet — de lui seul —,
    /// le dit, et relit les compteurs : ses cartes perdent ou reprennent leur
    /// case.
    fn changer_rarete(&mut self, code: &str, geste: &Geste) {
        let (resultat, fait) = match geste {
            Geste::Retirer(r) => (
                raretes_retirees::retirer_du_classeur(&self.paths, code, &r.nom),
                format!(
                    "{} retirée de ce classeur",
                    crate::classeur::texte_de_la_retiree(r)
                ),
            ),
            Geste::Remettre(r) => (
                raretes_retirees::remettre_au_classeur(&self.paths, code, &r.nom),
                format!("« {} » remise dans ce classeur", r.nom),
            ),
        };
        self.message_csv = Some(match resultat {
            Ok(_) => {
                tracing::info!(classeur = code, "{fait}");
                (format!("{code} — {fait}"), false)
            }
            Err(e) => {
                tracing::warn!(classeur = code, geste = ?geste, erreur = %e, "rareté non modifiée");
                (format!("{code} — rareté non modifiée : {e}"), true)
            }
        });
        self.recharger();
    }

    /// Une tuile : couverture, nom, compteurs, jauge. Cliquable en entier.
    fn tuile(&self, ui: &mut egui::Ui, classeur: &Classeur) -> egui::Response {
        let reponse = egui::Frame::group(ui.style())
            .corner_radius(8.0)
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.set_width(LARGEUR_TUILE);
                ui.set_height(HAUTEUR_TUILE);
                ui.vertical(|ui| {
                    self.couverture(ui, classeur);

                    ui.add_space(6.0);
                    ui.label(egui::RichText::new(classeur.code.as_str()).strong());
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(classeur.nom_affiche(self.francais))
                                .small()
                                .weak(),
                        )
                        .truncate(),
                    );

                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                        ui.small(
                            egui::RichText::new(format!(
                                "grille {}×{} · {}",
                                classeur.colonnes,
                                classeur.lignes,
                                origine(classeur.origine_couverture)
                            ))
                            .weak(),
                        );
                        // Les feuilles recto verso, juste au-dessus de la
                        // grille dont elles dépendent : c'est le chiffre qui
                        // dimensionne le vrai classeur à acheter.
                        ui.small(format!(
                            "{} · {}",
                            ygo_app::classeur::texte_feuilles(classeur.feuilles()),
                            ygo_app::classeur::texte_pages(classeur.pages())
                        ));
                        ui.horizontal(|ui| {
                            ui.small(format!("{} / {}", classeur.possedees, classeur.total));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.small(format!("{:.0} %", classeur.pourcentage()));
                                },
                            );
                        });
                        #[allow(clippy::cast_possible_truncation)]
                        ui.add(
                            egui::ProgressBar::new((classeur.pourcentage() / 100.0) as f32)
                                .desired_height(6.0)
                                .corner_radius(3.0),
                        );
                    });
                });
            })
            .response;

        let reponse = reponse.interact(egui::Sense::click());
        if reponse.hovered() {
            ui.painter().rect_stroke(
                reponse.rect,
                8.0,
                egui::Stroke::new(1.5, ui.visuals().selection.bg_fill),
                egui::StrokeKind::Inside,
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let mut aide = format!(
            "Ouvrir {} — {}\n{}",
            classeur.code,
            classeur.nom_affiche(self.francais),
            classeur.detail_feuilles()
        );
        if let (Some(v), Some(valeurs)) = (self.valeur_de(&classeur.code), &self.valeurs) {
            let detail = valeur::detail(&v, &valeurs.prix_du);
            if !detail.is_empty() {
                aide.push_str("\n\n");
                aide.push_str(&detail);
            }
        }
        reponse.on_hover_text(aide)
    }

    /// La couverture, inscrite sans déformation dans une zone de hauteur fixe.
    fn couverture(&self, ui: &mut egui::Ui, classeur: &Classeur) {
        let zone = egui::vec2(LARGEUR_TUILE, HAUTEUR_COUVERTURE);
        // La zone est réservée EN ENTIER, quoi que l'image mesure : c'est ce
        // qui garde les tuiles alignées quand l'une des couvertures est en
        // paysage.
        let (rect, _) = ui.allocate_exact_size(zone, egui::Sense::hover());

        let cote_max = crate::images::cote_accepte(ui.ctx());
        let Some(couverture) = self
            .couvertures
            .get(&classeur.code)
            .filter(|c| c.taille.0.max(c.taille.1) <= cote_max)
        else {
            ui.painter()
                .rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "📂",
                egui::FontId::proportional(48.0),
                ui.visuals().weak_text_color(),
            );
            self.pastille(ui, rect, classeur);
            return;
        };

        let (largeur, hauteur) = inscrire(couverture.taille, (zone.x, zone.y));
        if largeur <= 0.0 || hauteur <= 0.0 {
            ui.painter()
                .rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
            self.pastille(ui, rect, classeur);
            return;
        }
        let inscrit = egui::Rect::from_center_size(rect.center(), egui::vec2(largeur, hauteur));
        egui::Image::from_bytes(
            format!("bytes://cover/{}", classeur.code),
            egui::load::Bytes::Shared(Arc::clone(&couverture.octets)),
        )
        .corner_radius(4.0)
        .paint_at(ui, inscrit);
        self.pastille(ui, inscrit, classeur);
    }

    /// La valeur des possédées, en pastille dans le coin haut droit de
    /// l'image : sur l'image et non sur la zone, qu'une couverture portrait
    /// ne remplit pas en largeur. Fond sombre translucide, texte blanc —
    /// lisible sur toute couverture, en thème clair comme sombre.
    fn pastille(&self, ui: &egui::Ui, image: egui::Rect, classeur: &Classeur) {
        let Some(texte) = self
            .valeur_de(&classeur.code)
            .and_then(|v| valeur::pastille(&v))
        else {
            return;
        };
        let galee = ui.painter().layout_no_wrap(
            texte,
            egui::FontId::proportional(12.5),
            egui::Color32::WHITE,
        );
        let marge = egui::vec2(7.0, 2.5);
        let taille = galee.size() + marge * 2.0;
        let coin = egui::pos2(image.right() - 6.0, image.top() + 6.0);
        let fond = egui::Rect::from_min_size(egui::pos2(coin.x - taille.x, coin.y), taille);
        ui.painter()
            .rect_filled(fond, taille.y / 2.0, egui::Color32::from_black_alpha(185));
        ui.painter()
            .galley(fond.min + marge, galee, egui::Color32::WHITE);
    }
}

/// « Retirer une rareté », dans le menu d'une tuile : les raretés du classeur,
/// puis celles à y remettre. Rend ce qu'un clic demande.
///
/// Comme ailleurs dans ce menu, une entrée sans effet est montrée mais
/// désactivée, avec la raison en infobulle.
fn menu_des_raretes(ui: &mut egui::Ui, raretes: &Choix) -> Option<Geste> {
    let mut geste = None;
    let rien = raretes.a_retirer.is_empty() && raretes.a_remettre.is_empty();
    ui.add_enabled_ui(!rien, |ui| {
        ui.menu_button("Retirer une rareté", |ui| {
            ui.label(egui::RichText::new("De ce classeur seulement").weak());
            ui.separator();
            for rarete in &raretes.a_retirer {
                let bouton =
                    egui::Button::new(rarete.nom.as_str()).shortcut_text(compte_des_cartes(rarete));
                if ui
                    .add_enabled(rarete.masquees > 0, bouton)
                    .on_hover_text(
                        "Ses cartes n'ont plus de case dans ce classeur, sauf celles que vous \
                         possédez. Les autres classeurs ne changent pas.",
                    )
                    .on_disabled_hover_text(
                        "Vous possédez toutes ses cartes : elles gardent leur case",
                    )
                    .clicked()
                {
                    geste = Some(Geste::Retirer(rarete.clone()));
                }
            }
            if !raretes.a_remettre.is_empty() {
                ui.separator();
            }
            for rarete in &raretes.a_remettre {
                let bouton = egui::Button::new(format!("Remettre « {} »", rarete.nom))
                    .shortcut_text(compte_des_cartes(rarete));
                if ui
                    .add(bouton)
                    .on_hover_text("Ses cartes reprennent leur case dans ce classeur")
                    .clicked()
                {
                    geste = Some(Geste::Remettre(rarete.clone()));
                }
            }
        })
        .response
        .on_disabled_hover_text("Ce classeur n'a aucune rareté à retirer");
    });
    geste
}

/// Les cartes d'une rareté dans le classeur, à droite de son nom : toutes, et
/// celles qu'on possède.
fn compte_des_cartes(rarete: &Retiree) -> String {
    let s = |n: usize| if n > 1 { "s" } else { "" };
    let toutes = rarete.masquees + rarete.gardees;
    let mut texte = format!("{toutes} carte{}", s(toutes));
    if rarete.gardees > 0 {
        let gardees = rarete.gardees;
        texte.push_str(&format!(", {gardees} possédée{}", s(gardees)));
    }
    texte
}

fn origine(o: OrigineCouverture) -> &'static str {
    match o {
        OrigineCouverture::Booster => "cover booster",
        OrigineCouverture::Carte => "cover carte",
        OrigineCouverture::Dossier => "cover dossier",
        OrigineCouverture::Aucune => "sans cover",
    }
}

fn part(numerateur: usize, denominateur: usize) -> f64 {
    if denominateur == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    {
        numerateur as f64 / denominateur as f64 * 100.0
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    const ZONE: (f32, f32) = (LARGEUR_TUILE, HAUTEUR_COUVERTURE);

    fn installation() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let racine = tmp.path().to_path_buf();
        std::fs::create_dir_all(Paths::depuis_racine(&racine).classeurs()).unwrap();
        (tmp, racine)
    }

    fn classeur(paths: &Paths, code: &str) {
        std::fs::create_dir_all(paths.dossier_classeur(code)).unwrap();
        let conn = ygo_db::rusqlite::Connection::open(paths.classeur_db(code)).unwrap();
        conn.execute(
            "CREATE TABLE cards (name TEXT, set_code TEXT, rarity TEXT, quantite INTEGER)",
            (),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO cards VALUES ('X', 'RA05-EN001', 'Rare', 1)",
            (),
        )
        .unwrap();
    }

    /// Un vrai classeur : (rareté, quantité) par ligne.
    fn classeur_de(paths: &Paths, code: &str, lignes: &[(&str, i64)]) {
        std::fs::create_dir_all(paths.dossier_classeur(code)).unwrap();
        let conn = ygo_db::rusqlite::Connection::open(paths.classeur_db(code)).unwrap();
        ygo_db::schema::creer_tout(&conn, ygo_db::schema::DDL_CLASSEUR).unwrap();
        for (rarete, quantite) in lignes {
            conn.execute(
                "INSERT INTO cards (name, set_code, rarity, quantite, possessed) \
                 VALUES ('X', 'LOCH-JP001', ?1, ?2, ?2 > 0)",
                (rarete, quantite),
            )
            .unwrap();
        }
    }

    /// La grille de l'accueil, jouée image par image dans un contexte sans
    /// fenêtre.
    struct Banc {
        ctx: egui::Context,
        temps: f64,
        formes: Vec<egui::epaint::ClippedShape>,
    }

    impl Banc {
        fn nouveau(e: &mut EcranAccueil) -> Self {
            let mut banc = Self {
                ctx: egui::Context::default(),
                temps: 0.0,
                formes: Vec::new(),
            };
            for _ in 0..3 {
                banc.image(e, Vec::new());
            }
            banc
        }

        fn image(&mut self, e: &mut EcranAccueil, events: Vec<egui::Event>) {
            self.temps += 0.05;
            let entree = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 900.0),
                )),
                time: Some(self.temps),
                events,
                ..Default::default()
            };
            let mut sortie = self.ctx.run_ui(entree, |racine| e.grille(racine));
            // Sans moteur de rendu, personne ne consomme les textures.
            sortie.textures_delta.clear();
            self.formes = sortie.shapes;
        }

        /// Le rectangle d'un texte de la dernière image, s'il est dessiné.
        fn rect_de(&self, texte: &str) -> Option<egui::Rect> {
            fn chercher(forme: &egui::Shape, texte: &str) -> Option<egui::Rect> {
                match forme {
                    egui::Shape::Text(t) if t.galley.text() == texte => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    egui::Shape::Vec(formes) => formes.iter().find_map(|f| chercher(f, texte)),
                    _ => None,
                }
            }
            self.formes.iter().find_map(|c| chercher(&c.shape, texte))
        }

        /// Un clic complet au centre d'un texte.
        fn cliquer(&mut self, e: &mut EcranAccueil, texte: &str, button: egui::PointerButton) {
            let pos = self
                .rect_de(texte)
                .unwrap_or_else(|| panic!("« {texte} » n'est pas dessiné"))
                .center();
            let appui = |pressed| egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for events in [
                vec![egui::Event::PointerMoved(pos)],
                vec![appui(true)],
                vec![appui(false)],
                Vec::new(),
            ] {
                self.image(e, events);
            }
            self.temps += 1.0;
        }

        /// Clic droit sur une tuile, puis une entrée de « Retirer une rareté ».
        fn choisir(&mut self, e: &mut EcranAccueil, code: &str, entree: &str) {
            self.cliquer(e, code, egui::PointerButton::Secondary);
            self.cliquer(e, "Retirer une rareté", egui::PointerButton::Primary);
            self.cliquer(e, entree, egui::PointerButton::Primary);
        }
    }

    #[test]
    fn le_menu_compte_toutes_les_cartes_d_une_rarete() {
        let rarete = |masquees, gardees| Retiree {
            nom: "Ultra Rare".to_owned(),
            masquees,
            gardees,
            partout: false,
        };
        assert_eq!(compte_des_cartes(&rarete(1, 0)), "1 carte");
        assert_eq!(compte_des_cartes(&rarete(18, 0)), "18 cartes");
        assert_eq!(compte_des_cartes(&rarete(1, 1)), "2 cartes, 1 possédée");
        assert_eq!(
            compte_des_cartes(&rarete(19, 37)),
            "56 cartes, 37 possédées"
        );
    }

    /// « Grandmaster, j'en veux plus, mais uniquement sur le display que j'ai
    /// choisi » : le clic droit sur une tuile la retire de ce classeur, et de
    /// lui seul ; le même menu l'y remet.
    #[test]
    fn le_clic_droit_retire_une_rarete_d_un_seul_classeur() {
        let (_tmp, racine) = installation();
        let paths = Paths::depuis_racine(&racine);
        let lignes = [
            ("Ultra Rare", 0),
            ("Grand Master Rare", 0),
            ("Grand Master Rare", 1),
        ];
        classeur_de(&paths, "LOCH-JP", &lignes);
        classeur_de(&paths, "LOCR-JP", &lignes);
        let mut e = EcranAccueil::ouvrir(racine);
        let totaux = |e: &EcranAccueil| -> Vec<(String, usize)> {
            e.classeurs
                .iter()
                .map(|c| (c.code.clone(), c.total))
                .collect()
        };
        let attendu = |loch| vec![("LOCH-JP".to_owned(), loch), ("LOCR-JP".to_owned(), 3)];
        assert_eq!(totaux(&e), attendu(3));

        let mut banc = Banc::nouveau(&mut e);
        banc.choisir(&mut e, "LOCH-JP", "Grand Master Rare");
        assert_eq!(totaux(&e), attendu(2), "la possédée garde sa case");
        assert_eq!(
            e.message_csv.take(),
            Some((
                "LOCH-JP — « Grand Master Rare » (1 carte, 1 possédée gardée) \
                 retirée de ce classeur"
                    .to_owned(),
                false
            ))
        );
        assert!(banc.rect_de("Retirer une rareté").is_none(), "menu refermé");
        assert!(e.menu.is_none(), "il se relira à la prochaine ouverture");

        banc.choisir(&mut e, "LOCH-JP", "Remettre « Grand Master Rare »");
        assert_eq!(totaux(&e), attendu(3));
        assert_eq!(
            e.message_csv.take(),
            Some((
                "LOCH-JP — « Grand Master Rare » remise dans ce classeur".to_owned(),
                false
            ))
        );
    }

    /// Une rareté dont on possède toutes les cartes ne se retire pas : elles
    /// garderaient leur case, et le clic semblerait sans effet.
    #[test]
    fn une_rarete_toute_possedee_ne_se_retire_pas() {
        let (_tmp, racine) = installation();
        let paths = Paths::depuis_racine(&racine);
        classeur_de(&paths, "LOCH-JP", &[("Ultra Rare", 0), ("Super Rare", 1)]);
        let mut e = EcranAccueil::ouvrir(racine);
        let mut banc = Banc::nouveau(&mut e);
        banc.choisir(&mut e, "LOCH-JP", "Super Rare");
        assert_eq!(e.message_csv, None);
        let choix = raretes_retirees::choix_du_classeur(&paths, "LOCH-JP");
        assert!(choix.a_remettre.is_empty());
    }

    /// Les créations réclamées par l'import se consomment aussi.
    #[test]
    fn les_creations_de_l_import_se_consomment() {
        let (_tmp, racine) = installation();
        let mut ecran = EcranAccueil::ouvrir(racine);
        assert!(ecran.creations_csv_demandees().is_empty());
        ecran.creations_csv = vec!["BLTR".to_owned(), "RA03".to_owned()];
        assert_eq!(ecran.creations_csv_demandees().len(), 2);
        assert!(
            ecran.creations_csv_demandees().is_empty(),
            "une seule fois — sinon l'application les recréerait à chaque image"
        );
    }

    /// L'accueil et l'inventaire montrent le **même** panneau, pas deux
    /// copies : leurs identifiants diffèrent, leur comportement non.
    #[test]
    fn l_accueil_porte_son_propre_panneau_csv() {
        let (_tmp, racine) = installation();
        let mut ecran = EcranAccueil::ouvrir(racine);
        assert_eq!(ecran.csv.face(), crate::csv::Face::Fermee);
        ecran.csv.basculer(crate::csv::Face::Import);
        assert_eq!(ecran.csv.face(), crate::csv::Face::Import);
    }

    /// La demande de statistiques se consomme aussi.
    #[test]
    fn la_demande_de_statistiques_se_consomme() {
        let (_tmp, racine) = installation();
        let mut ecran = EcranAccueil::ouvrir(racine);
        ecran.stats = true;
        assert!(ecran.demande_stats());
        assert!(!ecran.demande_stats(), "une seule fois");
    }

    /// La demande d'inventaire se consomme, comme les autres.
    #[test]
    fn la_demande_d_inventaire_se_consomme() {
        let (_tmp, racine) = installation();
        let mut ecran = EcranAccueil::ouvrir(racine);
        ecran.inventaire = true;
        assert!(ecran.demande_inventaire());
        assert!(!ecran.demande_inventaire(), "une seule fois");
    }

    /// Les demandes se consomment : l'application ne rouvre pas la corbeille
    /// à chaque image parce qu'elle a été demandée une fois.
    #[test]
    fn la_demande_de_corbeille_se_consomme() {
        let (_tmp, racine) = installation();
        let mut ecran = EcranAccueil::ouvrir(racine);
        ecran.voir_corbeille = true;
        assert!(ecran.demande_corbeille());
        assert!(!ecran.demande_corbeille(), "une seule fois");
    }

    /// Le compte suit ce que la corbeille contient — et il le suit **au
    /// rechargement**, pas seulement à l'ouverture : c'est après une
    /// suppression que le bouton doit apparaître, sans quitter l'accueil.
    #[test]
    fn le_compte_de_la_corbeille_est_relu_au_rechargement() {
        let (_tmp, racine) = installation();
        let paths = Paths::depuis_racine(&racine);
        classeur(&paths, "RA05");

        let mut ecran = EcranAccueil::ouvrir(racine);
        assert_eq!(ecran.corbeille(), 0, "rien à l'ouverture");

        ygo_app::suppression::vers_corbeille(&paths, "RA05", "2026-08-29_120000").unwrap();
        ecran.recharger();
        assert_eq!(ecran.corbeille(), 1, "la suppression se voit sans quitter");

        ygo_app::suppression::restaurer(&paths, "RA05_2026-08-29_120000").unwrap();
        ecran.recharger();
        assert_eq!(ecran.corbeille(), 0, "et la restauration aussi");
    }

    /// Le ratio est conservé, dans les deux orientations. C'est la propriété
    /// que `paint_at` seul ne garantissait pas — et le défaut « cartes
    /// aplaties » que le Python avait mis six cycles à corriger.
    #[test]
    fn le_ratio_est_conserve() {
        for image in [(997, 692), (338, 614), (511, 902), (1, 3000), (4000, 1)] {
            let (l, h) = inscrire(image, ZONE);
            #[allow(clippy::cast_precision_loss)]
            let attendu = image.0 as f32 / image.1 as f32;
            assert!(
                (l / h - attendu).abs() < 1e-3,
                "{image:?} → {l}×{h}, ratio {} au lieu de {attendu}",
                l / h
            );
        }
    }

    /// L'image tient dans la zone, et la touche par une dimension au moins :
    /// ni débordement, ni image inutilement petite.
    #[test]
    fn l_image_tient_dans_la_zone_et_la_touche() {
        for image in [(997, 692), (338, 614), (511, 902), (220, 230)] {
            let (l, h) = inscrire(image, ZONE);
            assert!(
                l <= ZONE.0 + 1e-3 && h <= ZONE.1 + 1e-3,
                "{image:?} déborde"
            );
            let touche = (l - ZONE.0).abs() < 1e-3 || (h - ZONE.1).abs() < 1e-3;
            assert!(touche, "{image:?} → {l}×{h} ne touche aucun bord");
        }
    }

    /// Le cas `LDK2`, qui est le défaut à corriger : une couverture paysage
    /// laisse du vide en haut et en bas, et c'est normal — ce qui ne l'est pas,
    /// c'est que la tuile rétrécisse d'autant. La zone étant réservée en
    /// entier, la hauteur inscrite est **inférieure** à la zone, et la tuile
    /// n'en sait rien.
    #[test]
    fn une_couverture_paysage_laisse_du_vide_sans_reduire_la_zone() {
        let (l, h) = inscrire((997, 692), ZONE);
        assert!((l - LARGEUR_TUILE).abs() < 1e-3, "la largeur contraint");
        assert!(
            h < HAUTEUR_COUVERTURE - 50.0,
            "il reste du vide vertical : {h} sur {HAUTEUR_COUVERTURE}"
        );
    }

    /// Une couverture portrait, elle, est contrainte par la hauteur.
    #[test]
    fn une_couverture_portrait_est_contrainte_par_la_hauteur() {
        let (l, h) = inscrire((511, 902), ZONE);
        assert!((h - HAUTEUR_COUVERTURE).abs() < 1e-3);
        assert!(l < LARGEUR_TUILE);
    }

    /// Une image plus petite que la zone est **agrandie**, sans quoi elle
    /// laisserait un trou dans la grille.
    ///
    /// # Ce test a d'abord menti
    ///
    /// Il employait `RA05`, 338 × 614, en la disant « petite ». Elle est plus
    /// grande que la zone (220 × 230) dans les **deux** dimensions : elle est
    /// donc réduite, et le test passait avec ou sans l'agrandissement — une
    /// mutation plafonnant l'échelle à 1 ne le faisait pas broncher. Il faut
    /// une image réellement plus petite, et aucune des neuf couvertures
    /// réelles ne l'est : d'où la vignette inventée.
    #[test]
    fn une_petite_image_est_agrandie() {
        let (l, h) = inscrire((110, 115), ZONE);
        assert!(
            (l - LARGEUR_TUILE).abs() < 1e-3 && (h - HAUTEUR_COUVERTURE).abs() < 1e-3,
            "la vignette est doublée pour remplir la zone : {l}×{h}"
        );

        // Et les vraies couvertures, elles, sont bien réduites.
        let (l, h) = inscrire((338, 614), ZONE);
        assert!(l < 338.0 && h < 614.0, "RA05 est réduite, pas agrandie");
        assert!(
            (h - HAUTEUR_COUVERTURE).abs() < 1e-3,
            "elle remplit la hauteur"
        );
    }

    /// Ce que le décodeur n'a pas su mesurer ne produit pas un rectangle
    /// infini.
    #[test]
    fn une_taille_nulle_ne_produit_pas_de_rectangle() {
        assert_eq!(inscrire((0, 100), ZONE), (0.0, 0.0));
        assert_eq!(inscrire((100, 0), ZONE), (0.0, 0.0));
        assert_eq!(inscrire((0, 0), ZONE), (0.0, 0.0));
        assert_eq!(inscrire((100, 100), (0.0, 230.0)), (0.0, 0.0));
        assert_eq!(inscrire((100, 100), (220.0, -1.0)), (0.0, 0.0));
    }
}
