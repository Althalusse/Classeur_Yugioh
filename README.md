# Classeur Yu-Gi-Oh! — Yu-Gi-Oh! Collection Manager

Gérer sa collection de cartes Yu-Gi-Oh! **set par set**, comme dans un vrai
classeur : chaque tirage à sa place, avec sa rareté, son illustration et son
édition, et pour chaque carte possédée, l'état de chaque exemplaire.

Application de bureau pour **Windows**, écrite en **Rust** (interface egui).
Version actuelle : **2.0.21**.

> Projet de fan, non officiel, sans lien avec Konami ni avec Cardmarket.
> *Yu-Gi-Oh!* et les illustrations des cartes appartiennent à leurs ayants
> droit. Aucune image de carte n'est distribuée avec l'application : elles sont
> téléchargées depuis les sources publiques au moment où on les affiche.

---

## Ce que fait l'application

- **Un classeur par set** — toutes les cartes du set, page par page, dans
  l'ordre que vous choisissez (numéro, rareté, type…). Recherche, filtres,
  saut de page, double page. Au bas de chaque carte, un bandeau donne son nom,
  son numéro, sa rareté et son prix, avec les badges *playset* et *overframe* ;
  il se résume sur les petites cartes et se déplie au survol (on peut aussi le
  réserver au survol). La version TCG (française, anglaise…) et la
  version japonaise (OCG) d'un set sont deux classeurs distincts, chacun avec
  ses numéros et ses raretés sous leur nom local — la Ghost Rare s'appelle
  *Holographic Rare* en OCG, comme sur la carte.
- **L'image de chaque tirage** — la vraie carte de *votre* tirage, rareté,
  langue et édition comprises (source Yugipedia), avec repli sur YGOPRODeck
  quand l'image manque.
- **Les illustrations alternatives** — repérées, proposées, et vérifiées contre
  la liste officielle du set avant de vous être montrées.
- **Les exemplaires** — cinq exemplaires d'une même carte peuvent avoir chacun
  leur état (Mint, Near Mint…) et leur édition (1st, Unlimited, Limited). Par
  défaut, une carte qui entre dans la collection est Mint, avec l'édition que
  la base connaît pour ce tirage.
- **L'inventaire** — toute la collection, tous classeurs confondus : tri,
  filtres, sélection multiple, actions en masse, détail par exemplaire ;
  double-clic sur une ligne pour la fiche de la carte, qu'on feuillette
  ensuite ligne à ligne.
- **Import / export CSV** — deux formats au choix, tous deux sans perte
  d'état ni d'édition : **Scanflip** (les onze colonnes de Scanflip, sans les
  classeurs japonais — Scanflip ne connaît pas l'OCG) et **Application**
  (toute la collection telle quelle, OCG compris, avec de quoi retrouver
  chaque illustration : la sauvegarde, ou le passage vers une autre
  installation). L'import relit les deux.
- **Chaque scan à son numéro** — quand un set imprime une carte sous
  plusieurs numéros, la galerie Yugipedia du set dit lequel porte quel
  artwork ; « Modifier l'artwork… » propose ceux de la carte d'abord, et
  laisse choisir celui d'un autre numéro si c'est celui de la carte en main.
- **Les prix Cardmarket** — sur la fiche de chaque carte, un bouton vers sa
  page Cardmarket : la version exacte quand on sait laquelle c'est, sinon
  toutes les versions de la carte dans son set (avec celle à ouvrir), ou la
  recherche de son numéro ; la tendance, le plus bas et la moyenne des ventes
  sur 30 jours. Le prix d'un exemplaire s'affiche aussi au bas de chaque
  carte du classeur, qui se trie par prix croissant ou décroissant. Et la
  **valeur estimée** des cartes possédées : sur chaque classeur, dans les
  statistiques, et carte par carte dans l'inventaire (colonnes prix et
  valeur — un clic sur le prix, ou le clic droit, ouvre la page Cardmarket
  de la carte). Prix indicatifs, toutes langues, éditions et états confondus.
  Le lien vers les annonces ne montre que celles dans la langue de vos
  cartes (français par défaut ; réglable dans les Options et par classeur).
  Les sets trop récents pour la base (créés via YGOPRODeck) ont eux aussi
  leurs liens et leurs prix, et la version exacte est retrouvée même quand
  Cardmarket a saisi un set dans le désordre : les prix de la carte la
  désignent.
- **Listes d'envies Cardmarket** — une page à part, classeur par classeur
  (ou rareté par rareté dans chaque classeur, au choix), avec les cartes qui
  manquent prêtes à coller dans une liste d'envies Cardmarket (« Ajouter une
  decklist ») : de la moins chère à la plus chère, et un repère bien visible
  là où Cardmarket s'arrête (150 entrées par liste). Les lignes se
  sélectionnent et se copient, ou d'un bouton par liste Cardmarket ;
  l'assistant d'achat de Cardmarket trouve ensuite qui les vend. Une carte
  dont la version n'est pas sûre est mise de côté, avec son lien de
  recherche. Toujours à jour : une carte ajoutée à son classeur sort de la
  liste.
- **Retirer une rareté** — une rareté qu'on ne collectionne pas (les Grand
  Master Rare, par exemple) se retire d'un clic droit : sur un classeur, à
  l'accueil, pour lui seul ; ou sur l'une de ses cartes, pour ce classeur ou
  pour tous. Elle n'a plus de case, ne compte plus dans les totaux, les
  statistiques ni les listes d'envies, et les cartes qu'on en possède
  restent. Elle se remet par le même clic droit sur le classeur, par le
  bandeau du classeur ouvert, ou, pour tous les classeurs, dans les Options
  (« Raretés retirées de tous les classeurs »).
- **Noms français officiels** — jamais inventés : une carte sans nom français
  officiel garde son nom anglais.
- **Statistiques**, **corbeille** (un classeur supprimé se restaure), **fiche
  de carte**.
- **Mise à jour de la base** — un bandeau prévient quand une nouvelle version
  des données est disponible ; elle se reconstruit en quelques secondes. Les
  classeurs sont ensuite réalignés dessus et sur Yugipedia (noms français,
  raretés, images, cartes manquantes) ; vos quantités ne changent pas.
- **Copies automatiques** — avant un import, une mise à jour de la base ou de
  l'application, un réalignement sur Yugipedia ou un contrôle complet, vos
  classeurs et vos réglages sont copiés dans le dossier `backups`, à côté de
  l'exécutable. Pour revenir en arrière : [`LISEZ-MOI.md`](LISEZ-MOI.md).
- **Les sets les plus récents** — un set sorti après la dernière base de
  référence (YGOJSON n'évolue plus depuis avril 2026) est tout de même proposé
  à la création. En TCG, marqué « via YGOPRODeck » : il est construit depuis
  YGOPRODeck, puis complété par Yugipedia comme les autres. En OCG, marqué
  « via Yugipedia » : il est trouvé dans la chronologie des sets de Yugipedia
  et construit depuis sa liste de cartes, couverture comprise.
- **Les numéros que Yugipedia ne donne pas encore** — quand la liste d'un set
  finit par des cartes sans numéro (les trente Manga-Style d'*Original
  Artwork Collection*, après `YAC1-JP070`), elles prennent la suite logique,
  dans l'ordre de la liste, chaque version (Monochrome, Couleur) sur sa
  propre carte, rangées version par version : Ultra et Secret en Monochrome,
  puis en Couleur. Le numéro s'affiche suivi d'un astérisque, `YAC1-JP073*`,
  tant qu'il n'est que déduit ; il se corrige tout seul, possession comprise,
  le jour où Yugipedia publie le vrai.

## Installer

1. Ouvrez l'onglet **[Releases](../../releases)** et téléchargez la dernière
   version (`.zip`).
2. Décompressez-la où vous voulez.
3. Lancez **`ygo-ui.exe`**.

Au premier démarrage, l'application construit sa base de référence : **environ
60 Mo à télécharger, moins d'une minute**. Tout s'installe à côté de
l'exécutable — le dossier se déplace et se sauvegarde tel quel.

Ligne de commande (diagnostic, réparations, import/export) : `ygo-cli.exe --help`.

### Mises à jour

L'application vérifie au démarrage s'il existe une version plus récente sur la
page [Releases](../../releases) — une seule requête à GitHub. Si c'est le cas,
un bandeau propose de la voir et de l'installer : **rien ne se télécharge sans
votre accord**. Le nouvel exécutable est vérifié — empreinte SHA-256 calculée
par GitHub, et numéro de version inscrit dans le fichier, qui doit être celui
annoncé —, vos classeurs sont sauvegardés, puis l'application redémarre. Vos
quantités, images et réglages ne changent pas ; au premier démarrage d'une
nouvelle version, les classeurs sont complétés d'après Yugipedia, après une
nouvelle copie.

Les versions de test (« pre-release ») ne sont proposées que si vous l'avez
choisi dans Options › Application.

## D'où viennent les données — et comment on les respecte

| Source | Ce qu'elle fournit | Règles appliquées |
|---|---|---|
| [YGOJSON](https://github.com/iconmaster5326/YGOJSON) | cartes, sets, tirages, textes multilingues | une archive par mise à jour |
| [YGOPRODeck](https://ygoprodeck.com/api-guide/) | catalogue, liste des sets, statistiques, images par carte | ≤ 15 requêtes/s (limite : 20), données gardées en local (liste des sets : une requête tous les deux jours au plus), chaque image téléchargée **une seule fois** |
| [Yugipedia](https://yugipedia.com/wiki/Yugipedia:API) | image de chaque tirage, listes officielles des sets, chronologie des sets | ≤ 1 requête/s, **une seule requête à la fois**, cache de 30 jours (une semaine pour la chronologie des sets), requêtes regroupées par 50, User-Agent avec contact |
| [Cardmarket](https://www.cardmarket.com) | catalogue et guide des prix publics (fichiers ouverts à tous, sans compte) | **une vérification par jour au plus**, requête conditionnelle (rien ne redescend si rien n'a changé) ; **aucune requête vers le site** : l'application construit les liens, vous les ouvrez |

Ces règles sont tenues **pour l'ensemble du programme** (quotas et cache
partagés par tous ses fils), parce que l'application est partagée : elles
doivent tenir pour cent utilisateurs comme pour un. Une adresse introuvable
n'est pas redemandée avant sept jours.

Un problème avec ces accès ? Ouvrez un ticket sur ce dépôt — c'est le contact
déclaré dans le User-Agent.

## Compiler depuis les sources

Il faut **Rust** (<https://rustup.rs>) ; la version exacte est épinglée par
`rust-toolchain.toml` et s'installe d'elle-même. Rien d'autre.

```powershell
.\Compiler.ps1                      # compile, pose les exécutables dans Application\
.\Lancer.ps1                        # ouvre l'application
.\Verifier.ps1                      # tests, clippy, formatage, documentation
.\Preparer-Une-Distribution.ps1     # un dossier à donner, sans aucune donnée
```

Le détail des six scripts et de l'emplacement des données est dans
[`LISEZ-MOI.md`](LISEZ-MOI.md).

### Qualité

Chaque envoi sur ce dépôt est vérifié **sous Windows** par
[GitHub Actions](.github/workflows/ci.yml) : formatage, `clippy -D warnings`
(`unwrap()` et `expect()` interdits hors tests), plus de mille tests, la
documentation, les licences des dépendances (GPLv3-compatibles), les failles
publiées qui les touchent, et les règles d'architecture.

Beaucoup de tests sont des **oracles** : ils comparent ce que produit
l'application à ce que produisait la version Python d'origine sur une vraie
collection (`tests/fixtures/`).

### Organisation du code

| Crate | Rôle |
|---|---|
| `ygo-core` | règles métier pures — aucune entrée/sortie |
| `ygo-db` | SQLite, schémas extraits des bases réelles |
| `ygo-sources` | YGOJSON, YGOPRODeck, Yugipedia, fichiers publics Cardmarket — client HTTP à quotas, cache disque |
| `ygo-images` | téléchargement, file d'attente, cache d'images |
| `ygo-app` | orchestration — ne connaît aucun type d'interface |
| `ygo-ui` | l'interface (egui / eframe) |
| `ygo-cli` | la ligne de commande |

`cargo doc --open` ouvre la documentation complète : la plupart des décisions
de conception y sont expliquées à l'endroit du code où elles s'appliquent.

## Licence

[GNU GPL v3](LICENSE) — vous pouvez utiliser, étudier, modifier et redistribuer
ce programme, à condition que les versions redistribuées restent sous la même
licence.
