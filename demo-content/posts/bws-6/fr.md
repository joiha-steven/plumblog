---
slug: des-sauvegardes-que-vous-avez-vraiment-restaurees
title: Des sauvegardes que vous avez vraiment restaurées
excerpt: Tomasz décrit la routine de sauvegarde du site de l'atelier et la seule règle qui compte. Une sauvegarde n'existe qu'après avoir été restaurée par quelqu'un.
tags: [software, backups, tools]
series: building-the-workshop-site
series_position: 6
status: published
published_at: 2026-01-15T08:00:00Z
pinned: false
kind: post
cover: backup-restore
comments: true
---
## La sauvegarde qui n'en était pas une

Toute l'année dernière, nous avions une sauvegarde. Je le sais parce qu'un script tournait chaque nuit, écrivait un fichier et m'envoyait un message guilleret pour dire qu'il avait fini. Le fichier faisait 0 octet. Pendant onze semaines.

Je l'ai découvert par hasard. Je cherchais une ancienne version d'un article et j'ai ouvert le dossier des sauvegardes pour la récupérer. Onze semaines de fichiers nocturnes, tous vides. J'avais déplacé un dossier, le script visait un chemin qui n'existait plus, et il annonçait quand même la réussite, parce que la commande qui avait échoué n'était pas la dernière du script.

Rien n'a été perdu, puisque le site est un dossier de fichiers texte qui vit aussi sous gestion de versions. Mais pendant onze semaines, notre filet de sécurité n'était qu'un décor. Ce dont je me souviens le mieux, c'est que le message répétait sans relâche que tout allait bien.

## Ce qu'est une sauvegarde

Un fichier qu'on n'a jamais restauré est un espoir. Une sauvegarde, c'est une copie dont on s'est déjà servi pour remettre quelque chose en place, et la seule façon de le savoir est de le faire. Pour moi, la restauration est désormais le produit, et la copie n'en est que le sous-produit.

![Schéma en deux étapes : une base de données copiée vers un coffre, puis restaurée dans une base neuve](media:backup-restore "Première étape : la copie vers le coffre. Deuxième étape, celle que nous avons sautée pendant onze semaines : la restauration dans une base neuve, puis la vérification.")

## La routine

Notre routine est modeste. Chaque nuit, le script range le dossier du site et l'index de recherche dans une seule archive, écrit une somme de contrôle à côté, puis copie les deux sur un second disque et dans un espace de stockage situé dans un autre pays. Au moindre échec, le script s'arrête.

```bash
#!/usr/bin/env bash
set -euo pipefail

stamp=$(date +%Y-%m-%d)
archive="site-$stamp.tar.gz"

tar -czf "$archive" -C "$HOME/workshop" site
sha256sum "$archive" > "$archive.sha256"

# Une archive de zéro octet est un échec, pas une réussite.
test -s "$archive" || { echo "empty archive" >&2; exit 1; }

cp "$archive" "$archive.sha256" /Volumes/second-disk/backups/
echo "ok $archive $(stat -f %z "$archive") bytes"
```

Deux lignes de ce script viennent tout droit des onze semaines vides. `set -euo pipefail` arrête tout dès que quelque chose se passe mal, et la ligne `test -s` refuse un fichier vide. Le message final indique maintenant le nombre d'octets écrits : une archive vide se verrait dans le message, et pas seulement dans le dossier.

> [!WARNING]
> Une somme de contrôle prouve que le fichier copié est bien celui qu'on a fabriqué. Elle ne prouve pas qu'il vaut quelque chose. Nos archives vides en sont la preuve : leurs sommes étaient parfaitement justes.

## L'exercice

Le premier lundi de chaque mois, je restaure la dernière archive dans un dossier neuf et j'ouvre le site à partir de là. Je le fais sur une autre machine que celle qui a produit la sauvegarde, car une sauvegarde qui ne se restaure que chez elle n'a pas été testée du tout. La liste de contrôle se trouve dans le dossier, à côté du script.

- [x] Prendre l'archive la plus récente et comparer sa taille à celle de la semaine passée
- [x] Vérifier la somme de contrôle
- [x] La décompresser dans un dossier vide sur l'autre portable
- [x] Construire le site à partir des fichiers décompressés
- [ ] Ouvrir trois pages et une photographie dans le navigateur
- [ ] Chercher un mot tiré du dernier article
- [ ] Noter la date et la durée sur la fiche

Les cases cochées correspondent à ce que j'ai fait en décembre. Les trois dernières sont vides parce que j'ai écrit cet article avant de les terminer, et je les cocherai honnêtement. Je chronomètre l'ensemble : l'exercice me prend 14 minutes, dont environ 6 à attendre que l'archive descende depuis l'espace de stockage.

## Ce que l'exercice a révélé

En un an, il a trouvé trois choses, ce qui est plus que je n'attendais. La restauration ne contenait pas les fichiers de polices, que j'avais rangés hors du dossier du site. Ensuite, la copie dans le stockage distant avait deux jours de retard à cause d'une clé expirée. Le dernier défaut était mineur : la liste supposait que l'autre portable avait l'outil de construction installé, ce qui n'était pas le cas.

Aucun de ces problèmes n'aurait paru dans un message affirmant que tout va bien. Ils sont apparus parce qu'une personne a décompressé l'archive et essayé d'y lire une page, sur une machine à qui personne n'avait dit à quoi s'attendre.

Je garde un exemplaire imprimé de la liste dans l'atelier, pincé sur l'étagère au-dessus des colles. Ines prétend que c'est le seul de mes documents qu'elle ait jamais lu jusqu'au bout. Elle dit que c'est parce qu'il est court et qu'il a des cases à cocher.
