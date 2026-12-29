#!/bin/sh
# Installs Loadout for everyone on this computer:
#   sudo packaging/install.sh             install to /usr/local
#   sudo packaging/install.sh --remove    take it out again
# PREFIX and DESTDIR work the usual way.
set -eu
cd "$(dirname "$0")/.."
root="${DESTDIR:-}${PREFIX:-/usr/local}"

# mode, file, where it goes
files="
755 target/release/loadout bin/loadout
644 packaging/70-loadout.rules lib/udev/rules.d/70-loadout.rules
644 packaging/loadout.desktop share/applications/loadout.desktop
644 packaging/loadout.1 share/man/man1/loadout.1
644 packaging/completions/loadout.bash share/bash-completion/completions/loadout
644 packaging/completions/_loadout share/zsh/site-functions/_loadout
644 packaging/completions/loadout.fish share/fish/vendor_completions.d/loadout.fish
644 packaging/loadout.metainfo.xml share/metainfo/io.github.devcoral_xyz.loadout.metainfo.xml
644 media/icon/loadout.svg share/icons/hicolor/scalable/apps/loadout.svg
644 media/icon/loadout-48.png share/icons/hicolor/48x48/apps/loadout.png
644 media/icon/loadout-128.png share/icons/hicolor/128x128/apps/loadout.png
644 media/icon/loadout-256.png share/icons/hicolor/256x256/apps/loadout.png
644 LICENSE share/licenses/loadout/LICENSE
644 ui/fonts/OFL.txt share/licenses/loadout/OFL.txt
"

echo "$files" | while read -r mode from to; do
    [ -n "$mode" ] || continue
    if [ "${1:-}" = "--remove" ]; then
        rm -f "$root/$to"
    else
        install -Dm"$mode" "$from" "$root/$to"
    fi
done

if [ "${1:-}" = "--remove" ]; then
    rmdir "$root/share/licenses/loadout" 2>/dev/null || true
fi

# When building a package, its own script does this instead.
if [ -z "${DESTDIR:-}" ]; then
    sh packaging/scripts/postinst
fi
