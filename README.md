# cloche-notifs

Plasma forgets its notifications when you log out. This keeps them on disk, and a bell in the panel shows them. [Version française](README.fr.md)

<p align="center"><img src="docs/cloche.png" width="502" alt="The list, grouped by day and application"><br><sub>Made-up notifications.</sub></p>

- `notifs --ecouter` is the background program: Rust, 3.5 MB, no wake-up when idle. It listens to D-Bus and writes one line per notification, one file per month, with the images.
- `org.glime.cloche` is the Plasma widget: unread count, search, grouping by day and application. A click opens the application, a middle click turns on "Do not disturb".
- `notifs` in a terminal prints the last 30, `notifs 100` the last 100, `notifs discord` the ones that contain a word.

## Install

**Download:** [latest release](https://github.com/glime32/cloche-notifs/releases/latest), built for Linux x86-64.

```sh
git clone https://github.com/glime32/cloche-notifs
cd cloche-notifs
sh installer-notifs.sh       # program and user service, --retirer to remove
cp -r plasmoid/org.glime.cloche ~/.local/share/plasma/plasmoids/
```

Then add "Cloche" to the panel. Keep Plasma's own notification widget, even hidden: it is the one that displays the popups. You need Rust and Plasma 6. The interface is in French.

Plasma stays quiet while a window is full screen. `sh installer-plein-ecran.sh web.example.com Alice` lets through the notifications of that site whose title contains “Alice”, and only those. “Do not disturb” and screen sharing stay silent. Clicking the popup pauses the video, then the browser opens the message. For that click to land, the installer adds a KWin rule that stops Plasma popups from taking the focus; you can no longer type a reply in a popup or copy its text.

The history is plain text in `~/.local/share/notifs/journal/`, on your computer only. Notifications can hold private messages: delete the folder to forget them.
