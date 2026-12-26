#!/bin/sh
# Instala Lupa para el usuario actual, sin permisos de administrador.
#   ./install.sh              instala
#   ./install.sh --uninstall  quita el programa (no toca tus ajustes ni el índice)
set -eu

here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-"$HOME/.local"}
bin="$prefix/bin/lupa"
desktop="$prefix/share/applications/lupa.desktop"
icon="$prefix/share/icons/hicolor/scalable/apps/lupa.svg"

if [ "${1:-}" = "--uninstall" ]; then
    [ -x "$bin" ] && "$bin" quit 2>/dev/null || true
    rm -f "$bin" "$desktop" "$icon" "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/lupa.desktop"
    echo "Lupa desinstalada."
    exit 0
fi

# Desde el paquete descargado, o desde el código recién compilado.
root="$here/../.."
if [ -f "$here/lupa" ]; then
    program="$here/lupa"
    entry="$here/lupa.desktop"
    image="$here/lupa.svg"
elif [ -f "$root/target/release/lupa" ]; then
    program="$root/target/release/lupa"
    entry="$here/lupa.desktop"
    image="$root/crates/app/assets/icon.svg"
else
    echo "No encuentro el programa. Compílalo antes con: cargo build --release" >&2
    exit 1
fi

# La versión anterior tiene que cerrarse para que arranque la nueva.
[ -x "$bin" ] && "$bin" quit 2>/dev/null || true

install -Dm755 "$program" "$bin"
install -Dm644 "$image" "$icon"
# Con la ruta entera funciona aunque ~/.local/bin no esté en el PATH.
mkdir -p "$(dirname "$desktop")"
sed "s|^Exec=lupa|Exec=\"$bin\"|" "$entry" > "$desktop"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$(dirname "$desktop")" || true

echo "Instalado en $bin"
command -v tesseract >/dev/null || echo "Para leer imágenes y escaneos, instala tesseract y el paquete de tu idioma."
echo "Asigna un atajo de teclado a: $bin toggle"
