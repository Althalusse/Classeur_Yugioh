// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! L'écran de création d'un classeur : choisir un set.
//!
//! Portage de `ui/ecran_selecteur_set.py`. La matière vient de
//! [`ygo_app::selecteur`], éprouvé sans fenêtre.
//!
//! # La liste se charge sur un fil, et ce n'est pas de la précaution
//!
//! Mesuré sur la `cardinfo.db` réelle — 163 Mo, 1 507 sets — les deux requêtes
//! d'agrégat prennent **708 ms**. Les tenir dans la boucle de rendu figerait la
//! fenêtre presque une seconde à chaque ouverture de l'écran. Elle est donc
//! lue une fois, sur un fil, et l'écran affiche son attente.
//!
//! # L'écran part vide, à dessein
//!
//! `ecran_selecteur_set.py` documente pourquoi : afficher mille cinq cents
//! sets d'un coup ne rend service à personne et coûte le prix de mille cinq
//! cents widgets. En dessous de deux caractères, la liste reste vide et le
//! dit — ce n'est pas « aucun résultat ».
//!
//! # Les sets hors base arrivent après, sans faire attendre — 2026-11-01
//!
//! Les sets que la base n'a pas (cf. [`ygo_app::sets_hors_base`]) sont lus
//! dans un fichier que la MAJ BDD calcule. S'il manque ou date de plus de deux
//! jours, le fil envoie d'abord la liste de la base — l'écran est utilisable
//! aussitôt — puis la recalcule d'après YGOPRODeck et envoie la liste
//! complétée, qui remplace la première.
//!
//! # Un set que personne ne propose : Yugipedia — 2026-11-26
//!
//! Un set OCG sorti après la base et inconnu d'YGOPRODeck (« Original Artwork
//! Collection ») n'est dans aucune liste. Sous les résultats, « Chercher … sur
//! Yugipedia » cherche le terme tapé — code ou nom du set —, sur un fil
//! (cf. [`ygo_app::sets_yugipedia`]) ; trouvé, le set est retenu et la liste,
//! relue, le montre — marqué « via Yugipedia », créable comme un autre.
//!
//! # Les sets OCG récents, proposés d'office — 2026-11-26
//!
//! Après la liste de la base (et celle d'YGOPRODeck), le fil relève la
//! chronologie des sets de Yugipedia (`sets_yugipedia::actualiser`, page
//! gardée une semaine dans le cache) : les sets OCG sortis depuis le gel de la
//! base et que rien ne propose sont retenus, et la liste relue les montre
//! sans qu'on ait rien tapé. La recherche à la main reste pour un set que la
//! chronologie n'a pas encore.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

use eframe::egui;
use ygo_app::selecteur::{self, SetDisponible, MAX_RESULTATS, MIN_RECHERCHE};
use ygo_app::sets_hors_base;
use ygo_core::config::Config;
use ygo_core::paths::Paths;

/// L'état du chargement de la liste.
enum Chargement {
    /// Le fil travaille.
    EnCours(Receiver<Vec<SetDisponible>>),
    /// La liste est là.
    Prete(Vec<SetDisponible>),
}

/// L'écran de sélection d'un set.
pub struct EcranSelecteur {
    chargement: Chargement,
    /// La liste complétée des sets hors base, quand le fil la recalcule après
    /// avoir envoyé celle de la base.
    suite: Option<Receiver<Vec<SetDisponible>>>,
    terme: String,
    focus: bool,

    /// Le set qu'un clic demande à créer.
    creer: Option<String>,
    /// Les sets lancés depuis l'ouverture de cet écran.
    ///
    /// L'écran ne se referme plus après une création (retour d'usage du
    /// 2026-09-05 : « il faudrait rester sur la page de création si
    /// l'utilisateur veut créer plusieurs classeurs d'un coup »). Il faut donc
    /// qu'il montre ce qu'il a déjà lancé — sans quoi, la liste étant
    /// inchangée, rien ne distinguerait un clic pris en compte d'un clic
    /// perdu.
    lances: Vec<String>,
    /// Un retour a été demandé.
    retour: bool,
    /// Les artworks Yugipedia seront-ils complétés à la création ?
    avec_artworks: bool,
    /// L'installation — la recherche Yugipedia y écrit le set qu'elle trouve.
    racine: PathBuf,
    /// Les noms de sets sont-ils montrés en français ?
    francais: bool,
    /// La recherche d'un set sur Yugipedia.
    yugipedia: RechercheYugipedia,
}

/// La recherche d'un set OCG sur Yugipedia, quand la liste ne l'a pas.
#[derive(Default)]
struct RechercheYugipedia {
    /// Le fil qui cherche, tant qu'il n'a pas répondu.
    en_cours: Option<Receiver<ReponseYugipedia>>,
    /// Le terme cherché.
    terme: String,
    /// Ce que la dernière recherche a donné, à dire sous la liste.
    message: Option<String>,
}

/// Ce que rend le fil de la recherche : le mot pour l'utilisateur et, quand
/// un set a été retenu, la liste relue qui le contient.
struct ReponseYugipedia {
    message: String,
    sets: Option<Vec<SetDisponible>>,
}

impl std::fmt::Debug for EcranSelecteur {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EcranSelecteur")
            .field("terme", &self.terme)
            .finish_non_exhaustive()
    }
}

impl EcranSelecteur {
    /// Ouvre l'écran et lance la lecture de la liste en arrière-plan.
    #[must_use]
    pub fn ouvrir(racine: PathBuf, ctx: egui::Context) -> Self {
        let racine_ecran = racine.clone();
        let paths = Paths::depuis_racine(&racine);
        let config = Config::charger(paths.app_config());
        let francais = config.langue().code() == "FR";
        let avec_artworks = config.completer_artworks_yugipedia();

        let (envoi, reception) = std::sync::mpsc::channel();
        let lecture = std::thread::Builder::new()
            .name("ygo-sets".to_owned())
            .spawn(move || {
                let debut = std::time::Instant::now();
                let sets = selecteur::lister(&paths, francais).unwrap_or_default();
                println!(
                    "sélecteur — {} sets lus en {:?}",
                    sets.len(),
                    debut.elapsed()
                );
                // Sans base, rien à compléter : l'écran dit déjà quoi faire.
                let base_lue = !sets.is_empty();
                let completer = base_lue && sets_hors_base::a_rafraichir(&paths);
                let proposes: HashSet<String> = sets
                    .iter()
                    .filter(|s| !s.via_yugipedia)
                    .map(|s| s.code.clone())
                    .collect();
                let _ = envoi.send(sets);
                ctx.request_repaint();
                let relire = || {
                    let sets = selecteur::lister(&paths, francais).unwrap_or_default();
                    let _ = envoi.send(sets);
                    ctx.request_repaint();
                };
                if completer && rafraichir_hors_base(&paths) {
                    relire();
                }
                // Chaque liste envoyée remplace la précédente (`recevoir`).
                if base_lue && relever_sets_ocg(&paths, &proposes) {
                    relire();
                }
            });
        if let Err(e) = lecture {
            tracing::error!(erreur = %e, "lecture des sets non démarrée");
        }

        Self {
            chargement: Chargement::EnCours(reception),
            suite: None,
            terme: String::new(),
            focus: true,
            creer: None,
            lances: Vec::new(),
            retour: false,
            avec_artworks,
            racine: racine_ecran,
            francais,
            yugipedia: RechercheYugipedia::default(),
        }
    }

    /// Reprend la demande de création.
    pub fn creation_demandee(&mut self) -> Option<String> {
        self.creer.take()
    }

    /// Reprend la demande de retour.
    pub fn retour_demande(&mut self) -> bool {
        std::mem::take(&mut self.retour)
    }

    /// Les artworks doivent-ils être complétés à la création ?
    #[must_use]
    pub fn avec_artworks(&self) -> bool {
        self.avec_artworks
    }

    /// Récupère la liste si le fil l'a rendue — puis, le cas échéant, la
    /// liste complétée des sets hors base, qui remplace la première.
    fn recevoir(&mut self) {
        if let Chargement::EnCours(reception) = &self.chargement {
            match reception.try_recv() {
                Ok(sets) => {
                    let avant = std::mem::replace(&mut self.chargement, Chargement::Prete(sets));
                    // Le même canal porte l'éventuelle liste complétée.
                    if let Chargement::EnCours(reception) = avant {
                        self.suite = Some(reception);
                    }
                }
                Err(TryRecvError::Empty) => {}
                // Le fil est mort sans rien envoyer : liste vide plutôt
                // qu'attente éternelle.
                Err(TryRecvError::Disconnected) => {
                    self.chargement = Chargement::Prete(Vec::new());
                }
            }
            return;
        }
        if let Some(suite) = &self.suite {
            match suite.try_recv() {
                // Une liste vide ne remplace pas une liste pleine : la
                // relecture a échoué, la première reste juste.
                Ok(sets) if sets.is_empty() => {}
                Ok(sets) => self.chargement = Chargement::Prete(sets),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.suite = None,
            }
        }
    }

    /// Lance la recherche du terme tapé sur Yugipedia, sur un fil.
    fn chercher_sur_yugipedia(&mut self, ctx: egui::Context) {
        let terme = self.terme.trim().to_owned();
        if terme.is_empty() || self.yugipedia.en_cours.is_some() {
            return;
        }
        let paths = Paths::depuis_racine(&self.racine);
        let francais = self.francais;
        let nom = terme.clone();
        let (envoi, reception) = std::sync::mpsc::channel();
        let fil = std::thread::Builder::new()
            .name("ygo-yugipedia".to_owned())
            .spawn(move || {
                let _ = envoi.send(rechercher_yugipedia(&paths, &nom, francais));
                ctx.request_repaint();
            });
        match fil {
            Ok(_) => {
                self.yugipedia = RechercheYugipedia {
                    en_cours: Some(reception),
                    terme,
                    message: None,
                };
            }
            Err(e) => self.yugipedia.message = Some(format!("Recherche non lancée : {e}")),
        }
    }

    /// Récupère la réponse de la recherche Yugipedia : son message, et la
    /// liste relue qui remplace la précédente quand un set a été retenu.
    fn recevoir_yugipedia(&mut self) {
        let Some(reception) = &self.yugipedia.en_cours else {
            return;
        };
        match reception.try_recv() {
            Ok(reponse) => {
                self.yugipedia.en_cours = None;
                self.yugipedia.message = Some(reponse.message);
                if let Some(sets) = reponse.sets.filter(|s| !s.is_empty()) {
                    self.chargement = Chargement::Prete(sets);
                }
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.yugipedia.en_cours = None;
                self.yugipedia.message = Some("La recherche s'est interrompue.".to_owned());
            }
        }
    }
}

impl eframe::App for EcranSelecteur {
    fn ui(&mut self, racine: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.recevoir();
        self.recevoir_yugipedia();
        self.barre_du_haut(racine);
        self.bandeau_lances(racine);
        let mut chercher = false;
        egui::CentralPanel::default().show(racine, |ui| {
            let Chargement::Prete(sets) = &self.chargement else {
                ui.vertical_centered(|ui| {
                    ui.add_space(96.0);
                    ui.spinner();
                    ui.add_space(8.0);
                    ui.label("Lecture des sets…");
                    ui.small("cardinfo.db déclare plus de mille cinq cents sets");
                });
                return;
            };

            if sets.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(96.0);
                    ui.heading("Aucun set disponible.");
                    ui.label(
                        "cardinfo.db est absente ou n'a pas été initialisée.",
                    );
                    ui.add_space(4.0);
                    ui.small(
                        "Options ▸ Base de référence ▸ Construire la base — \
                         environ 35 Mo, moins d'une minute.",
                    );
                });
                return;
            }

            let resultats = selecteur::filtrer(sets, &self.terme, MAX_RESULTATS);
            if resultats.trop_court {
                ui.vertical_centered(|ui| {
                    ui.add_space(64.0);
                    ui.label(format!(
                        "Tapez au moins {MIN_RECHERCHE} caractères — code ou nom du set."
                    ));
                    ui.add_space(4.0);
                    ui.small(format!("{} sets connus", sets.len()));
                });
                return;
            }

            if resultats.sets.is_empty() {
                ui.vertical_centered(|ui| {
                    ui.add_space(64.0);
                    ui.heading(format!("Aucun set ne correspond à « {} ».", self.terme.trim()));
                    chercher = ligne_yugipedia(ui, &self.terme, &self.yugipedia);
                });
                return;
            }

            let mut demande: Option<String> = None;
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(8.0);
                if resultats.tronquee() {
                    ui.label(format!(
                        "{} correspondances — les {} premières sont montrées. Affinez la recherche.",
                        resultats.total,
                        resultats.sets.len()
                    ));
                    ui.add_space(8.0);
                }
                for set in &resultats.sets {
                    if carte_set(ui, set, self.lances.contains(&set.code)) {
                        demande = Some(set.code.clone());
                    }
                }
                chercher = ligne_yugipedia(ui, &self.terme, &self.yugipedia);
            });
            if let Some(code) = demande {
                if !self.lances.contains(&code) {
                    self.lances.push(code.clone());
                }
                self.creer = Some(code);
            }
        });
        if chercher {
            self.chercher_sur_yugipedia(racine.ctx().clone());
        }
    }
}

impl EcranSelecteur {
    /// Ce que l'écran a déjà lancé, et ce qu'il en advient.
    ///
    /// Sans cette ligne, rester sur l'écran après une création serait pire que
    /// le quitter : la liste ne bouge pas, le classeur naît ailleurs, et rien
    /// ne dirait que le clic a porté.
    fn bandeau_lances(&self, racine: &mut egui::Ui) {
        if self.lances.is_empty() {
            return;
        }
        egui::Panel::top("lances-selecteur").show(racine, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!(
                    "✔ {} classeur(s) lancé(s)",
                    self.lances.len()
                )));
                ui.add_space(8.0);
                ui.small(self.lances.join(", "));
                ui.add_space(12.0);
                ui.small(
                    "ils se créent en arrière-plan — l'avancement est en haut, \
                     et ils apparaissent à l'accueil au fur et à mesure",
                );
            });
            ui.add_space(6.0);
        });
    }

    fn barre_du_haut(&mut self, racine: &mut egui::Ui) {
        egui::Panel::top("entete-selecteur").show(racine, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("◀ Mes classeurs").clicked() {
                    self.retour = true;
                }
                ui.add_space(8.0);
                ui.heading("Nouveau classeur");
                ui.add_space(16.0);
                let champ = ui.add(
                    egui::TextEdit::singleline(&mut self.terme)
                        .hint_text("code ou nom du set…")
                        .desired_width(260.0),
                );
                // Le curseur est dans le champ dès l'ouverture : on vient ici
                // pour chercher, pas pour cliquer dans une case d'abord.
                if std::mem::take(&mut self.focus) {
                    champ.request_focus();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.checkbox(&mut self.avec_artworks, "artworks Yugipedia")
                        .on_hover_text(
                            "Complète les variantes d'illustration après la création. \
                             Demande le réseau et allonge la création.",
                        );
                });
            });
            ui.add_space(8.0);
        });
    }
}

/// Recalcule `bdd/sets_hors_base.json` d'après YGOPRODeck. Rend `true` si
/// le fichier a changé de contenu — sans quoi la liste n'est pas relue.
///
/// Sur le fil du sélecteur, jamais sur celui du rendu. `cardsets.php` est
/// gardé deux jours dans le cache HTTP : le plus souvent, rien ne part.
fn rafraichir_hors_base(paths: &Paths) -> bool {
    let avant = sets_hors_base::lire(paths);
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(erreur = %e, "sets hors base : runtime indisponible");
            return false;
        }
    };
    let client = match ygo_sources::ClientHttp::new() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(erreur = %e, "sets hors base : client HTTP indisponible");
            return false;
        }
    };
    match runtime.block_on(sets_hors_base::rafraichir(paths, &client)) {
        Ok(apres) => apres != avant,
        Err(e) => {
            tracing::warn!(erreur = %e, "sets hors base : liste non recalculée");
            false
        }
    }
}

/// Retient d'office les sets OCG récents d'après la chronologie Yugipedia
/// ([`ygo_app::sets_yugipedia::actualiser`]) — sur le fil du sélecteur, jamais
/// sur celui du rendu. Rend `true` si des sets ont été ajoutés : la liste est
/// alors relue.
///
/// La chronologie est gardée une semaine dans le cache HTTP : le plus souvent,
/// rien ne part.
fn relever_sets_ocg(paths: &Paths, proposes: &HashSet<String>) -> bool {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(erreur = %e, "sets OCG récents : runtime indisponible");
            return false;
        }
    };
    let client = match ygo_sources::ClientHttp::new() {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(erreur = %e, "sets OCG récents : client HTTP indisponible");
            return false;
        }
    };
    match runtime.block_on(ygo_app::sets_yugipedia::actualiser(
        paths, &client, proposes,
    )) {
        Ok(nouveaux) => !nouveaux.is_empty(),
        Err(e) => {
            tracing::warn!(erreur = %e, "sets OCG récents : chronologie non relue");
            false
        }
    }
}

/// Cherche un set sur Yugipedia — sur le fil de la recherche, jamais sur
/// celui du rendu. Le cache HTTP, activé au démarrage, garde la réponse
/// trente jours.
fn rechercher_yugipedia(paths: &Paths, nom: &str, francais: bool) -> ReponseYugipedia {
    use ygo_app::sets_yugipedia::{self, Recherche};

    let echec = |message: String| ReponseYugipedia {
        message,
        sets: None,
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(e) => return echec(format!("Recherche impossible : {e}")),
    };
    let client = match ygo_sources::ClientHttp::new() {
        Ok(c) => c,
        Err(e) => return echec(format!("Recherche impossible : {e}")),
    };
    match runtime.block_on(sets_yugipedia::chercher(paths, &client, nom)) {
        Ok(Recherche::Trouve(set)) => ReponseYugipedia {
            message: format!(
                "Trouvé sur Yugipedia : {} — {}, {} numéros. « Créer » le bâtit depuis sa \
                 liste de cartes.",
                set.code, set.nom, set.nb_cartes
            ),
            sets: selecteur::lister(paths, francais).ok(),
        },
        Ok(Recherche::DejaDansLaBase(code)) => echec(format!(
            "« {code} » est déjà dans la liste : cherchez-le par son code."
        )),
        Ok(Recherche::PageIntrouvable) => echec(format!(
            "Rien sur Yugipedia pour « {nom} » : ni set OCG à ce code, ni liste de cartes OCG \
             à ce nom. Tapez le code du set (« YAC1 ») ou son nom anglais, tel que Yugipedia \
             l'écrit (« Original Artwork Collection »)."
        )),
        Ok(Recherche::Plusieurs(noms)) => echec(format!(
            "Plusieurs sets commencent ainsi sur Yugipedia : {}. Tapez le nom complet.",
            noms.join(" · ")
        )),
        Ok(Recherche::SansNumero(titre)) => echec(format!(
            "{titre} : aucun numéro de carte japonais exploitable."
        )),
        Err(e) => echec(format!("Yugipedia n'a pas répondu : {e}")),
    }
}

/// La ligne qui propose de chercher le terme sur Yugipedia, et ce que la
/// dernière recherche a donné. Rend `true` si la recherche est demandée.
fn ligne_yugipedia(ui: &mut egui::Ui, terme: &str, recherche: &RechercheYugipedia) -> bool {
    let mut demande = false;
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if recherche.en_cours.is_some() {
            ui.spinner();
            ui.label(format!(
                "Recherche de « {} » sur Yugipedia…",
                recherche.terme
            ));
        } else {
            ui.label(egui::RichText::new("Pas dans la liste ?").weak());
            if ui
                .button(format!("Chercher « {} » sur Yugipedia", terme.trim()))
                .on_hover_text(
                    "Les sets OCG récents absents de la base sont proposés d'office, \
                     d'après la chronologie de Yugipedia (relue chaque semaine). Pour \
                     un set plus récent encore : tapez son code (« YAC1 ») ou son nom \
                     anglais, tel que Yugipedia l'écrit (« Original Artwork \
                     Collection »). Le classeur sera bâti depuis sa liste de cartes.",
                )
                .clicked()
            {
                demande = true;
            }
        }
    });
    if let Some(message) = &recherche.message {
        ui.add_space(4.0);
        ui.label(egui::RichText::new(message.as_str()).small());
    }
    demande
}

/// Une carte de set. Rend `true` si la création est demandée.
fn carte_set(ui: &mut egui::Ui, set: &SetDisponible, lance: bool) -> bool {
    let mut demande = false;
    egui::Frame::group(ui.style())
        .corner_radius(6.0)
        .inner_margin(10.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width() - 24.0);
            ui.horizontal(|ui| {
                ui.add_sized(
                    [110.0, 20.0],
                    egui::Label::new(egui::RichText::new(set.code.as_str()).strong().monospace()),
                );
                ui.add_space(8.0);
                if set.via_api {
                    ui.label(egui::RichText::new("via YGOPRODeck").small().weak())
                        .on_hover_text(
                            "Set sorti après la dernière base de référence : il sera créé \
                             depuis YGOPRODeck, puis complété par Yugipedia.",
                        );
                    ui.add_space(4.0);
                }
                if set.via_yugipedia {
                    ui.label(egui::RichText::new("via Yugipedia").small().weak())
                        .on_hover_text(
                            "Set OCG absent de la base et d'YGOPRODeck : il sera bâti depuis \
                             sa liste de cartes Yugipedia — rééditions reprises de la base, \
                             cartes nouvelles décrites par leur fiche, images Yugipedia.",
                        );
                    ui.add_space(4.0);
                }
                ui.add(egui::Label::new(set.nom.as_str()).truncate());

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if set.deja_cree {
                        ui.label(egui::RichText::new("déjà créé").weak());
                    } else if lance {
                        // La liste des sets n'est pas relue à chaque création
                        // — `deja_cree` resterait donc faux, et le bouton
                        // « Créer » réapparaîtrait sur un set déjà lancé.
                        ui.label(egui::RichText::new("✔ lancé").weak());
                    } else if ui.button("Créer").clicked() {
                        demande = true;
                    }
                    ui.add_space(12.0);
                    ui.small(format!("{} cartes", set.nb_cartes));
                });
            });
        });
    ui.add_space(4.0);
    demande
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    /// Le fil qui meurt sans rien envoyer ne doit pas laisser l'écran en
    /// attente pour toujours : il bascule sur une liste vide, qui a son propre
    /// message.
    #[test]
    fn un_fil_mort_ne_laisse_pas_l_ecran_en_attente() {
        let (envoi, reception) = std::sync::mpsc::channel::<Vec<SetDisponible>>();
        let mut ecran = EcranSelecteur {
            chargement: Chargement::EnCours(reception),
            suite: None,
            terme: String::new(),
            focus: false,
            creer: None,
            lances: Vec::new(),
            retour: false,
            avec_artworks: true,
            racine: PathBuf::new(),
            francais: false,
            yugipedia: RechercheYugipedia::default(),
        };
        assert!(matches!(ecran.chargement, Chargement::EnCours(_)));

        drop(envoi);
        ecran.recevoir();
        match &ecran.chargement {
            Chargement::Prete(sets) => assert!(sets.is_empty()),
            Chargement::EnCours(_) => panic!("l'écran attend encore"),
        }
    }

    /// Tant que rien n'arrive, l'écran reste en attente — il ne conclut pas à
    /// une liste vide au premier coup d'œil.
    #[test]
    fn sans_reponse_l_ecran_reste_en_attente() {
        let (_envoi, reception) = std::sync::mpsc::channel::<Vec<SetDisponible>>();
        let mut ecran = EcranSelecteur {
            chargement: Chargement::EnCours(reception),
            suite: None,
            terme: String::new(),
            focus: false,
            creer: None,
            lances: Vec::new(),
            retour: false,
            avec_artworks: true,
            racine: PathBuf::new(),
            francais: false,
            yugipedia: RechercheYugipedia::default(),
        };
        ecran.recevoir();
        assert!(matches!(ecran.chargement, Chargement::EnCours(_)));
    }

    /// Rester sur l'écran après une création n'aurait aucun sens s'il ne
    /// montrait pas ce qu'il a lancé : la liste des sets, elle, ne bouge pas.
    #[test]
    fn les_sets_lances_sont_retenus() {
        let (_envoi, reception) = std::sync::mpsc::channel::<Vec<SetDisponible>>();
        let mut ecran = EcranSelecteur {
            chargement: Chargement::EnCours(reception),
            suite: None,
            terme: String::new(),
            focus: false,
            creer: None,
            lances: Vec::new(),
            retour: false,
            avec_artworks: true,
            racine: PathBuf::new(),
            francais: false,
            yugipedia: RechercheYugipedia::default(),
        };
        assert!(ecran.lances.is_empty());

        // Ce que fait le clic, sans passer par le rendu.
        for code in ["RA05", "LOCR-JP", "RA05"] {
            if !ecran.lances.contains(&code.to_owned()) {
                ecran.lances.push(code.to_owned());
            }
            ecran.creer = Some(code.to_owned());
            assert_eq!(ecran.creation_demandee().as_deref(), Some(code));
        }
        assert_eq!(
            ecran.lances,
            vec!["RA05".to_owned(), "LOCR-JP".to_owned()],
            "deux clics sur le même set n'en font qu'une entrée"
        );
    }

    #[test]
    fn les_demandes_se_consomment() {
        let (_envoi, reception) = std::sync::mpsc::channel::<Vec<SetDisponible>>();
        let mut ecran = EcranSelecteur {
            chargement: Chargement::EnCours(reception),
            suite: None,
            terme: String::new(),
            focus: false,
            creer: Some("RA02".to_owned()),
            lances: vec!["RA02".to_owned()],
            retour: true,
            avec_artworks: true,
            racine: PathBuf::new(),
            francais: false,
            yugipedia: RechercheYugipedia::default(),
        };
        assert_eq!(ecran.creation_demandee().as_deref(), Some("RA02"));
        assert_eq!(ecran.creation_demandee(), None, "une seule fois");
        assert!(ecran.retour_demande());
        assert!(!ecran.retour_demande(), "une seule fois");
    }

    /// La réponse de la recherche Yugipedia : son message est gardé, la
    /// liste relue remplace la précédente ; sans liste, rien ne change ; un
    /// fil mort ne laisse pas l'écran chercher pour toujours.
    #[test]
    fn la_recherche_yugipedia_rend_son_message_et_sa_liste() {
        let (_envoi_liste, reception_liste) = std::sync::mpsc::channel::<Vec<SetDisponible>>();
        let mut ecran = EcranSelecteur {
            chargement: Chargement::EnCours(reception_liste),
            suite: None,
            terme: "Original Artwork Collection".to_owned(),
            focus: false,
            creer: None,
            lances: Vec::new(),
            retour: false,
            avec_artworks: true,
            racine: PathBuf::new(),
            francais: false,
            yugipedia: RechercheYugipedia::default(),
        };
        ecran.chargement = Chargement::Prete(vec![set_test("RA05")]);

        let (envoi, reception) = std::sync::mpsc::channel();
        ecran.yugipedia.en_cours = Some(reception);
        ecran.recevoir_yugipedia();
        assert!(ecran.yugipedia.en_cours.is_some(), "rien n'est arrivé");

        let mut yac1 = set_test("YAC1-JP");
        yac1.via_yugipedia = true;
        envoi
            .send(ReponseYugipedia {
                message: "Trouvé".to_owned(),
                sets: Some(vec![set_test("RA05"), yac1]),
            })
            .unwrap();
        ecran.recevoir_yugipedia();
        assert!(ecran.yugipedia.en_cours.is_none());
        assert_eq!(ecran.yugipedia.message.as_deref(), Some("Trouvé"));
        match &ecran.chargement {
            Chargement::Prete(sets) => {
                assert_eq!(sets.len(), 2);
                assert!(sets[1].via_yugipedia);
            }
            Chargement::EnCours(_) => panic!("la liste a disparu"),
        }

        let (envoi, reception) = std::sync::mpsc::channel();
        ecran.yugipedia.en_cours = Some(reception);
        envoi
            .send(ReponseYugipedia {
                message: "Introuvable".to_owned(),
                sets: None,
            })
            .unwrap();
        ecran.recevoir_yugipedia();
        assert_eq!(ecran.yugipedia.message.as_deref(), Some("Introuvable"));
        assert!(
            matches!(&ecran.chargement, Chargement::Prete(sets) if sets.len() == 2),
            "sans liste, la liste reste"
        );

        let (envoi, reception) = std::sync::mpsc::channel::<ReponseYugipedia>();
        ecran.yugipedia.en_cours = Some(reception);
        drop(envoi);
        ecran.recevoir_yugipedia();
        assert!(ecran.yugipedia.en_cours.is_none());
        assert_eq!(
            ecran.yugipedia.message.as_deref(),
            Some("La recherche s'est interrompue.")
        );
    }

    fn set_test(code: &str) -> SetDisponible {
        SetDisponible {
            code: code.to_owned(),
            nom: String::new(),
            nb_cartes: 1,
            deja_cree: false,
            via_api: false,
            via_yugipedia: false,
        }
    }

    /// La liste de la base s'affiche d'abord ; la liste complétée des sets
    /// hors base la remplace quand elle arrive. Une relecture vide ne la
    /// remplace pas.
    #[test]
    fn la_liste_completee_remplace_la_premiere() {
        let (envoi, reception) = std::sync::mpsc::channel::<Vec<SetDisponible>>();
        let mut ecran = EcranSelecteur {
            chargement: Chargement::EnCours(reception),
            suite: None,
            terme: String::new(),
            focus: false,
            creer: None,
            lances: Vec::new(),
            retour: false,
            avec_artworks: true,
            racine: PathBuf::new(),
            francais: false,
            yugipedia: RechercheYugipedia::default(),
        };
        envoi.send(vec![set_test("RA05")]).unwrap();
        ecran.recevoir();
        let codes = |e: &EcranSelecteur| match &e.chargement {
            Chargement::Prete(sets) => sets.iter().map(|s| s.code.clone()).collect::<Vec<_>>(),
            Chargement::EnCours(_) => panic!("l'écran attend encore"),
        };
        assert_eq!(codes(&ecran), vec!["RA05"]);
        assert!(ecran.suite.is_some());

        ecran.recevoir();
        assert_eq!(codes(&ecran), vec!["RA05"], "rien de neuf, rien ne change");

        envoi.send(Vec::new()).unwrap();
        ecran.recevoir();
        assert_eq!(
            codes(&ecran),
            vec!["RA05"],
            "une liste vide ne remplace rien"
        );

        envoi
            .send(vec![set_test("RA05"), set_test("MAMO")])
            .unwrap();
        ecran.recevoir();
        assert_eq!(codes(&ecran), vec!["RA05", "MAMO"]);

        drop(envoi);
        ecran.recevoir();
        assert!(ecran.suite.is_none(), "le fil a fini");
        assert_eq!(codes(&ecran), vec!["RA05", "MAMO"]);
    }
}
