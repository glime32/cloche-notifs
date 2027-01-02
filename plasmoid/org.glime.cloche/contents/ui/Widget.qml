/*
 * Cloche — historique complet des notifications, lu dans le journal de `notifs --ecouter`
 * (~/.local/share/notifs/journal/AAAA-MM.jsonl, un fichier par mois, liste dans « mois »).
 * Rien ne tourne au repos : le nombre de non lues vient du modèle de Plasma (signaux),
 * le journal n'est lu qu'à l'ouverture, un mois à la fois (XHR).
 * Clic : la liste. Clic du milieu : Ne pas déranger.
 */
pragma ComponentBehavior: Bound

import QtCore
import QtQuick
import QtQuick.Layouts
import QtQuick.Shapes
import Qt.labs.qmlmodels
import org.kde.plasma.plasmoid
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.components as PlasmaComponents3
import org.kde.plasma.extras as PlasmaExtras
import org.kde.plasma.plasma5support as P5Support
import org.kde.kirigami as Kirigami
import org.kde.notificationmanager as NotificationManager
import org.kde.taskmanager as TaskManager

Contenu {
    id: root

    // textes : couleur de texte du thème ; cloche, points et traits : couleur vive du thème
    readonly property color encre: Kirigami.Theme.textColor
    readonly property color vif: Kirigami.Theme.highlightColor
    readonly property color doux: Kirigami.Theme.disabledTextColor
    readonly property color efface: Kirigami.ColorUtils.linearInterpolation(Kirigami.Theme.backgroundColor, Kirigami.Theme.textColor, 0.5)
    readonly property string pointille: "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' width='4' height='1'><rect width='2' height='1' fill='"
        + vif.toString().replace("#", "%23") + "'/></svg>"
    readonly property color trait: Qt.alpha(vif, 0.3)

    readonly property string partage: StandardPaths.writableLocation(StandardPaths.GenericDataLocation).toString().replace(/^file:\/\//, "")
    readonly property string dossierJournal: partage + "/notifs/journal/"
    readonly property var dossiersApplis: [partage + "/applications/", "/usr/share/applications/",
        "/var/lib/flatpak/exports/share/applications/", partage + "/flatpak/exports/share/applications/"]

    property var moisListe: []
    property int moisCharges: 0
    property bool chargement: false
    property int generation: 0
    property var toutes: []
    property var icones: ({})
    property string filtre: ""
    property int limite: 400
    property var ouverts: ({})
    property bool plusAAfficher: false
    property bool journalAbsent: false
    property date vuAvant: new Date()
    property date maintenant: new Date()

    readonly property bool resteDesMois: moisCharges < moisListe.length
    readonly property string moisSuivant: resteDesMois ? nomMois(moisListe[moisListe.length - 1 - moisCharges]) : ""
    readonly property bool cacherFaibles: Plasmoid.configuration.cacherFaibles
    readonly property int nonLues: suivi.unreadNotificationsCount
    readonly property bool dnd: {
        const fin = reglages.notificationsInhibitedUntil;
        return (fin instanceof Date && !isNaN(fin) && fin > maintenant) || reglages.notificationsInhibitedByApplication;
    }

    // Plasma se tait seulement à cause d'une fenêtre en plein écran : `notifs` montre alors les noms choisis
    // (~/.config/notifs/plein-ecran). Jamais pendant « Ne pas déranger », un partage d'écran ou des écrans en miroir.
    readonly property bool pleinEcran: reglages.fullscreenFocused && reglages.inhibitNotificationsWhenFullscreen && !dnd
        && !(reglages.screensMirrored && reglages.inhibitNotificationsWhenScreensMirrored)
    onPleinEcranChanged: direPleinEcran()
    function direPleinEcran() {
        lanceur.connectSource("notifs --plein-ecran " + (pleinEcran ? "oui" : "non"));
    }

    readonly property bool tablette: Kirigami.Settings.tabletMode

    // Écart des icônes voisines (zone de notification) : serré, et large au doigt quand le PC est en tablette.
    function espacer() {
        const zone = Array.from(Plasmoid.containment.applets).find(a => a.pluginName === "org.kde.plasma.systemtray");
        if (zone) {
            zone.configuration.iconSpacing = tablette ? 2 : 1;
        }
        let p = root.parent;
        while (p && !(p instanceof GridLayout)) p = p.parent;
        if (p) rapprocher(p);
    }
    // La flèche de la zone de notification n'a aucun réglage : marge ôtée à son élément, pour 9 à 10 px après le
    // volume comme ailleurs. Si une version de Plasma le change, rien ne casse, l'écart de KDE revient.
    function rapprocher(item) {
        if (item.arrowAnimationDuration !== undefined) {
            item.Layout.leftMargin = tablette ? 0 : -3;
            fleche = item;
        } else for (let i = 0; i < item.children.length; i++) rapprocher(item.children[i]);
    }

    // With a tray card open (volume, network…), KDE's arrow only closes it: reopen on the hidden icons.
    property Item fleche: null
    TapHandler {
        id: clic
        parent: root.fleche ?? root
        enabled: root.fleche !== null
        property bool surUneCarte: false
        onPressedChanged: {
            if (!pressed) return;
            let zone = root.fleche;
            while (zone && zone.hiddenLayout === undefined) zone = zone.parent;
            surUneCarte = zone !== null && !zone.hiddenLayout.visible;
        }
        onTapped: rouvrir.start()
        // later than the tray's own 100 ms resync, which would close it again
        property Timer rouvrir: Timer {
            interval: 150
            onTriggered: if (clic.surUneCarte && root.fleche.wasExpanded) root.fleche.Accessible.pressAction()
        }
    }
    onTabletteChanged: espacer()
    Timer {
        interval: 3000
        running: true
        onTriggered: root.espacer()
    }

    signal remplirChamp(string texte)

    Plasmoid.status: PlasmaCore.Types.ActiveStatus
    Plasmoid.icon: "preferences-desktop-notification-bell"
    toolTipMainText: "Notifications"
    toolTipSubText: dnd ? "Ne pas déranger" : nonLues > 0 ? nonLues + (nonLues > 1 ? " non lues" : " non lue") : "Rien de nouveau"
    toolTipTextFormat: Text.PlainText

    Plasmoid.contextualActions: [
        PlasmaCore.Action {
            text: "Ne pas déranger"
            isSeparator: true
        },
        PlasmaCore.Action {
            text: "Pendant 1 heure"
            onTriggered: root.dndJusqua(new Date(Date.now() + 3600000))
        },
        PlasmaCore.Action {
            text: "Jusqu'à demain matin"
            onTriggered: root.dndJusqua(root.demainMatin())
        },
        PlasmaCore.Action {
            text: "Jusqu'à ce que je le coupe"
            onTriggered: root.dndJusqua(root.dansUnAn())
        },
        PlasmaCore.Action {
            text: "Couper Ne pas déranger"
            visible: root.dnd
            onTriggered: root.couperDnd()
        },
        PlasmaCore.Action {
            isSeparator: true
        },
        PlasmaCore.Action {
            text: "Cacher les notifications de faible priorité"
            icon.name: "view-hidden"
            checkable: true
            checked: Plasmoid.configuration.cacherFaibles
            onTriggered: Plasmoid.configuration.cacherFaibles = checked
        }
    ]

    NotificationManager.Settings {
        id: reglages
        live: true
        onSettingsChanged: root.maintenant = new Date()
    }

    readonly property var suivi: garder("suivi", modeleSuivi)
    Component {
        id: modeleSuivi
        NotificationManager.Notifications {
            showNotifications: true
            showJobs: false
            showExpired: true
            showDismissed: true
            groupMode: NotificationManager.Notifications.GroupDisabled
            urgencies: NotificationManager.Notifications.NormalUrgency | NotificationManager.Notifications.CriticalUrgency
        }
    }

    // A model created at click time only sees notifications that arrive after it: this one
    // lives as long as the applet, so it still holds the ones whose app can act on a click.
    readonly property var vues: garder("vues", modeleVues)
    Component {
        id: modeleVues
        NotificationManager.Notifications {
            showNotifications: true
            showJobs: false
            showExpired: true
            showDismissed: true
            groupMode: NotificationManager.Notifications.GroupDisabled
            urgencies: NotificationManager.Notifications.LowUrgency | NotificationManager.Notifications.NormalUrgency | NotificationManager.Notifications.CriticalUrgency
        }
    }

    Timer {
        readonly property var fin: reglages.notificationsInhibitedUntil
        running: fin instanceof Date && !isNaN(fin) && fin > root.maintenant
        interval: running ? Math.min(fin - root.maintenant + 1000, 86400000) : 1000
        onTriggered: root.maintenant = new Date()
    }

    TextEdit {
        id: pressePapier
        visible: false
    }

    function dansUnAn() {
        const d = new Date();
        d.setFullYear(d.getFullYear() + 1);
        return d;
    }

    function demainMatin() {
        const d = new Date();
        d.setHours(8, 0, 0, 0);
        if (d <= new Date()) {
            d.setDate(d.getDate() + 1);
        }
        return d;
    }

    function dndJusqua(d) {
        reglages.notificationsInhibitedUntil = d;
        reglages.save();
        maintenant = new Date();
    }

    function couperDnd() {
        reglages.notificationsInhibitedUntil = undefined;
        reglages.revokeApplicationInhibitions();
        reglages.save();
        maintenant = new Date();
    }

    function basculerDnd() {
        if (dnd) {
            couperDnd();
        } else {
            dndJusqua(dansUnAn());
        }
    }

    function sansBalises(s) {
        return String(s || "").replace(/<[^>]*>/g, "").replace(/\s*\n\s*/g, " ")
            .replace(/[\u200b\u200e\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g, "")
            .replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, "\"")
            .replace(/&#39;|&apos;/g, "'").replace(/&amp;/g, "&").trim();
    }

    function echapper(s) {
        return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
    }

    function simplifier(s) {
        return s.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();
    }

    function nomDuJour(d, aujourdhui) {
        const debut = x => new Date(x.getFullYear(), x.getMonth(), x.getDate());
        const ecart = Math.round((debut(aujourdhui) - debut(d)) / 86400000);
        if (ecart === 0) {
            return "Aujourd'hui";
        }
        if (ecart === 1) {
            return "Hier";
        }
        const f = d.getFullYear() === aujourdhui.getFullYear() ? "ddd d MMM" : "ddd d MMM yyyy";
        const t = d.toLocaleDateString(Qt.locale(), f);
        return t.charAt(0).toUpperCase() + t.slice(1);
    }

    function nomMois(m) {
        const [a, n] = m.split("-").map(Number);
        return new Date(a, n - 1, 1).toLocaleDateString(Qt.locale(), "MMMM yyyy");
    }

    function lireFichier(chemin, rappel) {
        const xhr = new XMLHttpRequest();
        xhr.onreadystatechange = () => {
            if (xhr.readyState === XMLHttpRequest.DONE) {
                rappel(xhr.responseText || "");
            }
        };
        xhr.open("GET", "file://" + chemin);
        xhr.send();
    }

    function charger() {
        const g = ++generation;
        chargement = true;
        lireFichier(dossierJournal + "mois", texte => {
            if (g !== generation) {
                return;
            }
            moisListe = texte.split("\n").map(s => s.trim()).filter(s => /^\d{4}-\d{2}$/.test(s)).sort();
            journalAbsent = moisListe.length === 0;
            moisCharges = 0;
            toutes = [];
            limite = 400;
            ouverts = {};
            lignes.clear();
            chargement = false;
            chargerMoisSuivant();
        });
    }

    function chargerMoisSuivant() {
        if (!resteDesMois || chargement) {
            return;
        }
        const g = generation;
        const mois = moisListe[moisListe.length - 1 - moisCharges];
        chargement = true;
        lireFichier(dossierJournal + mois + ".jsonl", texte => {
            if (g !== generation) {
                return;
            }
            toutes = toutes.concat(analyser(texte, mois));
            moisCharges++;
            chargement = false;
            remplir();
        });
    }

    function analyser(brut, mois) {
        const aujourdhui = new Date();
        const res = [];
        const l = brut.split("\n");
        for (let i = l.length - 1; i >= 0; i--) {
            if (!l[i]) {
                continue;
            }
            let e;
            try {
                e = JSON.parse(l[i]);
            } catch (err) {
                continue;
            }
            const t = e.t || 0;
            const d = new Date(t * 1000);
            const app = sansBalises(e.app || e.desktop || "");
            const titre = sansBalises(e.titre);
            const texte = sansBalises(e.texte);
            const desktop = String(e.desktop || "").replace(/\.desktop$/, "");
            const image = String(e.image || "");
            res.push({
                ref: mois + ":" + i,
                t: t,
                jour: nomDuJour(d, aujourdhui),
                heure: Qt.formatTime(d, "HH:mm"),
                app: app,
                titre: titre,
                texte: texte,
                desktop: desktop,
                origine: String(e.origine || ""),
                icone: String(e.icone || ""),
                image: image.startsWith("/") ? "file://" + image : image.startsWith("file://") ? image : "",
                faible: e.urgence === 0,
                cle: app + "\u0001" + titre + "\u0001" + texte,
                tas: simplifier([app, titre, texte, desktop].join(" "))
            });
            if (desktop && icones[desktop] === undefined) {
                chercherIcone(desktop, 0);
            }
        }
        return res;
    }

    function chercherIcone(desktop, n) {
        if (n === 0) {
            icones[desktop] = "";
        }
        if (n >= dossiersApplis.length) {
            return;
        }
        lireFichier(dossiersApplis[n] + desktop + ".desktop", texte => {
            const m = texte.match(/^Icon=(.+)$/m);
            if (m) {
                const i = m[1].trim();
                icones[desktop] = i.startsWith("/") ? "file://" + i : i;
                Qt.callLater(remplir);
            } else {
                chercherIcone(desktop, n + 1);
            }
        });
    }

    function iconeDe(e) {
        if (e.desktop && icones[e.desktop]) {
            return icones[e.desktop];
        }
        if (e.icone.startsWith("/")) {
            return "file://" + e.icone;
        }
        return e.icone || e.desktop;
    }

    function remplir() {
        const brut = filtre.trim();
        const appli = brut.startsWith("appli:") ? brut.slice(6).trim().toLowerCase() : "";
        const mots = appli ? [] : simplifier(brut).split(/\s+/).filter(m => m.length > 0);
        const vu = vuAvant.getTime();
        const res = [];
        let dernier = null;
        let reste = false;
        for (const e of toutes) {
            if (cacherFaibles && e.faible) {
                continue;
            }
            if (appli && e.app.toLowerCase() !== appli) {
                continue;
            }
            if (mots.length > 0 && !mots.every(m => e.tas.includes(m))) {
                continue;
            }
            if (dernier && dernier.cle === e.cle && dernier.jour === e.jour) {
                dernier.fois++;
                continue;
            }
            if (res.length >= limite) {
                reste = true;
                break;
            }
            dernier = {
                ref: e.ref, cle: e.cle, jour: e.jour, heure: e.heure, t: e.t, app: e.app, titre: e.titre,
                texte: e.texte, desktop: e.desktop, origine: e.origine, faible: e.faible, source: iconeDe(e), image: e.image,
                neuf: e.t * 1000 > vu, fois: 1
            };
            res.push(dernier);
        }
        plusAAfficher = reste;
        appliquer(grouper(res));
    }

    function grouper(res) {
        const sortie = [];
        const avec = (r, ajout) => Object.assign({}, r, { groupe: "", cache: 0, ouvert: false }, ajout);
        let i = 0;
        while (i < res.length) {
            let j = i + 1;
            while (j < res.length && res[j].app === res[i].app && res[j].jour === res[i].jour) {
                j++;
            }
            const suite = res.slice(i, j);
            const cle = suite[0].ref;
            if (suite.length < 2) {
                sortie.push(avec(suite[0], { type: "seule", ref: "s:" + cle }));
            } else {
                const ouvert = !!ouverts[cle];
                sortie.push(avec(suite[0], {
                    type: "entete", ref: "g:" + cle, groupe: cle, titre: "", texte: "", image: "",
                    faible: false, fois: 1, neuf: suite.some(r => r.neuf)
                }));
                for (const r of (ouvert ? suite : suite.slice(0, 3))) {
                    sortie.push(avec(r, { type: "membre", ref: "m:" + r.ref, groupe: cle }));
                }
                if (suite.length > 3) {
                    sortie.push(avec(suite[0], {
                        type: "plus", ref: "p:" + cle, groupe: cle, titre: "", texte: "", image: "",
                        faible: false, fois: 1, neuf: false, cache: suite.length - 3, ouvert: ouvert
                    }));
                }
            }
            i = j;
        }
        return sortie;
    }

    function basculerGroupe(cle) {
        ouverts[cle] = !ouverts[cle];
        remplir();
    }

    function appliquer(res) {
        let i = 0;
        while (i < lignes.count && i < res.length && lignes.get(i).ref === res[i].ref) {
            const l = lignes.get(i);
            for (const champ of ["fois", "source", "cache", "ouvert"]) {
                if (l[champ] !== res[i][champ]) {
                    lignes.setProperty(i, champ, res[i][champ]);
                }
            }
            i++;
        }
        if (i < lignes.count) {
            lignes.remove(i, lignes.count - i);
        }
        if (i < res.length) {
            lignes.append(res.slice(i));
        }
    }

    function copier(titre, texte) {
        pressePapier.text = [titre, texte].filter(s => s.length > 0).join("\n");
        pressePapier.selectAll();
        pressePapier.copy();
    }

    function notifVivante(titre, t) {
        const N = NotificationManager.Notifications;
        for (let i = 0; i < vues.rowCount(); i++) {
            const idx = vues.index(i, 0);
            if (!vues.data(idx, N.HasDefaultActionRole) || sansBalises(vues.data(idx, N.SummaryRole)) !== titre) {
                continue;
            }
            const maj = vues.data(idx, N.UpdatedRole);
            const quand = maj instanceof Date && !isNaN(maj) ? maj : vues.data(idx, N.CreatedRole);
            if (quand instanceof Date && Math.abs(quand.getTime() - t * 1000) <= 15000) {
                return idx;
            }
        }
        return null;
    }

    function ouvrir(desktop, app, titre, t, origine) {
        if (!desktop && !app) {
            return;
        }
        const vivante = titre ? notifVivante(titre, t) : null;
        if (vivante) {
            vues.invokeDefaultAction(vivante, NotificationManager.Notifications.None);
        } else if (desktop === "helium" && /^[A-Za-z0-9.-]+(:[0-9]+)?$/.test(origine || "")) {
            // Helium forgot the notification: the Nouvel onglet extension catches this address
            // and switches to the tab already open on that site
            lanceur.connectSource("helium-browser https://cloche.invalid/" + origine);
        }
        root.expanded = false;
        // Claude windows skip the taskbar, so TasksModel can't see them: notifs asks KWin
        if (app === "Claude Code") {
            if (titre) {
                lanceur.connectSource("notifs --fenetre '" + titre.replace(/'/g, "'\\''") + "'");
            }
            return;
        }
        attente.modele = modeleFenetres.createObject(root);
        attente.desktop = desktop;
        attente.app = app;
        attente.start();
    }

    onFiltreChanged: {
        limite = 400;
        remplir();
    }
    onCacherFaiblesChanged: remplir()

    onExpandedChanged: {
        if (expanded) {
            const vu = Plasmoid.configuration.dernierVu;
            const n = new Date();
            vuAvant = vu ? new Date(vu) : n;
            suivi.lastRead = n;
            Plasmoid.configuration.dernierVu = n.toISOString();
            charger();
        }
    }

    Component.onCompleted: {
        direPleinEcran();
        const vu = Plasmoid.configuration.dernierVu;
        if (vu) {
            suivi.lastRead = new Date(vu);
        } else {
            const n = new Date();
            suivi.lastRead = n;
            Plasmoid.configuration.dernierVu = n.toISOString();
        }
    }

    ListModel {
        id: lignes
    }

    Component {
        id: modeleFenetres
        TaskManager.TasksModel {
            groupMode: TaskManager.TasksModel.GroupDisabled
            filterByVirtualDesktop: false
            filterByScreen: false
            filterByActivity: false
            filterMinimized: false
        }
    }

    Timer {
        id: attente
        interval: 150
        property var modele: null
        property string desktop: ""
        property string app: ""
        onTriggered: {
            const m = modele;
            modele = null;
            if (!m) {
                return;
            }
            const cible = desktop.toLowerCase();
            const nom = app.toLowerCase();
            let trouve = -1;
            for (let i = 0; i < m.rowCount() && trouve < 0; i++) {
                const idx = m.index(i, 0);
                const id = String(m.data(idx, TaskManager.AbstractTasksModel.AppId) || "").toLowerCase();
                const appli = String(m.data(idx, TaskManager.AbstractTasksModel.AppName) || "").toLowerCase();
                if (cible ? (id === cible || id.endsWith("." + cible) || cible.endsWith("." + id)) : appli === nom) {
                    trouve = i;
                }
            }
            if (trouve >= 0) {
                m.requestActivate(m.index(trouve, 0));
            } else if (/^[A-Za-z0-9._-]+$/.test(desktop)) {
                lanceur.connectSource("kstart --application " + desktop);
            }
            m.destroy();
        }
    }

    P5Support.DataSource {
        id: lanceur
        engine: "executable"
        onNewData: source => disconnectSource(source)
    }

    compactRepresentation: MouseArea {
        id: bouton

        property bool etaitOuvert: false

        readonly property int cote: height >= 32 && root.tablette ? Kirigami.Units.iconSizes.medium : Kirigami.Units.iconSizes.smallMedium
        // assez large pour le doigt en mode tablette
        Layout.minimumWidth: Math.max(root.tablette ? 34 : 0, dessin.x + (nombre.visible ? nombre.x + nombre.width : cote))
        Layout.preferredWidth: Layout.minimumWidth
        Layout.maximumWidth: Layout.minimumWidth
        acceptedButtons: Qt.LeftButton | Qt.MiddleButton
        hoverEnabled: true

        onPressed: etaitOuvert = root.expanded
        onClicked: mouse => {
            if (mouse.button === Qt.MiddleButton) {
                root.basculerDnd();
            } else {
                root.expanded = !etaitOuvert;
            }
        }

        Item {
            id: dessin
            width: bouton.cote
            height: width
            // la zone de notification laisse déjà un vide à sa droite
            x: root.tablette ? 0 : -Kirigami.Units.smallSpacing
            y: Math.round((bouton.height - height) / 2)

            Shape {
                width: 24
                height: 24
                scale: dessin.width / 24
                transformOrigin: Item.TopLeft
                preferredRendererType: Shape.CurveRenderer
                ShapePath {
                    strokeColor: root.vif
                    strokeWidth: 1.5
                    fillColor: "transparent"
                    capStyle: ShapePath.RoundCap
                    joinStyle: ShapePath.RoundJoin
                    PathSvg {
                        path: "M10 5a2 2 0 1 1 4 0a7 7 0 0 1 4 6v3a4 4 0 0 0 2 3h-16a4 4 0 0 0 2 -3v-3a7 7 0 0 1 4 -6 M9 17v1a3 3 0 0 0 6 0v-1"
                            + (root.dnd ? " M3 3l18 18" : "")
                    }
                }
            }

            // le nombre, à la taille des autres chiffres de la barre ; son fond découpe la cloche
            Rectangle {
                id: nombre
                visible: root.nonLues > 0
                x: Math.round(dessin.width * 0.6)
                y: -Math.round(dessin.height * 0.09)
                width: chiffre.implicitWidth + 3
                height: Math.round(chiffre.font.pixelSize * 1.05)
                radius: 3
                color: Kirigami.Theme.backgroundColor

                Text {
                    id: chiffre
                    x: 2
                    anchors.verticalCenter: parent.verticalCenter
                    text: root.nonLues > 99 ? "99+" : root.nonLues
                    color: root.encre
                    font.family: Kirigami.Theme.defaultFont.family
                    font.weight: Font.Bold
                    font.features: ({ "tnum": 1 })
                    font.pixelSize: Math.round(dessin.width * 0.64)
                }
            }
        }
    }

    fullRepresentation: PlasmaExtras.Representation {
        Layout.preferredWidth: Kirigami.Units.gridUnit * 20
        Layout.preferredHeight: Kirigami.Units.gridUnit * 26
        Layout.minimumWidth: Kirigami.Units.gridUnit * 14
        Layout.minimumHeight: Kirigami.Units.gridUnit * 12
        collapseMarginsHint: true

        header: PlasmaExtras.PlasmoidHeading {
            RowLayout {
                anchors.fill: parent

                PlasmaExtras.SearchField {
                    id: champ
                    Layout.fillWidth: true
                    placeholderText: "Chercher…"
                    onTextChanged: root.filtre = text

                    Connections {
                        target: root
                        function onExpandedChanged() {
                            if (root.expanded) {
                                champ.text = "";
                                champ.forceActiveFocus();
                            }
                        }
                        function onRemplirChamp(texte) {
                            champ.text = texte;
                        }
                    }
                }

                PlasmaComponents3.ToolButton {
                    icon.name: root.cacherFaibles ? "view-hidden" : "view-visible"
                    checkable: true
                    checked: root.cacherFaibles
                    onToggled: Plasmoid.configuration.cacherFaibles = checked
                    display: PlasmaComponents3.AbstractButton.IconOnly
                    text: "Cacher les notifications de faible priorité"
                    PlasmaComponents3.ToolTip.text: text
                    PlasmaComponents3.ToolTip.visible: hovered
                    PlasmaComponents3.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }
        }

        contentItem: Item {
            PlasmaComponents3.Menu {
                id: menuLigne

                property string desktop: ""
                property string origine: ""
                property string app: ""
                property string titre: ""
                property string texte: ""
                property real t: 0

                PlasmaComponents3.MenuItem {
                    text: "Copier le texte"
                    onTriggered: root.copier(menuLigne.titre, menuLigne.texte)
                }
                PlasmaComponents3.MenuItem {
                    text: "Ouvrir l'appli"
                    enabled: menuLigne.desktop.length > 0 || menuLigne.app.length > 0
                    onTriggered: root.ouvrir(menuLigne.desktop, menuLigne.app, menuLigne.titre, menuLigne.t, menuLigne.origine)
                }
                PlasmaComponents3.MenuItem {
                    text: "Ne montrer que cette appli"
                    onTriggered: root.remplirChamp("appli:" + menuLigne.app)
                }
            }

            PlasmaComponents3.ScrollView {
                anchors.fill: parent
                anchors.margins: Kirigami.Units.smallSpacing

                ListView {
                    id: vue
                    model: lignes
                    clip: true
                    reuseItems: true
                    section.property: "jour"
                    section.criteria: ViewSection.FullString
                    section.delegate: Text {
                        required property string section
                        width: vue.width
                        text: section
                        color: root.encre
                        font.bold: true
                        font.pointSize: Kirigami.Theme.smallFont.pointSize
                        topPadding: Kirigami.Units.smallSpacing * 2
                        bottomPadding: 3
                        leftPadding: 2
                    }

                    onAtYEndChanged: {
                        if (atYEnd && root.plusAAfficher) {
                            root.limite += 400;
                            root.remplir();
                        }
                    }

                    footer: Item {
                        readonly property bool montre: !root.plusAAfficher && root.resteDesMois && !root.chargement
                        width: vue.width
                        height: montre ? plus.implicitHeight + Kirigami.Units.smallSpacing * 4 : 0

                        PlasmaComponents3.Button {
                            id: plus
                            anchors.centerIn: parent
                            visible: parent.montre
                            text: "Plus (" + root.moisSuivant + ")"
                            onClicked: root.chargerMoisSuivant()
                        }
                    }

                    delegate: DelegateChooser {
                        role: "type"

                        DelegateChoice {
                            roleValue: "seule"
                            delegate: MouseArea {
                                id: ligne

                                required property int index
                                required property string ref
                                required property string app
                                required property string titre
                                required property string texte
                                required property string heure
                                required property string desktop
                                required property string origine
                                required property string source
                                required property string image
                                required property bool faible
                                required property bool neuf
                                required property int fois
                                required property real t

                                readonly property real taille: faible ? Kirigami.Theme.smallFont.pointSize * 0.9 : Kirigami.Theme.defaultFont.pointSize

                                width: vue.width
                                height: contenu.implicitHeight + (faible ? 4 : 10)
                                hoverEnabled: true
                                acceptedButtons: Qt.LeftButton | Qt.RightButton
                                cursorShape: desktop || app ? Qt.PointingHandCursor : Qt.ArrowCursor
                                onClicked: mouse => {
                                    if (mouse.button === Qt.RightButton) {
                                        menuLigne.desktop = ligne.desktop;
                                        menuLigne.origine = ligne.origine;
                                        menuLigne.app = ligne.app;
                                        menuLigne.titre = ligne.titre;
                                        menuLigne.texte = ligne.texte;
                                        menuLigne.t = ligne.t;
                                        menuLigne.popup(ligne, mouse.x, mouse.y);
                                    } else {
                                        root.ouvrir(ligne.desktop, ligne.app, ligne.titre, ligne.t, ligne.origine);
                                    }
                                }

                                Rectangle {
                                    anchors.fill: parent
                                    radius: 6
                                    color: root.trait
                                    visible: ligne.containsMouse
                                }

                                Rectangle {
                                    anchors.top: parent.top
                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    height: 1
                                    color: root.trait
                                    visible: ligne.ListView.previousSection === ligne.ListView.section && ligne.index > 0
                                }

                                Rectangle {
                                    visible: ligne.neuf
                                    x: 1
                                    y: ligne.faible ? 5.5 : 12
                                    width: 5
                                    height: 5
                                    radius: 2.5
                                    color: root.vif
                                }

                                RowLayout {
                                    id: contenu
                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.top: parent.top
                                    anchors.margins: ligne.faible ? 2 : 5
                                    anchors.leftMargin: 9
                                    spacing: ligne.faible ? 6 : 8
                                    opacity: ligne.faible ? 0.55 : 1

                                    Kirigami.Icon {
                                        Layout.alignment: Qt.AlignTop
                                        Layout.topMargin: ligne.faible ? 1 : 2
                                        Layout.preferredWidth: ligne.faible ? 10 : 16
                                        Layout.preferredHeight: Layout.preferredWidth
                                        source: ligne.source || "notifications"
                                        fallback: "notifications"
                                    }

                                    ColumnLayout {
                                        Layout.fillWidth: true
                                        spacing: 0

                                        Text {
                                            id: entete
                                            Layout.fillWidth: true
                                            textFormat: Text.StyledText
                                            wrapMode: Text.Wrap
                                            maximumLineCount: ligne.faible ? 1 : 2
                                            elide: Text.ElideRight
                                            color: root.encre
                                            font.pointSize: ligne.taille
                                            text: '<font color="' + root.encre + '"><b>' + root.echapper(ligne.app) + '</b></font> '
                                                + root.echapper(ligne.titre)
                                                + (ligne.fois > 1 ? ' <font color="' + root.encre + '"><b>×' + ligne.fois + '</b></font>' : '')
                                                + (ligne.faible && ligne.texte ? ' <font color="' + root.doux + '">· ' + root.echapper(ligne.texte) + '</font>' : '')
                                                + ' <font color="' + root.efface + '"><small>' + ligne.heure + '</small></font>'

                                            TextMetrics {
                                                id: mesure
                                                font.family: entete.font.family
                                                font.pointSize: entete.font.pointSize
                                                font.bold: true
                                                text: ligne.app
                                            }

                                            Image {
                                                x: 0
                                                y: entete.baselineOffset + 2
                                                width: Math.min(mesure.advanceWidth, entete.width)
                                                height: 1
                                                source: root.pointille
                                                sourceSize: Qt.size(4, 1)
                                                fillMode: Image.TileHorizontally
                                            }

                                            MouseArea {
                                                x: 0
                                                y: 0
                                                width: Math.min(mesure.advanceWidth, entete.width)
                                                height: entete.baselineOffset + 4
                                                cursorShape: Qt.PointingHandCursor
                                                onClicked: root.remplirChamp("appli:" + ligne.app)
                                            }
                                        }

                                        Text {
                                            Layout.fillWidth: true
                                            visible: !ligne.faible && ligne.texte.length > 0
                                            textFormat: Text.PlainText
                                            wrapMode: Text.Wrap
                                            maximumLineCount: 3
                                            elide: Text.ElideRight
                                            color: root.doux
                                            font.pointSize: ligne.taille
                                            text: ligne.texte
                                        }
                                    }

                                    Kirigami.ShadowedImage {
                                        Layout.alignment: Qt.AlignTop
                                        Layout.preferredWidth: 36
                                        Layout.preferredHeight: 36
                                        visible: !ligne.faible && ligne.image.length > 0 && status !== Image.Error
                                        source: ligne.faible ? "" : ligne.image
                                        sourceSize: Qt.size(72, 72)
                                        fillMode: Image.PreserveAspectCrop
                                        asynchronous: true
                                        radius: 6
                                        color: "transparent"
                                    }
                                }
                            }
                        }

                        DelegateChoice {
                            roleValue: "entete"
                            delegate: MouseArea {
                                id: teteGroupe

                                required property int index
                                required property string app
                                required property string heure
                                required property string desktop
                                required property string origine
                                required property string source
                                required property bool neuf
                                required property real t

                                width: vue.width
                                height: rangee.implicitHeight + 8
                                hoverEnabled: true
                                acceptedButtons: Qt.LeftButton | Qt.RightButton
                                cursorShape: Qt.PointingHandCursor
                                onClicked: mouse => {
                                    if (mouse.button === Qt.RightButton) {
                                        menuLigne.desktop = teteGroupe.desktop;
                                        menuLigne.origine = teteGroupe.origine;
                                        menuLigne.app = teteGroupe.app;
                                        menuLigne.titre = "";
                                        menuLigne.texte = "";
                                        menuLigne.t = teteGroupe.t;
                                        menuLigne.popup(teteGroupe, mouse.x, mouse.y);
                                    } else {
                                        root.ouvrir(teteGroupe.desktop, teteGroupe.app, "", teteGroupe.t, teteGroupe.origine);
                                    }
                                }

                                Rectangle {
                                    anchors.fill: parent
                                    radius: 6
                                    color: root.trait
                                    visible: teteGroupe.containsMouse
                                }

                                Rectangle {
                                    anchors.top: parent.top
                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    height: 1
                                    color: root.trait
                                    visible: teteGroupe.ListView.previousSection === teteGroupe.ListView.section && teteGroupe.index > 0
                                }

                                Rectangle {
                                    x: 0
                                    y: 6
                                    width: 2
                                    height: parent.height - 6
                                    color: root.trait
                                }

                                Rectangle {
                                    visible: teteGroupe.neuf
                                    x: 4
                                    y: 12
                                    width: 5
                                    height: 5
                                    radius: 2.5
                                    color: root.vif
                                }

                                RowLayout {
                                    id: rangee
                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.top: parent.top
                                    anchors.leftMargin: 11
                                    anchors.rightMargin: 5
                                    anchors.topMargin: 6
                                    spacing: 8

                                    Kirigami.Icon {
                                        Layout.preferredWidth: 16
                                        Layout.preferredHeight: 16
                                        source: teteGroupe.source || "notifications"
                                        fallback: "notifications"
                                    }

                                    Text {
                                        id: nomAppli
                                        text: teteGroupe.app
                                        color: root.encre
                                        font.bold: true
                                        font.pointSize: Kirigami.Theme.defaultFont.pointSize

                                        Image {
                                            x: 0
                                            y: nomAppli.baselineOffset + 2
                                            width: nomAppli.width
                                            height: 1
                                            source: root.pointille
                                            sourceSize: Qt.size(4, 1)
                                            fillMode: Image.TileHorizontally
                                        }

                                        MouseArea {
                                            anchors.fill: parent
                                            cursorShape: Qt.PointingHandCursor
                                            onClicked: root.remplirChamp("appli:" + teteGroupe.app)
                                        }
                                    }

                                    Text {
                                        Layout.fillWidth: true
                                        text: teteGroupe.heure
                                        color: root.efface
                                        font.pointSize: Kirigami.Theme.smallFont.pointSize
                                    }
                                }
                            }
                        }

                        DelegateChoice {
                            roleValue: "membre"
                            delegate: MouseArea {
                                id: membre

                                required property string app
                                required property string titre
                                required property string texte
                                required property string heure
                                required property string desktop
                                required property string origine
                                required property string image
                                required property bool faible
                                required property bool neuf
                                required property int fois
                                required property real t

                                width: vue.width
                                height: corps.implicitHeight + (faible ? 2 : 6)
                                hoverEnabled: true
                                acceptedButtons: Qt.LeftButton | Qt.RightButton
                                cursorShape: Qt.PointingHandCursor
                                onClicked: mouse => {
                                    if (mouse.button === Qt.RightButton) {
                                        menuLigne.desktop = membre.desktop;
                                        menuLigne.origine = membre.origine;
                                        menuLigne.app = membre.app;
                                        menuLigne.titre = membre.titre;
                                        menuLigne.texte = membre.texte;
                                        menuLigne.t = membre.t;
                                        menuLigne.popup(membre, mouse.x, mouse.y);
                                    } else {
                                        root.ouvrir(membre.desktop, membre.app, membre.titre, membre.t, membre.origine);
                                    }
                                }

                                Rectangle {
                                    anchors.fill: parent
                                    anchors.leftMargin: 4
                                    radius: 6
                                    color: root.trait
                                    visible: membre.containsMouse
                                }

                                Rectangle {
                                    x: 0
                                    width: 2
                                    height: parent.height
                                    color: root.trait
                                }

                                Rectangle {
                                    visible: membre.neuf
                                    x: 26
                                    y: membre.faible ? 4.5 : 9
                                    width: 5
                                    height: 5
                                    radius: 2.5
                                    color: root.vif
                                }

                                RowLayout {
                                    id: corps
                                    anchors.left: parent.left
                                    anchors.right: parent.right
                                    anchors.top: parent.top
                                    anchors.leftMargin: 35
                                    anchors.rightMargin: 5
                                    anchors.topMargin: membre.faible ? 1 : 3
                                    spacing: 8
                                    opacity: membre.faible ? 0.55 : 1

                                    ColumnLayout {
                                        Layout.fillWidth: true
                                        spacing: 0

                                        Text {
                                            Layout.fillWidth: true
                                            textFormat: Text.StyledText
                                            wrapMode: Text.Wrap
                                            maximumLineCount: membre.faible ? 1 : 2
                                            elide: Text.ElideRight
                                            color: root.encre
                                            font.pointSize: membre.faible ? Kirigami.Theme.smallFont.pointSize * 0.9 : Kirigami.Theme.defaultFont.pointSize
                                            text: root.echapper(membre.titre)
                                                + (membre.fois > 1 ? ' <font color="' + root.encre + '"><b>×' + membre.fois + '</b></font>' : '')
                                                + (membre.faible && membre.texte ? ' <font color="' + root.doux + '">· ' + root.echapper(membre.texte) + '</font>' : '')
                                                + ' <font color="' + root.efface + '"><small>' + membre.heure + '</small></font>'
                                        }

                                        Text {
                                            Layout.fillWidth: true
                                            visible: !membre.faible && membre.texte.length > 0
                                            textFormat: Text.PlainText
                                            wrapMode: Text.Wrap
                                            maximumLineCount: 3
                                            elide: Text.ElideRight
                                            color: root.doux
                                            font.pointSize: Kirigami.Theme.defaultFont.pointSize
                                            text: membre.texte
                                        }
                                    }

                                    Kirigami.ShadowedImage {
                                        Layout.alignment: Qt.AlignTop
                                        Layout.preferredWidth: 36
                                        Layout.preferredHeight: 36
                                        visible: !membre.faible && membre.image.length > 0 && status !== Image.Error
                                        source: membre.faible ? "" : membre.image
                                        sourceSize: Qt.size(72, 72)
                                        fillMode: Image.PreserveAspectCrop
                                        asynchronous: true
                                        radius: 6
                                        color: "transparent"
                                    }
                                }
                            }
                        }

                        DelegateChoice {
                            roleValue: "plus"
                            delegate: MouseArea {
                                id: depli

                                required property string groupe
                                required property int cache
                                required property bool ouvert

                                width: vue.width
                                height: libelle.implicitHeight + 8
                                cursorShape: Qt.PointingHandCursor
                                onClicked: root.basculerGroupe(depli.groupe)

                                Rectangle {
                                    x: 0
                                    width: 2
                                    height: parent.height - 4
                                    color: root.trait
                                }

                                Text {
                                    id: libelle
                                    x: 35
                                    y: 2
                                    text: depli.ouvert ? "▴ replier" : "▾ " + depli.cache + " de plus"
                                    color: root.encre
                                    font.pointSize: Kirigami.Theme.smallFont.pointSize
                                }
                            }
                        }
                    }
                }
            }

            PlasmaExtras.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 4
                visible: lignes.count === 0 && !root.chargement
                iconName: Qt.resolvedUrl("../icons/cloche.svg").toString()
                text: root.journalAbsent ? "Le journal ne tourne pas encore" : root.filtre ? (root.resteDesMois ? "Rien ce mois-ci" : "Rien ne correspond") : "Aucune notification"
                explanation: root.journalAbsent ? "Lance installer-notifs.sh pour garder tout l'historique." : ""
            }
        }
    }
}
