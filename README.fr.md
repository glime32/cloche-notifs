# cloche-notifs

Plasma oublie ses notifications quand on ferme la session. Ici, elles restent sur le disque et une cloche dans la barre les montre. [English version](README.md)

<p align="center"><img src="docs/cloche.png" width="502" alt="La liste, rangée par jour et par appli"><br><sub>Notifications inventées.</sub></p>

- `notifs --ecouter` est le programme en fond : Rust, 3,5 Mo, aucun réveil au repos. Il écoute D-Bus et écrit une ligne par notification, un fichier par mois, avec les images.
- `org.glime.cloche` est le widget Plasma : nombre de non lues, recherche, tri par jour et par appli. Un clic ouvre l'appli, un clic du milieu met « Ne pas déranger ».
- `notifs` dans un terminal montre les 30 dernières, `notifs 100` les 100 dernières, `notifs discord` celles qui contiennent un mot.

## Installer

**Télécharger :** [dernière version](https://github.com/glime32/cloche-notifs/releases/latest), déjà compilé pour Linux x86-64.

```sh
git clone https://github.com/glime32/cloche-notifs
cd cloche-notifs
sh installer-notifs.sh       # programme et service utilisateur, --retirer pour l'enlever
cp -r plasmoid/org.glime.cloche ~/.local/share/plasma/plasmoids/
```

Ajouter ensuite « Cloche » à la barre. Garder le widget de notifications de Plasma, même caché : c'est lui qui affiche les bulles. Il faut Rust et Plasma 6.

En plein écran, Plasma se tait. `sh installer-plein-ecran.sh web.example.com Alice` laisse passer les notifications de ce site dont le titre contient « Alice », et elles seules. « Ne pas déranger » et le partage d'écran restent muets. Un clic sur la bulle met la vidéo en pause, puis le navigateur ouvre le message. Pour que ce clic arrive, l'installeur ajoute une règle KWin : les bulles de Plasma ne prennent plus le focus. On ne peut donc plus écrire une réponse dans une bulle ni en copier le texte.

L'historique est du texte simple dans `~/.local/share/notifs/journal/`, sur le PC seulement. Une notification peut contenir un message privé : effacer le dossier pour tout oublier.
