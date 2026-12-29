#!/bin/sh
# En plein écran, KDE se tait. Ici, il laisse passer les notifications des noms choisis, et elles seules.
#   sh installer-plein-ecran.sh SITE NOM      par exemple : web.whatsapp.com Alice (à refaire pour chaque nom)
#   sh installer-plein-ecran.sh --retirer     tout redevient muet en plein écran
# Il faut aussi « notifs --ecouter » (installer-notifs.sh) et la cloche dans la barre.
set -e
noms="${XDG_CONFIG_HOME:-$HOME/.config}/notifs/plein-ecran"
appli="$HOME/.local/share/applications/helium-plein-ecran.desktop"
regle="kwriteconfig6 --file kwinrulesrc --group bulles-plein-ecran"
ordre() {
    o=$(kreadconfig6 --file kwinrulesrc --group General --key Order | tr ',' '\n' | grep -vx bulles-plein-ecran | paste -sd,) || true
    [ "$1" = retirer ] || o="${o:+$o,}bulles-plein-ecran"
    kwriteconfig6 --file kwinrulesrc --group General --key Order "$o"
    qdbus6 org.kde.KWin /KWin reconfigure
}

if [ "$1" = --retirer ]; then
    rm -f "$noms" "$appli"
    kwriteconfig6 --notify --file plasmanotifyrc --group Applications --group helium-plein-ecran --key ShowPopupsInDndMode --delete
    for c in Description layer layerrule types wmclass wmclassmatch acceptfocus acceptfocusrule; do $regle --key $c --delete; done
    ordre retirer
    echo "Retiré : plus aucune notification en plein écran."
    exit 0
fi
[ $# -ge 2 ] || { sed -n '2,5s/^# //p' "$0"; exit 2; }

site=$1; shift
mkdir -p "$(dirname "$noms")"
grep -qsxF "$site $*" "$noms" || echo "$site $*" >> "$noms"

# la même notification, au nom d'une appli que KDE laisse parler
icone=$(sed -n 's/^Icon=//p' "$HOME/.local/share/applications/helium.desktop" /usr/share/applications/helium.desktop 2>/dev/null | head -1)
cat > "$appli" <<FIN
[Desktop Entry]
Type=Application
Name=Helium
Icon=${icone:-helium}
Exec=helium-browser
NoDisplay=true
X-GNOME-UsesNotifications=true
FIN
kbuildsycoca6 2>/dev/null
kwriteconfig6 --notify --file plasmanotifyrc --group Applications --group helium-plein-ecran --key Seen true
kwriteconfig6 --notify --file plasmanotifyrc --group Applications --group helium-plein-ecran --key ShowPopupsInDndMode true

# sans cette règle, la bulle reste sous la fenêtre en plein écran
$regle --key Description "Bulles de notification par-dessus le plein écran"
$regle --key layer critical-notification
$regle --key layerrule 2
$regle --key types 8192
$regle --key wmclass plasmashell
$regle --key wmclassmatch 2
# au moindre appui, la bulle prend le focus : KDE croit le plein écran fini, la refait, et le clic se perd
$regle --key acceptfocus false
$regle --key acceptfocusrule 2
ordre ajouter
echo "En place."
