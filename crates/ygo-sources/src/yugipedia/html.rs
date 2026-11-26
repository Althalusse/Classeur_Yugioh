// Yu-Gi-Oh! Collection Manager — V2 Rust
// Copyright (C) 2026  Althalusse — GNU GPL v3.0 (cf. lib.rs)

//! Lire le HTML que rend Yugipedia — juste assez pour ses tableaux.
//!
//! # Pourquoi — 2026-11-26
//!
//! Deux lectures passent par le HTML rendu et non par le wikitext : le tableau
//! « OCG sets » d'une fiche de carte, pour trouver un set par son code, et la
//! page « Set chronology » ([`super::chronologie`]), pour proposer d'office
//! les sets OCG récents. Ce sont des tableaux simples, sans cellule fusionnée
//! (relevé sur les pages servies le 2026-11-26) : quelques découpes suffisent,
//! sans analyseur HTML complet. Toutes ces fonctions sont **pures**.

/// Les morceaux de `html` qui suivent chaque balise ouvrante `<balise` —
/// attributs et contenu compris, jusqu'à la balise ouvrante suivante.
///
/// `<tr>` et `<tr class="…">` comptent, `<track>` non : le caractère qui suit
/// le nom doit fermer la balise ou être une espace.
///
/// ```
/// use ygo_sources::yugipedia::html::blocs;
/// let html = "<tr><td>a</td></tr><track><tr class=\"x\"><td>b</td></tr>";
/// assert_eq!(blocs(html, "tr").len(), 2);
/// ```
#[must_use]
pub fn blocs<'a>(html: &'a str, balise: &str) -> Vec<&'a str> {
    let ouvrante = format!("<{balise}");
    html.split(ouvrante.as_str())
        .skip(1)
        .filter(|morceau| morceau.starts_with(|c: char| c == '>' || c.is_whitespace()))
        .collect()
}

/// Le contenu brut de chaque cellule `<balise …>…</balise>` d'une ligne de
/// tableau — `td` ou `th` —, la ligne s'arrêtant à son `</tr>`.
///
/// ```
/// use ygo_sources::yugipedia::html::cellules;
/// let ligne = "<td>CORI</td>\n<td lang=\"ja\"><i>Chaos</i></td></tr><tr><td>X</td>";
/// assert_eq!(cellules(ligne, "td"), vec!["CORI", "<i>Chaos</i>"]);
/// ```
#[must_use]
pub fn cellules<'a>(ligne: &'a str, balise: &str) -> Vec<&'a str> {
    let ligne = ligne.split("</tr>").next().unwrap_or(ligne);
    let fermante = format!("</{balise}>");
    blocs(ligne, balise)
        .into_iter()
        .map(|morceau| {
            let contenu = morceau.split_once('>').map_or("", |(_, suite)| suite);
            contenu.split(fermante.as_str()).next().unwrap_or(contenu)
        })
        .collect()
}

/// La valeur du premier attribut `nom="…"` d'un fragment, entités décodées.
///
/// ```
/// use ygo_sources::yugipedia::html::attribut;
/// let lien = r#"<a href="/wiki/X" title="Winner&#039;s Pack">W</a>"#;
/// assert_eq!(attribut(lien, "title").as_deref(), Some("Winner's Pack"));
/// assert_eq!(attribut(lien, "class"), None);
/// ```
#[must_use]
pub fn attribut(fragment: &str, nom: &str) -> Option<String> {
    let motif = format!(" {nom}=\"");
    let (_, apres) = fragment.split_once(motif.as_str())?;
    let (valeur, _) = apres.split_once('"')?;
    Some(decoder_entites(valeur))
}

/// Le texte d'un fragment : balises ôtées (`<br>` lu comme une espace),
/// entités décodées, espaces resserrées.
///
/// ```
/// use ygo_sources::yugipedia::html::texte;
/// assert_eq!(texte("<i><a href=\"/wiki/X\">A &amp; B</a></i>\n"), "A & B");
/// assert_eq!(texte("Ultra Rare<br>Secret&nbsp;Rare"), "Ultra Rare Secret Rare");
/// ```
#[must_use]
pub fn texte(fragment: &str) -> String {
    let mut brut = String::with_capacity(fragment.len());
    let mut reste = fragment;
    while let Some((avant, apres)) = reste.split_once('<') {
        brut.push_str(avant);
        let (balise, suite) = apres.split_once('>').unwrap_or((apres, ""));
        if balise
            .get(..2)
            .is_some_and(|b| b.eq_ignore_ascii_case("br"))
        {
            brut.push(' ');
        }
        reste = suite;
    }
    brut.push_str(reste);
    decoder_entites(&brut)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Les entités HTML d'un texte : nommées courantes (`&amp;`, `&quot;`,
/// `&nbsp;`…) et numériques (`&#039;`, `&#x27;`). Une espace insécable devient
/// une espace ; une entité inconnue reste telle quelle.
///
/// ```
/// use ygo_sources::yugipedia::html::decoder_entites;
/// assert_eq!(decoder_entites("A &amp; B &#039;C&#x27; &lt;D&gt; &copy;"), "A & B 'C' <D> &copy;");
/// ```
#[must_use]
pub fn decoder_entites(texte: &str) -> String {
    let mut sortie = String::with_capacity(texte.len());
    let mut reste = texte;
    while let Some((avant, apres)) = reste.split_once('&') {
        sortie.push_str(avant);
        let decodee = apres
            .split_once(';')
            .filter(|(nom, _)| !nom.is_empty() && nom.len() <= 10)
            .and_then(|(nom, suite)| entite(nom).map(|c| (c, suite)));
        match decodee {
            Some((c, suite)) => {
                sortie.push(c);
                reste = suite;
            }
            None => {
                sortie.push('&');
                reste = apres;
            }
        }
    }
    sortie.push_str(reste);
    sortie
}

/// Le caractère d'une entité, sans `&` ni `;`.
fn entite(nom: &str) -> Option<char> {
    let c = match nom {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let code = nom.strip_prefix('#')?;
            let valeur = match code.strip_prefix(['x', 'X']) {
                Some(hexa) => u32::from_str_radix(hexa, 16).ok()?,
                None => code.parse::<u32>().ok()?,
            };
            char::from_u32(valeur)?
        }
    };
    Some(if c == '\u{a0}' { ' ' } else { c })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

    use super::*;

    /// Une ligne telle que Yugipedia la rend : retours à la ligne entre les
    /// cellules, cellule vide, lien dans une cellule.
    #[test]
    fn une_ligne_rendue_se_lit_cellule_par_cellule() {
        let ligne =
            ">\n<td>CORI</td>\n<td><a href=\"/wiki/Chaos_Origins\" title=\"Chaos Origins\">\
                     Chaos Origins</a></td>\n<td>25 April 2026</td>\n<td>\n</td></tr>\n";
        let brutes = cellules(ligne, "td");
        assert_eq!(brutes.len(), 4);
        let textes: Vec<String> = brutes.iter().map(|c| texte(c)).collect();
        assert_eq!(textes, vec!["CORI", "Chaos Origins", "25 April 2026", ""]);
        assert_eq!(
            attribut(brutes[1], "title").as_deref(),
            Some("Chaos Origins")
        );
    }

    #[test]
    fn un_texte_sans_balise_ni_entite_reste_le_meme() {
        assert_eq!(texte("Immortal Phoenix"), "Immortal Phoenix");
        assert_eq!(texte(""), "");
        assert_eq!(
            decoder_entites("A & B; C"),
            "A & B; C",
            "une esperluette seule reste"
        );
        assert_eq!(decoder_entites("&#160;x"), " x");
    }
}
