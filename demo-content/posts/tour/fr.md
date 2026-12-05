---
slug: visite-des-fonctionnalites
title: La visite des fonctionnalités, écrite comme un article ordinaire
excerpt: Tomasz fait le tour de tout ce que ce blog sait faire avec du texte, en s'en servant dans un seul article. Titres, tableaux, notes latérales, maths, code, encadrés et une vidéo, avec un mot honnête sur ce qui reste bancal.
tags: [meta, software]
status: published
published_at: 2025-06-02T08:00:00Z
pinned: false
kind: post
cover: cover-tour
comments: true
---
## Pourquoi une visite

Ines m'a demandé d'écrire l'article « comment ça marche » pour qu'elle arrête de l'expliquer au dîner. J'ai d'abord essayé une liste de fonctionnalités et je me suis ennuyé à la quatrième puce. Voici donc un article normal qui se trouve utiliser tous les outils de l'éditeur. Si quelque chose vous paraît bizarre plus bas, c'est une information utile, dites-le-nous dans les commentaires.

Tout ici est du Markdown ordinaire avec quelques extensions. Il n'y a ni éditeur par blocs ni mise en page cachée. J'écris un fichier texte, le moteur en fait une page, et le thème décide de son apparence. Cette séparation est toute l'idée, et j'y reviendrai.

### Comment une page est fabriquée

Un article passe par trois stations avant d'arriver chez vous. Le fichier est analysé, le texte analysé passe dans un gabarit du thème, et le résultat est rangé là où la requête d'un lecteur le trouve vite.

![Schéma de boîtes et de flèches allant d'un fichier markdown à une page rendue puis à un cache](media:build-pipeline "Du fichier texte à la page en cache. La boîte du milieu est la seule qu'un thème peut modifier.")

#### Ce que j'aime là-dedans

C'est ennuyeux. Un circuit ennuyeux, je peux le comprendre à 23 heures, l'heure à laquelle je lis d'ordinaire des journaux d'erreurs.

## Les listes, sous toutes leurs formes

Une liste à puces sert aux choses sans ordre :

- Le papier, qui a un sens de fibre
- Le fil, qui a une torsion
- La colle, qui a une horloge
- La toile, qui a un grammage

Une liste numérotée sert aux étapes, et là l'ordre compte :

1. Pliez la feuille en deux dans le sens de fibre que vous avez choisi.
2. Marquez le pli avec un plioir en os, pas avec l'ongle.
3. Emboîtez les feuilles pliées et vérifiez que les bords se rejoignent.
4. Seulement ensuite, prenez le poinçon.

Une liste de tâches sert à ce qui reste à faire, et la nôtre est longue :

- [x] Écrire le premier article
- [x] Dessiner le bureau de l'atelier
- [ ] Apprendre à Ines le raccourci de recherche
- [ ] Comprendre pourquoi la bouilloire claque

## Citations, emphase et un tableau

Une citation sert aux mots des autres, ou à ceux qu'on a dits un jour et qu'on regrette :

> Un outil qu'on ne sait pas expliquer à quelqu'un de fatigué est un outil qu'on n'a pas encore compris.

Dans le texte, on a le **gras** et l'*italique* habituels, plus le ++soulignement++ pour les rares occasions, et le ~~barré~~ pour les corrections qu'on veut laisser visibles. Il y a trois couleurs de surlignage. ==Le jaune== sert à ce qu'il faut retenir, =={green}le vert== à ce qui est confirmé, et =={pink}le rose== à ce dont je ne suis pas sûr. Je m'en sers avec parcimonie, car une page avec six surlignages par paragraphe est une page sans surlignage.

Les tableaux gèrent l'alignement. Celui-ci compare trois colles de l'établi, avec des chiffres tirés de nos propres essais vers 20 degrés :

|  | Temps ouvert | Odeur | Pour |
|:--|:--:|:--:|--:|
| PVA | 6 à 9 min | légère | dos, couvrure des plats |
| Colle d'amidon | 20 à 30 min | aucune | papier sur papier |
| Colle de peau | 1 à 2 min à chaud | forte | arrondi, réparations |

La cellule vide en haut à gauche est voulue. Quand un tableau est une comparaison, le coin n'a rien à dire.

## Notes latérales, maths et code

Les notes de bas de page apparaissent à côté du texte sur un grand écran et en dessous sur un téléphone.[^1] Je trouve cela plus aimable qu'un numéro qui vous envoie en bas de page et vous fait perdre votre place. On peut en écrire autant qu'on veut, même si au-delà de cinq environ la marge devient chargée.[^2]

Pour les maths, on utilise TeX. Dans une ligne, $O(n \log n)$ est le temps d'un tri, et en bloc on a de la place pour respirer. La formule classique du score d'un résultat de recherche ressemble à ceci, et je la montre comme un exemple d'affichage, pas comme une promesse sur ce qui tourne sous le capot :

$$
\mathrm{score}(d) = \sum_{t \in q} \mathrm{tf}(t, d) \cdot \log \frac{N}{n_t}
$$

Les blocs de code sont colorés selon le langage. La coloration se fait sur le serveur au moment où la page est fabriquée, donc votre navigateur reçoit du texte coloré tout simple et aucun script n'a besoin de tourner pour l'embellir.[^3] Voici une petite fonction en Rust :

```rust
fn reading_minutes(words: usize) -> u32 {
    // 220 words a minute is slow enough to be honest about
    ((words as f64) / 220.0).ceil() as u32
}
```

Et la même idée en JavaScript, pour le front qui n'existe pas encore :

```js
const readingMinutes = (words) => Math.ceil(words / 220);
console.log(readingMinutes(1800)); // 9
```

Et quelques lignes de CSS, parce que le thème est surtout cela :

```css
.sidenote {
  font-size: 0.875rem;
  color: var(--muted);
  max-width: 18rem;
}
```

## Les encadrés

Il y en a cinq sortes. Je me servirai de chacune une fois, pour une raison qui pourrait être réelle.

> [!NOTE]
> Le temps de lecture affiché sur chaque article est une estimation à 220 mots par minute. Il ne sait pas à quelle vitesse vous lisez.

> [!TIP]
> Appuyez sur `/` sur n'importe quelle page pour aller dans la zone de recherche, tapez un mot puis Entrée. Essayez de [chercher « glue »](/search?q=glue).

> [!IMPORTANT]
> Les brouillons ne sont visibles ni des lecteurs ni des flux. Un article n'apparaît que lorsque son statut est publié et que sa date est passée.

> [!WARNING]
> Changer le slug d'un article change son adresse. Le moteur garde une redirection depuis l'ancienne pour vous, mais des gens ont encore l'ancien lien quelque part, alors changez les slugs rarement.

> [!CAUTION]
> Un article supprimé va d'abord à la corbeille et peut être restauré. Vider la corbeille est définitif : faites une sauvegarde avant, et vérifiez que vous savez la restaurer, pas seulement que le fichier existe.

## Une figure et une vidéo

Une image seule dans son paragraphe devient une figure, et son titre devient la légende. Plusieurs à la suite forment une galerie, mais je n'ai pas encore trouvé d'article qui en ait besoin.

![Dessin d'un bureau en bois avec un plioir en os, une bobine de fil, un ordinateur portable et une tasse](media:workshop-desk "L'endroit où tout cela s'écrit. La tasse n'est pas d'habitude aussi bien rangée.")

Un lien vidéo seul sur sa ligne devient une vidéo intégrée. Celle-ci est le film libre de la Blender Foundation, publié sous licence Creative Commons Attribution, ce qui nous permet de le montrer ici :

https://www.youtube.com/watch?v=aqz-KE-bpKQ

Chacun son dû : ce film est de la Blender Foundation, et ce sont dix bonnes minutes de ce qu'une petite équipe peut faire avec des logiciels libres.

## Retrouver les choses

Les articles portent des étiquettes, donc tout ce que nous avons écrit sur la reliure se trouve sur [/tag/bookbinding](/tag/bookbinding). Certains articles font partie d'une série, qui les garde dans l'ordre de lecture : [Paper, glue, thread](/series/paper-glue-thread) est celle par laquelle commencer. Si vous aimez parcourir par date, [les archives de 2026](/archive/2026) listent tout mois par mois.

La recherche porte sur le texte entier. Elle regarde les titres et les corps d'article, et elle est assez rapide pour que j'aie cessé de la remarquer, ce qui est le meilleur compliment à faire à une zone de recherche. Il y a aussi des flux, pour suivre le blog dans un lecteur sans que nous le sachions, ce que nous préférons.

## Ce qui reste bancal

J'ai promis d'être honnête. Un tableau ou un bloc de code plus large que l'écran défile sur le côté dans sa propre boîte, ce qui marche sans être joli. Les commentaires forment une liste plate, sans réponse à un commentaire pour l'instant. Et l'éditeur vous demande d'écrire le Markdown vous-même, ce que j'aime et qu'Ines supporte.

Rien de cela n'est caché. Si cela vous gêne, dites-le sous l'article, et je m'y pencherai la prochaine fois que la bouilloire sera sur le feu.

[^1]: Sur un écran étroit, la note latérale passe sous le paragraphe auquel elle appartient, donc rien n'est perdu, seulement déplacé.
[^2]: Ines en compte neuf dans son essai le plus long. Elle dit que c'est une idée de trop, et elle a probablement raison.
[^3]: Cela coûte un peu de temps de serveur à la première visite. Ensuite la page terminée vient d'un cache, ce qui explique que nous ayons cessé de nous en soucier.
