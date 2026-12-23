// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Contrôle des textes venus d'ailleurs **avant** d'en faire un nom de
//! fichier, un chemin, un numéro de carte ou une adresse.
//!
//! # Pourquoi — audit de sécurité du 2026-12-22
//!
//! L'application lit des textes qu'elle n'a pas écrits : les adresses d'images
//! d'YGOJSON, les pages de Yugipedia que tout le monde peut modifier, les
//! classeurs et les réglages d'une installation reprise. Plusieurs finissaient
//! dans un nom de fichier après un découpage sur `/` seulement. Or Windows
//! sépare aussi sur `\`, et `C:fichier` y désigne un autre disque : une adresse
//! terminée par `..\..\nom.bat` aurait pu écrire en dehors du dossier `img/`.
//!
//! Les règles sont réunies ici, une seule fois, et **ne dépendent pas du
//! système** : le même texte est refusé sous Linux, où tournent une partie des
//! tests, et sous Windows, où il ferait du mal.
//!
//! Elles ont été confrontées à l'installation réelle le 2026-12-22 : sur les
//! 175 924 noms d'images de la base et des 24 classeurs, et sur ses 325 416
//! tirages numérotés, aucun n'est refusé.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// Longueur au-delà de laquelle un numéro de carte n'en est plus un.
///
/// Le plus long de la base fait 13 caractères (`RD/SJMP-JP053`) ; la marge
/// laisse passer un numéro inhabituel, pas une page vandalisée.
pub const NUMERO_MAX: usize = 24;

/// Côté le plus long accepté pour une image, en pixels.
///
/// Une texture plus grande que la limite de la carte graphique ferme
/// l'application. 8 192 est tenu par toutes les cartes encore en service, et
/// le plus grand scan de la collection réelle fait 3 000 pixels.
pub const COTE_IMAGE_MAX: u32 = 8192;

/// Nombre de pixels accepté pour une image : 50 millions, soit 200 Mo une fois
/// décodée. Le plus grand scan de la collection réelle en compte 6 millions.
pub const PIXELS_IMAGE_MAX: u64 = 50_000_000;

/// Nombre d'exemplaires accepté pour une ligne de classeur.
///
/// Personne n'en a dix mille ; un CSV préparé pouvait en annoncer des
/// milliards, et l'écran, qui les montre un par un, épuisait la mémoire.
pub const QUANTITE_MAX: i64 = 9_999;

/// Ce nom peut-il être joint à un dossier **sans en sortir** ?
///
/// Refuse tout ce que Windows ou Linux interpréteraient autrement que comme un
/// simple nom : les séparateurs `/` et `\`, le deux-points (`C:x` est un
/// chemin d'un autre disque, `x:y` un flux caché), les caractères de contrôle,
/// `.` et `..`, un point ou une espace finale (Windows les retire) et les noms
/// de périphériques (`CON`, `COM1`…).
///
/// ```
/// use ygo_core::surete::nom_simple;
/// assert!(nom_simple("89631139.jpg"));
/// assert!(nom_simple("A%27s-RA02-EN-UR-1E.png"));
/// assert!(!nom_simple(""));
/// assert!(!nom_simple(".."));
/// assert!(!nom_simple(r"..\..\nom.bat"));
/// assert!(!nom_simple(r"\\serveur\partage\x.png"));
/// assert!(!nom_simple("C:x.png"));
/// assert!(!nom_simple("nul.png"));
/// ```
#[must_use]
pub fn nom_simple(nom: &str) -> bool {
    !nom.is_empty()
        && !nom.ends_with(['.', ' '])
        && !nom
            .chars()
            .any(|c| matches!(c, '/' | '\\' | ':') || c.is_control())
        && !nom_de_peripherique(nom)
}

/// `CON`, `NUL`, `COM1`… : sous Windows, ces noms désignent un périphérique
/// quelle que soit l'extension (`nul.png` n'est pas un fichier).
fn nom_de_peripherique(nom: &str) -> bool {
    let souche = nom
        .split('.')
        .next()
        .unwrap_or(nom)
        .trim_end()
        .to_uppercase();
    if matches!(
        souche.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let mut lettres = souche.chars();
    let dernier = lettres.next_back();
    matches!(lettres.as_str(), "COM" | "LPT")
        && dernier.is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
}

/// Le chemin d'un fichier gardé **relativement** à `dossier`, ou `None` s'il
/// désignerait autre chose qu'un fichier de ce dossier.
///
/// Chaque morceau, qu'il soit séparé par `/` ou par `\`, doit être un
/// [`nom_simple`] : ni racine, ni lecteur, ni partage réseau, ni remontée.
///
/// ```
/// use std::path::Path;
/// use ygo_core::surete::chemin_dans;
/// let img = Path::new("img");
/// assert_eq!(chemin_dans(img, "small/1.png"), Some(img.join("small").join("1.png")));
/// assert_eq!(chemin_dans(img, "../autre.png"), None);
/// assert_eq!(chemin_dans(img, "/etc/passwd"), None);
/// assert_eq!(chemin_dans(img, r"C:\Users\x.png"), None);
/// assert_eq!(chemin_dans(img, "C:x.png"), None);
/// assert_eq!(chemin_dans(img, r"\\serveur\partage\x.png"), None);
/// ```
#[must_use]
pub fn chemin_dans(dossier: &Path, relatif: &str) -> Option<PathBuf> {
    let mut chemin = dossier.to_path_buf();
    for morceau in relatif.split(['/', '\\']) {
        if !nom_simple(morceau) {
            return None;
        }
        chemin.push(morceau);
    }
    Some(chemin)
}

/// Un caractère qui ne se voit pas et n'a rien à faire dans un nom ou un
/// numéro : contrôle, marque de direction, espace de largeur nulle.
#[must_use]
pub fn est_invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

/// Un nom débarrassé de ses caractères invisibles.
///
/// Une tabulation ou un retour à la ligne devient une espace ; le reste
/// disparaît. Un nom ordinaire est rendu tel quel, sans copie.
///
/// ```
/// use ygo_core::surete::nom_lisible;
/// assert_eq!(nom_lisible("Dragon Blanc aux Yeux Bleus"), "Dragon Blanc aux Yeux Bleus");
/// assert_eq!(nom_lisible("Dragon\tBlanc\u{202E}"), "Dragon Blanc");
/// ```
#[must_use]
pub fn nom_lisible(nom: &str) -> Cow<'_, str> {
    if !nom.chars().any(est_invisible) {
        return Cow::Borrowed(nom);
    }
    let propre: String = nom
        .chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}' => ' ',
            autre => autre,
        })
        .filter(|c| !est_invisible(*c))
        .collect();
    Cow::Owned(propre.trim().to_owned())
}

/// Un numéro de carte nettoyé, ou `None` s'il n'en a pas la forme.
///
/// YGOJSON porte des numéros suivis d'un caractère invisible — douze du set
/// MB01 finissent par U+202C, relevé le 2026-12-22 : `MB01-JP001` n'y était
/// donc pas égal à `MB01-JP001`. Il est retiré. Ensuite, un numéro n'est fait
/// que de lettres et de chiffres sans accent, de `-`, de `/` (les cartes Rush
/// Duel) et de `?` (les numéros pas encore annoncés), et reste court.
///
/// ```
/// use ygo_core::surete::numero_propre;
/// assert_eq!(numero_propre("RA05-EN001").as_deref(), Some("RA05-EN001"));
/// assert_eq!(numero_propre("MB01-JP001\u{202c}").as_deref(), Some("MB01-JP001"));
/// assert_eq!(numero_propre("DDS2-JP0??").as_deref(), Some("DDS2-JP0??"));
/// assert_eq!(numero_propre("RD/SJMP-JP053").as_deref(), Some("RD/SJMP-JP053"));
/// assert_eq!(numero_propre("RA05-EÉ001"), None);
/// assert_eq!(numero_propre(&"1".repeat(70_000)), None);
/// assert_eq!(numero_propre(""), None);
/// ```
#[must_use]
pub fn numero_propre(numero: &str) -> Option<Cow<'_, str>> {
    // Rien à lire au-delà : on ne parcourt pas une page entière pour la refuser.
    if numero.len() > NUMERO_MAX * 4 {
        return None;
    }
    let propre = if numero.chars().any(est_invisible) {
        let retenus: String = numero.chars().filter(|c| !est_invisible(*c)).collect();
        Cow::Owned(retenus.trim().to_owned())
    } else {
        Cow::Borrowed(numero.trim())
    };
    a_la_forme_d_un_numero(&propre).then_some(propre)
}

/// Ce texte a-t-il **déjà** la forme d'un numéro de carte ?
///
/// Voir [`numero_propre`], qui nettoie avant de juger.
#[must_use]
pub fn a_la_forme_d_un_numero(numero: &str) -> bool {
    (1..=NUMERO_MAX).contains(&numero.len())
        && numero.bytes().any(|o| o.is_ascii_alphanumeric())
        && numero
            .bytes()
            .all(|o| o.is_ascii_alphanumeric() || matches!(o, b'-' | b'/' | b'?'))
}

/// Une image de cette taille peut-elle être décodée puis affichée ?
///
/// ```
/// use ygo_core::surete::image_affichable;
/// assert!(image_affichable(2053, 3000));
/// assert!(!image_affichable(40_000, 1), "plus large que la carte graphique ne l'accepte");
/// assert!(!image_affichable(8192, 8192), "270 Mo une fois décodée");
/// assert!(!image_affichable(0, 10));
/// ```
#[must_use]
pub fn image_affichable(largeur: u32, hauteur: u32) -> bool {
    largeur > 0
        && hauteur > 0
        && largeur.max(hauteur) <= COTE_IMAGE_MAX
        && u64::from(largeur) * u64::from(hauteur) <= PIXELS_IMAGE_MAX
}

/// L'adresse mène-t-elle au dépôt GitHub du projet ou à une autre page de
/// GitHub, en HTTPS ?
///
/// Un lien reçu d'une Release est ouvert dans le navigateur : il ne doit
/// lancer rien d'autre qu'une page de GitHub.
///
/// ```
/// use ygo_core::surete::page_github;
/// assert!(page_github("https://github.com/Althalusse/Classeur_Yugioh/releases/tag/V2.0.20"));
/// assert!(!page_github("http://github.com/x"));
/// assert!(!page_github("https://github.com.pirate.tld/x"));
/// assert!(!page_github("https://github.com@pirate.tld/x"));
/// assert!(!page_github("file:///C:/Windows/System32/calc.exe"));
/// ```
#[must_use]
pub fn page_github(adresse: &str) -> bool {
    adresse.starts_with("https://github.com/")
        && !adresse
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '"' | '<' | '>'))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    /// Ce que Windows prendrait pour autre chose qu'un nom de fichier.
    #[test]
    fn un_nom_qui_sortirait_du_dossier_est_refuse() {
        for nom in [
            "",
            ".",
            "..",
            "...",
            r"..\..\Demarrage\nom.bat",
            r"\Windows\x.png",
            r"\\serveur\partage\x.png",
            "../x.png",
            "a/b.png",
            r"C:\x.png",
            "C:x.png",
            "x.png:flux",
            "x.png.",
            "x.png ",
            "x\0.png",
            "x\n.png",
            "CON",
            "con.png",
            "nul .png",
            "COM1.png",
            "lpt9",
            "COM¹.png",
            "conout$",
        ] {
            assert!(!nom_simple(nom), "{nom:?} aurait dû être refusé");
        }
    }

    /// Des noms réels ou plausibles : aucun ne doit disparaître.
    #[test]
    fn les_noms_d_images_reels_passent() {
        for nom in [
            "89631139.jpg",
            "-1234567.png",
            "Number39UtopiaEmissaryofLight-LOCH-JP-GMR.png",
            "A%27s_B%26C-RA02-EN-UR-1E.png",
            "TheFluteofGuidingDragon-LOCR-JP-UR.png",
            "Dragon à œil.png",
            "カード.png",
            "conte.png",
            "console.png",
            "COM10.png",
            "COMPLEXE.png",
            "a..b.png",
            ".cache",
        ] {
            assert!(nom_simple(nom), "{nom:?} aurait dû passer");
        }
    }

    #[test]
    fn un_chemin_relatif_reste_sous_son_dossier() {
        let img = Path::new("/app/img");
        assert_eq!(
            chemin_dans(img, "small/Carte-LOCR-JP-UR.png"),
            Some(PathBuf::from("/app/img/small/Carte-LOCR-JP-UR.png"))
        );
        assert_eq!(
            chemin_dans(img, r"LOCR-JP\1.png"),
            Some(PathBuf::from("/app/img/LOCR-JP/1.png")),
            "un registre écrit avec des antislashs se lit aussi"
        );
        for refuse in [
            "",
            "/",
            "/home/x/photo.png",
            "../x.png",
            "small/../../x.png",
            "small//x.png",
            "small/",
            r"\x.png",
            r"C:\Users\x\photo.png",
            "C:/Users/x/photo.png",
            "C:photo.png",
            r"\\serveur\partage\x.png",
            r"\\?\C:\x.png",
        ] {
            assert_eq!(chemin_dans(img, refuse), None, "{refuse:?}");
        }
    }

    #[test]
    fn un_nom_ordinaire_n_est_pas_touche() {
        for nom in [
            "Minerva la Demoiselle, Seigneur Lumière",
            "青眼の白龍",
            "  espace gardée ",
            "",
        ] {
            assert!(matches!(nom_lisible(nom), Cow::Borrowed(n) if n == nom));
        }
        assert_eq!(nom_lisible("\u{202E}cod\u{200B}e\u{202C}"), "code");
        assert_eq!(nom_lisible("deux\r\nlignes"), "deux  lignes");
    }

    /// Les formes relevées dans la base réelle le 2026-12-22.
    #[test]
    fn les_numeros_reels_passent_et_sont_nettoyes() {
        for n in [
            "15AX-JPM01",
            "DDS2-JP0??",
            "RD/SJMP-JP053",
            "LOB-1",
            "RA05-EN001-1E",
        ] {
            assert_eq!(numero_propre(n).as_deref(), Some(n));
        }
        assert_eq!(
            numero_propre("MB01-JP003\u{202c}\u{202c}").as_deref(),
            Some("MB01-JP003")
        );
        assert_eq!(numero_propre(" RA05-EN001 ").as_deref(), Some("RA05-EN001"));
    }

    #[test]
    fn un_numero_vandalise_est_refuse() {
        for n in [
            "EÉ1",
            "RA05-EН001",
            "RA05-EN001;",
            "=RA05",
            "RA05 EN001",
            "--",
            "\u{202c}",
        ] {
            assert_eq!(numero_propre(n), None, "{n:?}");
        }
        assert_eq!(numero_propre(&format!("RA05-EN{}", "0".repeat(60))), None);
        assert_eq!(numero_propre(&"É".repeat(100_000)), None);
    }

    #[test]
    fn une_page_github_et_rien_d_autre() {
        assert!(page_github("https://github.com/Althalusse/Classeur_Yugioh"));
        for adresse in [
            "",
            "https://github.com",
            "https://github.community/x",
            "HTTPS://GITHUB.COM/x",
            "javascript:alert(1)",
            "https://github.com/x\" & calc",
            "https://github.com/x y",
            r"\\serveur\x",
        ] {
            assert!(!page_github(adresse), "{adresse:?}");
        }
    }
}
