#!/bin/sh
set -e
cd "$(dirname "$0")"
unite="$HOME/.config/systemd/user/notifs-journal.service"

if [ "$1" = --retirer ]; then
    systemctl --user disable --now notifs-journal.service 2>/dev/null || true
    rm -f "$unite"
    systemctl --user daemon-reload
    echo "Journal arrêté. L'historique reste dans ~/.local/share/notifs/journal.jsonl"
    exit 0
fi

[ -x target/release/notifs ] || cargo build --release --locked
install -Dm755 target/release/notifs "$HOME/.local/bin/notifs"

mkdir -p "$(dirname "$unite")"
cat > "$unite" <<'UNITE'
[Unit]
Description=Journal des notifications (historique gardé sur le disque)
After=dbus.socket

[Service]
ExecStart=%h/.local/bin/notifs --ecouter
Restart=on-failure
RestartSec=5
Nice=10
IOSchedulingClass=idle

[Install]
WantedBy=default.target
UNITE

systemctl --user daemon-reload
systemctl --user enable --now notifs-journal.service
systemctl --user --no-pager status notifs-journal.service | head -4
echo "C'est en place. Tape « notifs » pour relire l'historique."
