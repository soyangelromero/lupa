<div align="center">

<img src="crates/app/assets/icon.svg" width="88" height="88" alt="Logo de Lupa" />

# Lupa

Busca tus archivos por nombre y por lo que tienen dentro, en Windows y Linux, sin subir nada a internet.

[English](./README.md) · **Español**

[![Última versión](https://img.shields.io/github/v/release/soyangelromero/lupa?style=flat-square)](https://github.com/soyangelromero/lupa/releases/latest)
[![CI](https://github.com/soyangelromero/lupa/actions/workflows/ci.yml/badge.svg)](https://github.com/soyangelromero/lupa/actions/workflows/ci.yml)
[![Licencia](https://img.shields.io/badge/licencia-MIT-blue?style=flat-square)](./LICENSE)

</div>

Pulsas un atajo, escribes y Lupa encuentra el archivo, aunque lo que recuerdes esté dentro de un documento, una foto o un PDF escaneado. Todo se lee y se guarda en tu equipo.

<p align="center">
  <img src="docs/busqueda-es.png" width="820" alt="Lupa buscando «factura luz», con la vista previa del archivo encontrado" />
  <br />
  <sub>Buscando «factura luz» entre documentos, notas e imágenes. Archivos de ejemplo.</sub>
</p>

## Instalación

### Windows

Descarga `lupa.exe` de la [última versión](https://github.com/soyangelromero/lupa/releases/latest) y ejecútalo. No hay instalador. <kbd>Alt</kbd> + <kbd>Espacio</kbd> muestra y oculta la ventana; puedes cambiarlo en Ajustes.

### Linux

Descarga `lupa-linux-x64.tar.gz` de la [última versión](https://github.com/soyangelromero/lupa/releases/latest):

```sh
tar xf lupa-linux-x64.tar.gz
./lupa-linux-x64/install.sh
```

Se instala en `~/.local`, sin `sudo`. Para quitarlo, `install.sh --uninstall`.

Para leer el texto de imágenes y escaneos hace falta Tesseract con tu idioma. En Arch y Omarchy:

```sh
sudo pacman -S tesseract tesseract-data-spa
```

En Wayland las aplicaciones no pueden registrar atajos globales, así que el atajo se pone en el escritorio y ejecuta `lupa toggle`. En Omarchy, añade esto a `~/.config/hypr/bindings.lua` con la combinación que quieras:

```lua
o.bind("SUPER + B", "Lupa", "~/.local/bin/lupa toggle")
```

En Omarchy, Lupa usa los colores de tu tema y cambia con él.

## Qué busca

| Archivos | Qué se lee |
| --- | --- |
| Texto, Markdown, HTML, código, CSV, JSON... | El contenido |
| Word (`.docx`), Excel, PowerPoint (`.pptx`), LibreOffice, RTF, EPUB | El contenido |
| PDF | El contenido; las páginas escaneadas pasan por el OCR |
| PNG, JPG, WebP, BMP, TIFF, GIF | El texto que reconoce el OCR |
| Todo lo demás | Nombre, carpeta, tamaño y fecha |

La primera vez pregunta en qué carpetas buscar; vienen marcadas Documentos, Escritorio, Descargas e Imágenes. Mientras está abierta recoge los cambios sobre la marcha. Se salta `node_modules`, `.git` y parecidos, y lo que ignore tu `.gitignore`. Todo eso se cambia en Ajustes.

Lee poco a poco, descansando tanto como trabaja, y deja las imágenes para cuando el equipo está tranquilo. En Linux, cerrar la ventana cierra Lupa y la próxima vez sigue por donde iba; para que siga leyendo con la ventana cerrada, activa «Seguir en segundo plano al cerrar» en Ajustes. En Windows viene activado, porque el atajo lo necesita.

## Afinar la búsqueda

No hace falta poner tildes, y si te equivocas en una letra Lupa busca lo más parecido. Además puedes escribir:

| Escribes | Encuentra |
| --- | --- |
| `"pago pendiente"` | la frase exacta |
| `-borrador` | lo que no contenga esa palabra |
| `ext:pdf,docx` | por extensión |
| `tipo:imagen` | por tipo: documento, hoja, presentacion, imagen, codigo... |
| `nombre:informe` | solo en el nombre |
| `en:Trabajo` | dentro de una carpeta |
| `fecha:2026-03` | modificado en marzo; también `hoy`, `ayer`, `semana` |
| `desde:2025 hasta:2026-06` | entre dos fechas |
| `tamaño:>10mb` | por tamaño |

## Teclas

| Tecla | Acción |
| --- | --- |
| <kbd>↑</kbd> <kbd>↓</kbd> | Moverse por los resultados |
| <kbd>Intro</kbd> | Abrir el archivo |
| <kbd>Ctrl</kbd> + <kbd>Intro</kbd> | Verlo en su carpeta |
| <kbd>Ctrl</kbd> + <kbd>Mayús</kbd> + <kbd>C</kbd> | Copiar la ruta |
| <kbd>Tab</kbd> | Cambiar de filtro |
| <kbd>Ctrl</kbd> + <kbd>,</kbd> | Ajustes |
| <kbd>F1</kbd> | Ayuda |
| <kbd>Esc</kbd> | Borrar la búsqueda; otra vez, cerrar la ventana |
| <kbd>Ctrl</kbd> + <kbd>Q</kbd> | Salir de Lupa |

## Desde la terminal

```sh
lupa search factura luz            # resultados con el trozo donde aparece
lupa search ext:pdf -0 | xargs -0 ls -l
lupa search contrato --json
lupa status                        # cuánto hay indexado y dónde se guarda
```

`lupa --help` enseña el resto.

## Limitaciones

- El OCR solo lee los idiomas que tengas instalados, en Windows o en Tesseract.
- De los formatos antiguos `.doc` y `.ppt` solo se busca el nombre.
- De un PDF escaneado se leen como máximo 100 páginas.
- Por defecto no se lee el contenido de documentos de más de 50 MB ni de imágenes de más de 25 MB. De cada archivo se indexa el primer millón de caracteres.

## Compilar

Solo hace falta [Rust](https://rustup.rs) 1.89 o posterior y un compilador de C (en Windows, las Visual Studio C++ Build Tools).

```sh
cargo test --workspace
cargo build --release          # queda en target/release
packaging/linux/install.sh     # en Linux, lo instala
```

`crates/core` es el motor: recorre carpetas, extrae texto e indexa con SQLite. `crates/app` es la ventana, hecha con [iced](https://iced.rs), y la línea de comandos. Con `LUPA_HOME=/una/carpeta` usa ahí sus ajustes y su índice, sin tocar los tuyos.

## Licencia

Copyright © 2026 Angel Romero ([@soyangelromero](https://github.com/soyangelromero)).

Lupa se distribuye bajo la [licencia MIT](./LICENSE): puedes usarla, modificarla, redistribuirla y venderla, también con fines comerciales, siempre que conserves el aviso de copyright.

La letra de la interfaz es [Inter](https://rsms.me/inter/), con licencia SIL Open Font. `lupa licenses` enseña los textos completos.
