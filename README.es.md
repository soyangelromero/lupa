<div align="center">

<img src="src-tauri/icons/128x128.png" width="88" height="88" alt="Logo de Lupa" />

# Lupa

Busca tus archivos en Windows por nombre y por lo que tienen dentro, sin subir nada a internet.

[English](./README.md) · **Español**

[![Última versión](https://img.shields.io/github/v/release/soyangelromero/lupa?style=flat-square)](https://github.com/soyangelromero/lupa/releases/latest)
[![Compilación de Windows](https://github.com/soyangelromero/lupa/actions/workflows/release-windows.yml/badge.svg)](https://github.com/soyangelromero/lupa/actions/workflows/release-windows.yml)
[![Licencia](https://img.shields.io/badge/licencia-PolyForm_Noncommercial-blue?style=flat-square)](./LICENSE)

</div>

Lupa es un buscador de archivos de escritorio. Pulsas <kbd>Alt</kbd> + <kbd>Espacio</kbd>, escribes y encuentra el archivo, aunque lo que recuerdes esté dentro de un documento, una foto o un PDF escaneado. Para las imágenes y los escaneos usa el OCR que ya trae Windows, así que tus archivos no salen de tu PC.

<p align="center">
  <img src="docs/demo-es.gif" width="820" alt="Escribiendo invoice en Lupa y recorriendo los resultados" />
  <br />
  <sub>Buscando «invoice» en un PDF, un CSV, un Word, notas y una imagen. Archivos de ejemplo.</sub>
</p>

## Instalación

1. Descarga `lupa.exe` desde la [última versión publicada](https://github.com/soyangelromero/lupa/releases/latest).
2. Ejecútalo. No hay instalador. Necesita WebView2, que Windows 10 y 11 ya incluyen.
3. Pulsa <kbd>Alt</kbd> + <kbd>Espacio</kbd> para mostrar u ocultar la barra de búsqueda.

Si quieres comprobar la descarga, compara su hash con el de `SHA256SUMS.txt`, que está en la misma versión:

```powershell
Get-FileHash .\lupa.exe -Algorithm SHA256
```

## Qué busca

| Archivos | Qué se indexa |
| --- | --- |
| Texto, Markdown, JSON, código fuente y similares | El contenido |
| `.docx` | El contenido |
| PDF con texto seleccionable | El contenido |
| Imágenes y PDF escaneados | El texto que reconoce el OCR |
| Todo lo demás | Nombre, ruta, tamaño y fecha |

De entrada vigila tus carpetas de Documentos, Escritorio, Descargas e Imágenes, y recoge los cambios sobre la marcha. Se salta cosas como `node_modules`, `.git`, ejecutables, vídeo, audio y archivos comprimidos. Puedes cambiar las carpetas y las exclusiones en Ajustes.

Primero se indexan nombres y rutas, y después el texto de los documentos. El OCR va al final, en segundo plano y con menos prioridad, empezando por los archivos más recientes.

<p align="center">
  <img src="docs/screenshot-es.png" width="820" alt="Vista previa de una imagen con el texto reconocido por OCR" />
  <br />
  <sub>Una imagen encontrada por su texto, con el resultado del OCR al lado.</sub>
</p>

## Atajos

| Tecla | Acción |
| --- | --- |
| <kbd>Alt</kbd> + <kbd>Espacio</kbd> | Mostrar u ocultar Lupa (se puede cambiar) |
| <kbd>↑</kbd> / <kbd>↓</kbd> | Moverse por los resultados |
| <kbd>Enter</kbd> | Abrir el archivo |
| <kbd>Ctrl</kbd> + <kbd>Enter</kbd> | Verlo en el Explorador de archivos |
| <kbd>Esc</kbd> | Borrar la búsqueda u ocultar la ventana |
| <kbd>Ctrl</kbd> + <kbd>,</kbd> | Ajustes |

Añade `ext:pdf` (o cualquier otra extensión) a la búsqueda para filtrar por tipo de archivo.

La interfaz viene en inglés. Puedes pasarla a español con el botón `EN` / `ES` o desde Ajustes.

## Limitaciones

- Solo funciona en Windows.
- El OCR depende de los paquetes de idioma que tengas instalados en Windows.
- De los PDF escaneados se leen como máximo 30 páginas.
- Si un PDF ya tiene algo de texto seleccionable, no pasa por OCR, así que las páginas escaneadas que lleve mezcladas no aparecerán en las búsquedas.
- Por defecto no se lee el contenido de documentos de más de 20 MB ni el texto de imágenes de más de 25 MB. De los archivos muy largos solo se indexan los primeros 500 000 caracteres.

## Compilar desde el código

Necesitas Node.js 20 o superior, Rust estable y las Visual Studio C++ Build Tools.

```powershell
npm install

# desarrollo
npm run tauri dev

# versión final
npm run build
cd src-tauri
cargo build --release --features custom-protocol

# pruebas
cargo test
```

Está hecho con Rust, Tauri 2, React 19 y SQLite (FTS5).

## Licencia

Copyright © 2026 Angel Romero ([@soyangelromero](https://github.com/soyangelromero)).

Lupa se distribuye bajo la [PolyForm Noncommercial License 1.0.0](./LICENSE).

- El uso no comercial es gratis, incluido el uso personal, el estudio, la investigación, las pruebas, la modificación y la redistribución, siempre que conserves los avisos de [LICENSE](./LICENSE) y [NOTICE](./NOTICE).
- El uso comercial, ya sea dentro de una empresa con ánimo de lucro, en un producto de pago o como parte de un servicio comercial, requiere que te dé una licencia por escrito.

Para pedir una licencia comercial, escríbeme a [iangelromero@outlook.com](mailto:iangelromero@outlook.com).
