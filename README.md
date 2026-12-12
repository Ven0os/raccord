# Raccord

Logiciel de montage vidéo natif pour Windows (Rust, egui).

## Télécharger

**[Télécharger Raccord-Setup.exe](https://github.com/Ven0os/raccord/releases/latest/download/Raccord-Setup.exe)**
(Windows 64 bits) et double-cliquez dessus. Il installe en une fois Raccord et tout ce qu’il lui faut (ffmpeg compris),
sans droits administrateur, avec un raccourci sur le bureau et dans le menu Démarrer.

Si Windows affiche « Windows a protégé votre ordinateur » (l’application n’est pas signée), cliquez sur
« Informations complémentaires », puis « Exécuter quand même ».

**Mac** (macOS 11 ou plus, puces Apple et Intel) :
**[Télécharger Raccord-macOS.dmg](https://github.com/Ven0os/raccord/releases/latest/download/Raccord-macOS.dmg)**,
ouvrez-le et glissez Raccord sur le dossier Applications. ffmpeg est inclus. L’application n’est pas signée par Apple : si macOS
refuse de l’ouvrir, allez dans Réglages Système, Confidentialité et sécurité, puis « Ouvrir quand même »
(ou, dans le Terminal : `xattr -dr com.apple.quarantine /Applications/Raccord.app`).

Quand une nouvelle version sort, un bouton « Mettre à jour » apparaît en haut à droite. Sous Windows, il télécharge et
installe la mise à jour, puis relance Raccord ; sur Mac, il ouvre la page de téléchargement.

## Lancer

Ouvrez Raccord depuis le bureau ou le menu Démarrer. Pour ouvrir directement un projet : glissez son fichier `.json` sur la fenêtre,
choisissez « Ouvrir avec › Raccord » dans l’Explorateur, ou lancez `Raccord.exe projet.json`.

## Recompiler

Il faut Rust (édition 2024). À la racine du dépôt, dans un nouveau terminal : `cargo build --release`. Le résultat est
`target/release/raccord.exe`.

## Lien IA (MCP)

Une application IA compatible MCP (Claude Desktop, Claude Code…) peut piloter le montage ouvert dans Raccord :
importer des fichiers ou des dossiers entiers, placer, déplacer, scinder et supprimer des clips, ajouter titres,
transitions et effets, régler n’importe quel champ d’un clip, regarder une image du résultat, enregistrer et exporter.
Exemple de demande : « Mets les vidéos du dossier Vacances bout à bout avec un fondu entre chaque plan et un titre au début. »

- Raccord doit être ouvert : c’est la fenêtre qui fait le travail, et vous voyez chaque modification en direct.
  `Raccord.exe --mcp` n’est que le pont entre l’IA et la fenêtre ; il n’ouvre aucune fenêtre et n’écrit aucun fichier.
  Le lien reste sur l’ordinateur (`127.0.0.1`, ports 47810 à 47813). Raccord peut être ouvert avant ou après
  l’application IA, et fermé puis rouvert : le pont le retrouve à chaque demande.
- Chaque action de l’IA est une étape d’annulation (Ctrl+Z) et s’affiche dans une notification « IA · … ». Pendant
  que vous glissez un clip ou un curseur, l’IA attend que vous relâchiez la souris (5 secondes au plus).
- Bouton maillon de la barre du haut (« Lien IA ») : état du lien, interrupteur « Autoriser l’IA » (coupé, l’IA reçoit
  un refus à chaque demande ; il se rallume au prochain lancement), configuration à copier avec le chemin exact de `Raccord.exe`, dernières actions de l’IA.
  Un point vert s’allume sur le bouton pendant que l’IA travaille.
- L’IA ne peut ni ouvrir, ni fermer, ni remplacer le projet, ni modifier une piste verrouillée, ni écraser un fichier
  existant sans le demander explicitement (`overwrite`).

**Claude Desktop** : Paramètres › Développeur › Modifier la configuration, puis ajoutez l’entrée `raccord` dans
`claude_desktop_config.json` (remplacez le chemin ci-dessous par celui de votre `Raccord.exe`) et
redémarrez Claude Desktop :

```json
{
  "mcpServers": {
    "raccord": {
      "command": "C:\\chemin\\vers\\Raccord.exe",
      "args": ["--mcp"]
    }
  }
}
```

**Claude Code** (pour tous vos projets), dans un terminal :

```
claude mcp add --scope user raccord -- "C:\chemin\vers\Raccord.exe" --mcp
```

Outils proposés à l’IA :

| Outil | Rôle |
| --- | --- |
| `get_project` | état du montage : format, pistes et clips (champs non par défaut), médias, tête de lecture, partie exportée, export en cours |
| `get_frame` | image JPEG du montage à un instant (768 pixels de large par défaut) |
| `import_media` | importe des fichiers ou des dossiers (300 fichiers au plus), et les place à la suite sur la timeline si demandé |
| `add_clip` | place un média importé sur une piste |
| `add_title` | ajoute un titre, dans le style d’un préréglage |
| `update_clip` | change des champs d’un clip : temps, position, échelle, rotation, opacité, fondus, vitesse, effets, rognage, fond vert, mouvement, audio, titre, forme |
| `move_clip` / `delete_clip` / `split_clip` | déplacer, supprimer (avec ou sans resserrage), scinder un clip ou toutes les pistes |
| `set_transition` | transition d’un clip, ou de toutes les coupes (55 transitions) |
| `apply_effect` | préréglage d’effet (noir et blanc, cinéma…) |
| `add_marker` / `seek` | marqueur, tête de lecture |
| `set_format` | taille et cadence du projet |
| `undo` / `redo` | annuler / rétablir |
| `save_project` | enregistre le projet (chemin absolu `.json`) |
| `export_video` | lance un export MP4, GIF ou MP3 ; la progression se lit avec `get_project` |

## Fonctions

- Interface bleu nuit / ardoise, accents bleu glacier, ombres douces, survols et boutons animés.
- Palette de commandes (Ctrl+K, ou loupe de la barre du haut) : tapez quelques lettres d’une action (« scinder », « fondu noir », « exporter »), sans vous soucier des accents ni des majuscules, puis Entrée. Toutes les actions y sont, avec leur raccourci, ainsi que chaque transition, effet, titre et forme.
- Aperçu interactif : un clic sur une image sélectionne son clip (celui du dessus) ; glissez-la pour la déplacer (elle s’aimante aux lignes du centre ; Maj pour la placer librement) ; glissez une poignée d’angle pour l’agrandir ou la réduire. Un titre se saisit par son texte, une forme par son contour, une image rognée par sa partie visible ; les pistes verrouillées ne bougent pas. Un mouvement (zoom / panoramique) suit le clip déplacé.
- Aperçu vide : boutons « Importer des médias », « Ouvrir un projet », « Enregistrer l’écran », et liens vers les derniers projets.
- Projets récents : bouton horloge à côté d’« Ouvrir », avec les 8 derniers projets ouverts ou enregistrés (dossier à droite, chemin complet au survol) ; un projet déplacé ou supprimé apparaît grisé.
- Bibliothèque à onglets : Médias, Transitions (55), Effets, Titres, Annotations (formes). Glissez une carte sur la timeline, ou cliquez pour l’appliquer.
- Médias : recherche par nom (accents et majuscules ignorés) et filtre Vidéos / Sons / Images, dès 4 médias.
- Transitions par familles : fondus (noir, blanc, gris, rapide, lent, dissolution), volets (droits, doux, en coin, diagonaux, radial), mouvements (glissements, recouvrements, dévoilements, zoom, compressions), formes (iris, ouvertures et fermetures), stylisées (pixels, flou, tranches, vent).
- Inspecteur par sections :
  - Temps : vitesse, ralenti en un clic, lecture inversée.
  - Transition.
  - Image : placement en un clic (Ajuster, Remplir, incrustation dans un coin), échelle, position, rotation, opacité.
  - Rognage : gauche, droite, haut, bas ; les bords rognés deviennent transparents et la piste du dessous apparaît.
  - Fond vert : la couleur du fond devient transparente et la piste du dessous apparaît. Couleur : vert ou bleu de studio, une couleur au choix, ou celle que Raccord détecte sur les bords de l’image sous la tête de lecture. Réglages : Tolérance (quelles nuances partent), Douceur (bord du sujet), Reflets (retire le reflet vert ou bleu sur le sujet) et « Réglages par défaut ». Les zones déjà transparentes d’une image PNG le restent.
  - Mouvement (zoom / panoramique).
  - Couleur : température, nuance, luminosité, contraste, gamma, saturation, teinte.
  - Effets : flou, netteté, vignettage, N&B, sépia, miroirs.
  - Audio : volume, fondus, débruitage, niveau égal, graves, aigus, préréglage « Voix claire ».
  - Titre : police, gras, italique, alignement des lignes, fond, contour, ombre.
  - Annotation.
- Tous les nombres de l’inspecteur s’affichent avec une virgule (« 2,50 s », « 1,25× ») ; l’opacité, le volume et le rognage en pourcentage. Cliquez sur une valeur pour la taper : virgule ou point, avec ou sans l’unité (« 50 % », « +3 dB », « 2,5 s »).
- Préréglages d’effets : noir et blanc, sépia, couleurs vives, délavé, ton chaud / froid, cinéma, nuit américaine, netteté, vignettage, flou, miroir.
- Préréglages de titres : simple, avec contour, ombré, bas de page, sous-titre, grand titre, citation.
- Sous-titres : « Importer des sous-titres… » (onglet Titres) lit un fichier `.srt` ou `.vtt` (UTF-8 ou Windows-1252) ; chaque réplique devient un titre sur une nouvelle piste « Sous-titres », modifiable comme n’importe quel titre.
- Menu du clic droit sur un clip : scinder, dupliquer, copier, lecture à l’envers, figer l’image, détacher l’audio, retirer la transition, supprimer (avec ou sans resserrage).
- Détacher l’audio (Ctrl+L) : le son d’un clip vidéo passe sur une piste audio, avec ses réglages, pour le régler ou le couper à part.
- Montage : copier / coller, dupliquer, scinder une piste ou toutes les pistes, couper le début / la fin jusqu’à la tête de lecture en resserrant (Q / W), suppression avec resserrage, décalage d’une image, navigation de point de montage en point de montage.
- Timeline : magnétisme (bords des clips, tête de lecture, repères) avec ligne guide, zoom par curseur, clavier ou Ctrl + molette (2 à 800 pixels par seconde), formes d’onde lisibles même pour un son faible.
- Fondus à la souris : survolez ou sélectionnez un clip, puis glissez la pastille d’un coin haut (à gauche : fondu d’entrée, à droite : fondu de sortie). La durée s’affiche près du pointeur, arrondie à l’image ; les deux fondus ne se chevauchent jamais.
- Pistes ajoutables, masquables et verrouillables ; marqueurs ; arrêt sur image ; capture d’image en PNG.
- Barre de lecture : vumètre stéréo (vert, orange, rouge), grille de cadrage et zoom de l’aperçu (Ajuster, 50 %, 100 %, 200 %). Dans une fenêtre étroite, elle passe sur deux lignes : aucun outil n’est caché.
- Grille de cadrage (bouton grille ou G) : lignes des tiers, centre, zone d’action (90 % de l’image) et zone des textes (80 %), que les téléviseurs et téléphones ne coupent pas. Elle n’apparaît que dans l’aperçu, jamais dans l’export.
- Partie exportée : touches I et O (ou clic droit sur la règle) pour le début et la fin ; la plage est surlignée sur la timeline ; Maj+X ou « Tout le montage » dans la fenêtre d’export pour tout exporter.
- Export MP4, GIF ou MP3, en 4K, 1080p, 720p, 480p ou à la taille du projet, avec trois niveaux de qualité, et des préréglages (YouTube 1080p, Web léger, Master 4K, Brouillon, GIF court, Podcast).
- Volume normalisé (MP4 et MP3) : le son du montage est d’abord mesuré, puis monté ou baissé d’un seul coup à −14 LUFS (crêtes sous −1,5 dB), le niveau conseillé par YouTube et les plateformes d’écoute. Seul le fichier exporté change, pas la lecture dans Raccord.
- Enregistrement de l’écran (plein écran, microphone au choix) ajouté directement aux médias.

L’aperçu utilise la même chaîne de filtres ffmpeg que l’export (`export::clip_filters`) pour les couleurs, effets,
rognages et fonds verts ; les transitions sont redessinées d’après les formules de `xfade`, sur tous les cœurs du processeur
(environ 1 ms par image en 960 × 540). Des tests comparent l’aperçu et l’export image par image pour chacune des
55 transitions, dans quatre dispositions : plein cadre, incrustation centrée, incrustations décalées (avec opacité),
et plein cadre rogné au-dessus d’un fond. D’autres tests comparent l’aperçu et l’export d’un clip sur fond vert placé
au-dessus d’un dégradé, seul puis pendant une transition (fondu, dissolution, volet).

Remarques :
- Un clip inversé est lu image par image dans l’aperçu (lecture moins fluide) ; à l’export il est décodé par morceaux de 5 s pour limiter la mémoire.
- Au moins 16 titres simples à la suite (sous-titres importés) passent par une seule entrée ffmpeg ; un graphe de filtres très long est transmis dans un fichier (`-/filter_complex`, ffmpeg 7 ou plus récent).
- Le gras et l’italique utilisent les fichiers de police de Windows ; Impact n’en a pas, ils sont alors dessinés par Raccord.

## Raccourcis

Liste complète dans l’application : bouton « i » de la barre du haut ou F1.

| Touche | Action |
| --- | --- |
| Ctrl+K | palette de commandes |
| J / K / L | lecture arrière / pause / avant ; J ou L encore : 2×, 4×, 8× |
| Maj+I / Maj+O | aller au point d’entrée / de sortie |
| ; / ' | retirer entre entrée et sortie / extraire en refermant le trou |
| Ctrl+Alt+V | coller les attributs du clip copié |
| Espace / K / L / J | lecture-pause / pause / lecture / recul d’une seconde |
| S / Maj+S | scinder le clip / scinder toutes les pistes |
| Q / W | couper le début / la fin du clip jusqu’à la tête de lecture et resserrer |
| Suppr / Maj+Suppr | supprimer / supprimer et resserrer la piste |
| Ctrl+D | dupliquer le clip |
| Ctrl+R | inverser le clip |
| Ctrl+L | détacher l’audio du clip vidéo |
| Clic droit sur un clip | menu du clip |
| Coin haut d’un clip (glisser) | fondu d’entrée (à gauche) / de sortie (à droite) |
| Image dans l’aperçu | clic : sélectionner ; glisser : déplacer (Maj : sans aimant) ; angle : agrandir |
| F | arrêt sur image (2 s) |
| I / O / Maj+X | début / fin de la partie à exporter / tout exporter |
| M / Maj+M | ajouter / retirer un marqueur |
| , / . | marqueur précédent / suivant |
| Flèche haut / bas | point de montage précédent / suivant |
| Flèches (Maj : une seconde) | une image |
| Alt + flèches | décaler le clip sélectionné d’une image |
| + / - / Maj+Z | zoomer / dézoomer / afficher tout le montage |
| N | magnétisme |
| G | grille de cadrage |
| Ctrl+Z / Ctrl+Y | annuler / rétablir |
| Ctrl+C / Ctrl+V | copier / coller |
| Ctrl+S / Ctrl+Maj+S / Ctrl+O | enregistrer / enregistrer sous / ouvrir |
| Ctrl+I / Ctrl+E | importer / exporter |
| Origine / Fin | début / fin |
| Ctrl + molette | zoom de la timeline |
| F1 | aide des raccourcis |

## Compatibilité des projets

Les nouveaux réglages (couleur, inversion, niveau égal, graves et aigus, rognage, fond vert, style des titres, partie
exportée, nouvelles transitions) ont des valeurs par défaut : les anciens projets s’ouvrent à l’identique.

## Données

La sauvegarde automatique se trouve dans `%LOCALAPPDATA%\Raccord\autosave.json`. Au premier lancement, l’ancienne
sauvegarde `%LOCALAPPDATA%\Montage\autosave.json` est reprise si elle existe. Les arrêts sur image sont rangés dans
`%LOCALAPPDATA%\Raccord\freeze`, les enregistrements d’écran dans `%LOCALAPPDATA%\Raccord\enregistrements`, la liste
des projets récents dans `%LOCALAPPDATA%\Raccord\recents.json`.

## Réglages de base

L’installation contient `config\parametres.json` (sur Mac : `Raccord.app/Contents/Resources/config`) : format des
nouveaux projets (largeur, hauteur, images par seconde), qualité d’export (`Rapide`, `Standard` ou `Haute`), volume
normalisé et ajout au montage à l’import. Pour les changer sans toucher à l’installation, copiez ce fichier dans
`%LOCALAPPDATA%\Raccord\parametres.json` (Mac : `~/Library/Application Support/Raccord/`) : cette copie est lue en
priorité au lancement. Le dossier `assets` contient le logo (`raccord.png`, `raccord.ico`) et la police d’icônes.

## Mode capture (tests)

`raccord.exe --screenshot sortie.png [projet.json] [--at SECONDES] [--tab medias|transitions|effets|titres|annotations] [--select ID_CLIP] [--dialog export|record|toast|ffmpeg|recents|help|lien|palette] [--size 1000x640] [--grid] [--scroll POINTS] [--play]`

`--scroll` fait défiler l’inspecteur, pour voir ses dernières sections (Fond vert, Couleur, Effets, Audio).

Variables d’environnement pour les tests : `RACCORD_SANS_ETAT=1` (ni sauvegarde automatique ni projets récents, lus ou
écrits) et `RACCORD_LIEN_PORT=47899` (le lien IA de la fenêtre et du pont utilise ce port seulement, pour ne jamais
toucher la fenêtre de travail).

La version Mac embarque la police [Material Icons](https://github.com/google/material-design-icons) de Google
(licence Apache 2.0, copiée dans `assets/`).
