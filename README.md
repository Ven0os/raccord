<p align="center"><img src="assets/raccord.png" width="128" alt="Logo de Raccord"></p>

# Raccord

Logiciel de montage vidéo natif pour **Windows** et **Mac**, écrit en Rust (egui). Version actuelle : **0.2.1**.

Raccord réunit dans une seule fenêtre ce qu’il faut pour monter une vidéo du début à la fin : import des rushs,
timeline multipiste magnétique, 55 transitions, effets et étalonnage, fond vert, titres animés, sous-titres, formes
d’annotation, audio, enregistrement de l’écran et export MP4, GIF ou MP3. Une IA (Claude Desktop, Claude Code ou toute
application compatible MCP) peut aussi piloter le montage ouvert, action par action, sous vos yeux.

## Sommaire

- [Télécharger et installer](#télécharger-et-installer)
- [Premiers pas](#premiers-pas)
- [Fonctions](#fonctions)
- [Lien IA (MCP)](#lien-ia-mcp)
- [Raccourcis](#raccourcis)
- [Réglages de base](#réglages-de-base)
- [Données et compatibilité](#données-et-compatibilité)
- [Recompiler](#recompiler)
- [Mode capture (tests)](#mode-capture-tests)
- [Licences](#licences)

## Télécharger et installer

**Windows** (10 et 11, 64 bits) :
**[Télécharger Raccord-Setup.exe](https://github.com/Ven0os/raccord/releases/latest/download/Raccord-Setup.exe)**,
puis double-cliquez dessus. L’installeur ne pose aucune question et ne demande pas de droits administrateur. Il installe
Raccord, ffmpeg, les réglages de base et les assets, avec un raccourci sur le bureau et dans le menu Démarrer. Si
Windows affiche « Windows a protégé votre ordinateur » (l’application n’est pas signée), cliquez sur « Informations
complémentaires », puis « Exécuter quand même ».

**Mac** (macOS 11 ou plus, puces Apple et Intel) :
**[Télécharger Raccord-macOS.dmg](https://github.com/Ven0os/raccord/releases/latest/download/Raccord-macOS.dmg)**,
ouvrez-le et glissez Raccord sur le dossier Applications. ffmpeg est inclus. Une archive
[Raccord-macOS.zip](https://github.com/Ven0os/raccord/releases/latest/download/Raccord-macOS.zip) existe aussi.
L’application n’est pas signée par Apple : si macOS refuse de l’ouvrir, allez dans Réglages Système, Confidentialité
et sécurité, puis « Ouvrir quand même » (ou, dans le Terminal : `xattr -dr com.apple.quarantine /Applications/Raccord.app`).

**Mises à jour** : quand une nouvelle version sort, un bouton « Mettre à jour (x.y.z) » apparaît en haut à droite.
Sous Windows, il télécharge l’installeur, l’installe sans fenêtre dans le même dossier, puis relance Raccord ; une copie
portable (non installée) affiche un message à la place. Sur Mac, il ouvre la page de téléchargement. Au premier
lancement de chaque version, la fenêtre « Nouveautés » liste les ajouts et les corrections (elle reste disponible dans
la palette de commandes, Ctrl+K).

## Premiers pas

1. Ouvrez Raccord depuis le bureau, le menu Démarrer ou le dossier Applications.
2. Glissez des vidéos, sons, images ou dossiers sur la fenêtre, ou cliquez sur « Importer » (Ctrl+I). Avec l’option
   « Ajouter au montage à l’import », chaque fichier se place directement à la fin du montage.
3. Coupez (S), déplacez, ajoutez transitions, effets et titres depuis la bibliothèque à gauche, réglez le clip choisi
   dans l’inspecteur à droite.
4. Exportez (Ctrl+E).

Pour ouvrir directement un projet : glissez son fichier `.json` sur la fenêtre, choisissez « Ouvrir avec › Raccord »
dans l’Explorateur, ou lancez `Raccord.exe projet.json`.

## Fonctions

### Interface

- Thème bleu nuit et ardoise, accents bleu glacier, ombres douces, survols et boutons animés.
- Windows : barre de titre propre à Raccord (glisser pour déplacer, double-clic pour agrandir, boutons réduire,
  agrandir et fermer), bords redimensionnables, coins arrondis et contour fin (Windows 11 ; contour dessiné par Raccord
  sous Windows 10). Fenêtre agrandie : toute l’interface reste visible.
- Logo de Raccord sur l’exécutable, l’installeur, l’application Mac et la fenêtre.
- Palette de commandes (Ctrl+K, ou loupe de la barre du haut) : tapez quelques lettres d’une action (« scinder »,
  « fondu noir », « exporter »), sans vous soucier des accents ni des majuscules, puis Entrée. Toutes les actions y
  sont, avec leur raccourci, ainsi que chaque transition, effet, titre et forme.
- Aperçu vide : boutons « Importer des médias », « Ouvrir un projet », « Enregistrer l’écran », et liens vers les
  derniers projets.
- Projets récents : bouton horloge à côté d’« Ouvrir », avec les 8 derniers projets (dossier à droite, chemin complet
  au survol) ; un projet déplacé ou supprimé apparaît grisé.
- Aide des raccourcis : bouton « i » de la barre du haut ou F1.
- Interface en français ou en anglais : bouton EN / FR de la barre du haut (choix gardé d’une session à l’autre).
- Tâches de fond (stabilisation, proxy, suivi d’objet, sous-titres automatiques) : panneau en bas à gauche, avec
  progression et bouton d’annulation.

### Médias et import

- Import par glisser-déposer, par le bouton « Importer » ou par dossiers entiers.
- Un dossier d’images numérotées (`img0001.png`, `img0002.png`…, au moins 8 images à la suite) devient une seule vidéo
  à 30 images par seconde : idéal pour un rendu 3D ou une animation image par image.
- « Ajouter au montage à l’import » : les fichiers importés se placent à la suite sur la timeline, dans l’ordre choisi.
- Bouton « + » sur une carte de média : l’insère à la tête de lecture.
- Recherche par nom (accents et majuscules ignorés) et filtre Tout / Vidéos / Sons / Images, dès 2 médias.
- Proxies : une vidéo plus grande que 1080p reçoit seule une copie légère en 540p pour un aperçu fluide ; l’export
  utilise toujours l’original. Bouton « Créer un proxy » dans l’inspecteur pour les autres.

### Timeline et montage

- Pistes vidéo et audio en nombre libre, chacune masquable, muette et verrouillable ; marqueurs.
- Sélection multiple : Ctrl+clic, rectangle tracé sur une zone vide ou Ctrl+A. Le groupe se déplace, se copie et se
  supprime d’un bloc ; un réglage changé dans l’inspecteur s’applique à tous les clips choisis.
- Un clip lâché sur un autre est replacé au premier espace libre, avec un message.
- Clic droit sur l’en-tête d’une piste : volume de la piste et « Baisser sous les autres pistes » (la musique baisse
  seule quand une voix parle sur une autre piste).
- Voix off : bouton micro de la barre de lecture. La voix s’enregistre pendant la lecture et se place à la tête de
  lecture sur une piste audio.
- Magnétisme (bords des clips, tête de lecture, repères) avec ligne guide, touche N pour le couper.
- Zoom par curseur, clavier ou Ctrl + molette (2 à 800 pixels par seconde) ; formes d’onde lisibles même pour un son
  faible.
- Scinder un clip (S) ou toutes les pistes (Maj+S), couper le début ou la fin jusqu’à la tête de lecture en resserrant
  (Q / W), supprimer avec ou sans resserrage, dupliquer, copier, coller, coller les attributs (Ctrl+Alt+V).
- Points d’entrée et de sortie (I / O, Maj+I / Maj+O pour y aller) ; retirer (;) ou extraire en refermant le trou (').
- Lecture J / K / L jusqu’à 8×, image par image avec les flèches, décalage d’un clip d’une image (Alt + flèches),
  navigation de point de montage en point de montage.
- Fondus à la souris : glissez la pastille d’un coin haut du clip (à gauche : fondu d’entrée, à droite : de sortie).
- Menu du clic droit : scinder, dupliquer, copier, lecture à l’envers, figer l’image, détacher l’audio, retirer la
  transition, supprimer.
- Détacher l’audio (Ctrl+L) : le son d’un clip vidéo passe sur une piste audio, avec ses réglages.
- Arrêt sur image (F) et capture de l’image en PNG.
- Annuler et rétablir (Ctrl+Z / Ctrl+Y) ; sauvegarde automatique.

### Aperçu

- Un clic sur une image sélectionne son clip ; glissez-la pour la déplacer (aimantée aux lignes du centre ; Maj pour
  la placer librement) ; glissez une poignée d’angle pour l’agrandir. Un titre se saisit par son texte, une forme par
  son contour.
- Barre de lecture : vumètre stéréo, grille de cadrage (G : tiers, centre, zones d’action et de texte), zoom de
  l’aperçu (Ajuster, 50 %, 100 %, 200 %).
- L’aperçu utilise la même chaîne de filtres que l’export : ce que vous voyez est ce qui sera exporté.

### Inspecteur

Réglages du clip sélectionné, par sections :

- **Temps** : vitesse au millième (0,25× à 4×), rampe de vitesse (vitesse de début et de fin), ralenti en un clic,
  lecture inversée.
- **Transition** vers le clip suivant.
- **Image** : placement en un clic (Ajuster, Remplir, incrustation dans un coin), échelle, position, rotation, opacité,
  mode de fusion (produit, superposition claire, incrustation, addition, assombrir, éclaircir, différence),
  stabilisation et proxy.
- **Animation** : images clés de position, échelle, rotation, opacité et volume, avec courbe (linéaire, accélération,
  décélération, douce). Une fois la première posée, tout changement à un autre instant ajoute une image clé ; des
  losanges les montrent sur le clip.
- **Rognage** : gauche, droite, haut, bas ; les bords rognés laissent voir la piste du dessous.
- **Fond vert** : couleur de studio verte ou bleue, au choix, ou détectée automatiquement ; Tolérance, Douceur,
  Reflets.
- **Mouvement** : zoom et panoramique progressifs jusqu’à la fin du clip, avec choix de l’accélération.
- **Masque** : garder, flouter ou pixeliser une ellipse ou un rectangle (bord adouci, effet inversé), et « Suivre
  l’objet » pour que la zone suive un visage ou une plaque dans tout le clip.
- **Couleur** : température, nuance, luminosité, contraste, gamma, saturation, teinte.
- **Étalonnage** : LUT `.cube` et courbes lumière, rouge, vert et bleu.
- **Effets** : flou, netteté, vignettage, noir et blanc, sépia, miroirs.
- **Audio** : volume, fondus, débruitage, niveau égal, graves, aigus, préréglage « Voix claire », sous-titres
  automatiques.
- **Titre** et **Annotation** (voir plus bas).

Les nombres s’affichent avec une virgule (« 2,50 s ») ; cliquez sur une valeur pour la taper, avec ou sans unité
(« 50 % », « +3 dB »).

### Transitions

55 transitions, glissées sur une coupe ou appliquées à toutes les coupes :

- **Fondus** : enchaîné, noir, blanc, gris, rapide, lent, dissolution.
- **Volets** : droits, doux, en coin, diagonaux, radial.
- **Mouvements** : glissements, recouvrements, dévoilements, zoom, compressions.
- **Formes** : iris, ouvertures et fermetures.
- **Stylisées** : pixels, flou, tranches, vent.

### Effets

Préréglages en un clic : noir et blanc, sépia, couleurs vives, délavé, ton chaud, ton froid, cinéma, nuit
américaine, netteté, vignettage, flou, miroir. Chaque réglage reste modifiable ensuite dans l’inspecteur.

### Titres et textes animés

- Polices Arial, Segoe UI, Times New Roman, Courier New, Impact ; gras, italique, alignement des lignes, couleur.
- Fond, contour, ombre douce, halo lumineux autour des lettres, espacement des lettres.
- Boîte à coins arrondis avec bordure colorée, petite étiquette au-dessus du texte (« VOUS », « IA »…), coche verte
  devant chaque ligne.
- Apparition animée du texte :
  - **Frappe** : le texte s’écrit lettre par lettre, avec un curseur clignotant ;
  - **Lettres** : les lettres tombent en place une à une ;
  - **Lignes** : les lignes apparaissent l’une après l’autre ;
  - **Compteur** : le premier nombre du texte compte depuis 0 (« 0 % » jusqu’à « 100 % »).
  Départ et durée se règlent dans l’inspecteur.
- Préréglages : simple, avec contour, ombré, bas de page, sous-titre, grand titre, citation, bulle de message, liste
  cochée.
- Mouvement, fondus, position et échelle comme pour une image.

### Sous-titres

« Importer des sous-titres… » (onglet Titres) lit un fichier `.srt` ou `.vtt` (UTF-8 ou Windows-1252) ; chaque réplique
devient un titre sur une piste « Sous-titres », modifiable comme les autres.

« Sous-titres automatiques » (inspecteur, section Audio) reconnaît la voix du clip avec whisper, sur ce PC. Le modèle
(environ 148 Mo) se télécharge une fois, après accord ; aucun son n’est envoyé.

### Annotations

Formes à poser sur l’image : rectangle, ellipse, flèche, surbrillance ; taille, épaisseur, couleur du trait et du
remplissage.

### Audio

Pistes audio mixées, volume jusqu’à 400 %, fondus, débruitage, niveau égal, graves et aigus (±12 dB), vumètre stéréo.

### Enregistrement de l’écran

Plein écran avec le microphone au choix ; l’enregistrement arrive directement dans les médias.

### Export

- MP4 (H.264 et AAC), GIF ou MP3, en 4K, 1080p, 720p, 480p ou à la taille du projet, en qualité Rapide, Standard ou
  Haute.
- Préréglages : YouTube 1080p, TikTok · Reels · Shorts, Web léger, Master 4K, Brouillon, GIF court, Podcast. Un projet
  horizontal passe en 1080 × 1920 en un clic.
- Encodage par la carte graphique (NVIDIA NVENC, AMD AMF, Intel Quick Sync, Apple VideoToolbox) quand elle existe :
  bien plus rapide. Si la carte refuse, l’export reprend seul sur le processeur.
- Partie exportée : I et O pour le début et la fin, Maj+X pour tout exporter.
- Volume normalisé : le son est mesuré puis ajusté d’un seul coup à −14 LUFS (crêtes sous −1,5 dB), le niveau
  conseillé par YouTube et les plateformes d’écoute.
- Progression et annulation pendant l’export ; titres animés rendus image par image.

## Lien IA (MCP)

Une application IA compatible MCP (Claude Desktop, Claude Code…) peut piloter le montage ouvert dans Raccord :
importer des fichiers ou des dossiers, placer, déplacer, scinder et supprimer des clips, ajouter des pistes, des titres
animés, des formes, des transitions et des effets, régler n’importe quel champ d’un clip, regarder une image du
résultat, créer ou ouvrir un projet, enregistrer et exporter. Exemple de demande : « Mets les vidéos du dossier
Vacances bout à bout avec un fondu entre chaque plan et un titre au début. »

- Raccord doit être ouvert : c’est la fenêtre qui fait le travail, et vous voyez chaque modification en direct.
  `Raccord.exe --mcp` n’est que le pont entre l’IA et la fenêtre. Le lien reste sur l’ordinateur (`127.0.0.1`, ports
  47810 à 47813). Raccord peut être ouvert avant ou après l’application IA.
- Chaque action de l’IA est une étape d’annulation (Ctrl+Z) et s’affiche dans une notification « IA · … ».
- Bouton maillon de la barre du haut (« Lien IA ») : état du lien, interrupteur « Autoriser l’IA », configuration à
  copier avec le chemin exact de `Raccord.exe`, dernières actions de l’IA.
- L’IA ne modifie pas une piste verrouillée et n’écrase pas un fichier existant sans le demander (`overwrite`). Un
  projet remplacé par `new_project` ou `open_project` se récupère avec Ctrl+Z.

**Claude Desktop** : Paramètres › Développeur › Modifier la configuration, ajoutez l’entrée `raccord` dans
`claude_desktop_config.json` (avec le chemin de votre `Raccord.exe`), puis redémarrez Claude Desktop :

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
| `get_project` | état du montage : format, pistes et clips, médias, tête de lecture, partie exportée, export en cours |
| `get_frame` | image JPEG du montage à un instant, rendue comme à l’export |
| `import_media` | importe des fichiers ou des dossiers (séquences d’images comprises) et les place à la suite si demandé |
| `add_clip` | place un média importé sur une piste |
| `add_title` | ajoute un titre dans le style d’un préréglage (bulle de message, liste cochée…) |
| `update_clip` | change des champs d’un clip : temps, position, échelle, rotation, opacité, fondus, vitesse et rampe, effets, rognage, fond vert, mouvement, masque, fusion, LUT, courbes, audio, titre (boîte, étiquette, coches, halo, espacement, animation), forme |
| `set_keyframe` / `remove_keyframes` | poser une image clé (position, échelle, rotation, opacité, volume, courbe) ou les retirer |
| `select_clips` | sélectionner un ou plusieurs clips dans la fenêtre |
| `show_ui` | ouvrir un onglet de la bibliothèque ou une fenêtre (export, aide, nouveautés…) |
| `screenshot_window` | capture de toute la fenêtre de Raccord, pour voir l’interface |
| `record_window` | filmer la fenêtre de Raccord (démonstration, tutoriel) ; la vidéo arrive dans les médias |
| `start_job` / `list_jobs` | lancer une stabilisation, un proxy, un suivi d’objet ou des sous-titres automatiques ; suivre les tâches |
| `voice_over` | démarrer ou arrêter l’enregistrement d’une voix off |
| `make_vertical` | passer le projet en 1080 × 1920 |
| `move_clip` / `delete_clip` / `split_clip` | déplacer, supprimer (avec ou sans resserrage), scinder un clip ou toutes les pistes |
| `set_transition` | transition d’un clip, ou de toutes les coupes |
| `apply_effect` | préréglage d’effet |
| `add_track` / `set_track` | ajouter une piste ; couper le son, masquer, verrouiller, régler le volume, la baisse automatique, ou supprimer une piste |
| `add_shape` | ajouter une forme (rectangle, ellipse, flèche, surbrillance) |
| `add_marker` / `seek` | marqueur, tête de lecture |
| `set_format` | taille et cadence du projet |
| `new_project` / `open_project` | projet vide, ou ouverture d’un fichier `.json` |
| `undo` / `redo` | annuler / rétablir |
| `save_project` | enregistre le projet (chemin absolu `.json`) |
| `export_video` | lance un export MP4, GIF ou MP3 (carte graphique au choix) ; la progression se lit avec `get_project` |

Les outils ajoutés dans une nouvelle version n’apparaissent dans l’application IA qu’après l’avoir relancée (ou
reconnecté le serveur `raccord`).

## Raccourcis

Liste complète dans l’application : bouton « i » de la barre du haut ou F1.

| Touche | Action |
| --- | --- |
| Ctrl+K | palette de commandes |
| Espace | lecture / pause |
| J / K / L | lecture arrière / pause / avant ; J ou L encore : 2×, 4×, 8× |
| S / Maj+S | scinder le clip / scinder toutes les pistes |
| Q / W | couper le début / la fin du clip jusqu’à la tête de lecture et resserrer |
| Suppr / Maj+Suppr | supprimer / supprimer et resserrer la piste |
| Ctrl+D | dupliquer le clip |
| Ctrl+R | inverser le clip |
| Ctrl+L | détacher l’audio du clip vidéo |
| Ctrl+Alt+V | coller les attributs du clip copié |
| I / O / Maj+X | début / fin de la partie à exporter / tout exporter |
| Maj+I / Maj+O | aller au point d’entrée / de sortie |
| ; / ' | retirer entre entrée et sortie / extraire en refermant le trou |
| F | arrêt sur image (2 s) |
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
| Ctrl+A · Ctrl+clic | sélectionner tous les clips · ajouter ou retirer un clip de la sélection |
| F1 | aide des raccourcis |

## Réglages de base

L’installation contient `config\parametres.json` (Mac : `Raccord.app/Contents/Resources/config`) :

```json
{
  "nouveau_projet": { "largeur": 1920, "hauteur": 1080, "images_par_seconde": 30 },
  "export": { "qualite": "Standard", "volume_normalise": false },
  "ajouter_au_montage_a_l_import": true
}
```

- `nouveau_projet` : format des nouveaux projets.
- `export` : qualité proposée à l’export (`Rapide`, `Standard` ou `Haute`) et volume normalisé.
- `ajouter_au_montage_a_l_import` : état de départ de l’option du même nom.

Pour les changer sans toucher à l’installation, copiez ce fichier dans `%LOCALAPPDATA%\Raccord\parametres.json`
(Mac : `~/Library/Application Support/Raccord/parametres.json`) : cette copie est lue en priorité au lancement. Un champ
absent ou une valeur invalide reprend la valeur par défaut. Le dossier `assets` de l’installation contient le logo
(`raccord.png`, `raccord.ico`) et la police d’icônes.

## Données et compatibilité

- Sauvegarde automatique : `%LOCALAPPDATA%\Raccord\autosave.json` (Mac : `~/Library/Application Support/Raccord`).
- Arrêts sur image : dossier `freeze` ; enregistrements d’écran : `enregistrements` ; séquences d’images converties :
  `sequences` ; projets récents : `recents.json` ; proxies : `proxies` ; vidéos stabilisées : `stabilise` ; modèle de
  reconnaissance de la voix : `modeles` ; langue de l’interface : `langue.txt`.
- Les projets sont des fichiers `.json`. Les réglages apparus au fil des versions ont des valeurs par défaut : un ancien
  projet s’ouvre à l’identique.

## Recompiler

Il faut Rust (édition 2024). À la racine du dépôt : `cargo build --release`. Le résultat est
`target/release/raccord.exe` (avec le logo, lié par `build.rs` depuis `assets/raccord.res`). La version distribuée est
compilée avec `cargo build --profile dist`.

Le logo se redessine avec `python installer/logo.py` ; `python installer/icons.py` en tire `raccord.ico`,
`raccord.icns` et `raccord.res` (Pillow requis). La CI (`.github/workflows/release.yml`) construit l’installeur Windows
(Inno Setup) et l’application Mac universelle à chaque tag `v*`.

## Mode capture (tests)

`raccord.exe --screenshot sortie.png [projet.json] [--at SECONDES] [--tab medias|transitions|effets|titres|annotations] [--select ID_CLIP] [--dialog export|record|toast|ffmpeg|recents|help|lien|palette|notes] [--size 1000x640] [--grid] [--scroll POINTS] [--play]`

`--scroll` fait défiler l’inspecteur, pour voir ses dernières sections. `RACCORD_LANG=en` (ou `fr`) choisit la langue
de l’interface pour cette session.

Variables d’environnement pour les tests : `RACCORD_SANS_ETAT=1` (ni sauvegarde automatique ni projets récents) et
`RACCORD_LIEN_PORT=47899` (le lien IA utilise ce port seulement, pour ne jamais toucher la fenêtre de travail).

## Licences

- ffmpeg 9.1 ([gyan.dev](https://www.gyan.dev/ffmpeg/builds/) sur Windows, [martin-riedl.de](https://ffmpeg.martin-riedl.de)
  sur Mac), licence GPL v3 ; code source sur [ffmpeg.org](https://ffmpeg.org/download.html).
- Police [Material Icons](https://github.com/google/material-design-icons) de Google (licence Apache 2.0, copiée dans
  `assets/`), utilisée sur Mac.
