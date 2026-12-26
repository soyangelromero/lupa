<div align="center">

<img src="crates/app/assets/icon.svg" width="88" height="88" alt="Lupa logo" />

# Lupa

Search your files by name and by what's inside them, on Windows and Linux, without uploading anything.

**English** · [Español](./README.es.md)

[![Latest release](https://img.shields.io/github/v/release/soyangelromero/lupa?style=flat-square)](https://github.com/soyangelromero/lupa/releases/latest)
[![CI](https://github.com/soyangelromero/lupa/actions/workflows/ci.yml/badge.svg)](https://github.com/soyangelromero/lupa/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-PolyForm_Noncommercial-blue?style=flat-square)](./LICENSE)

</div>

Press a shortcut, type, and Lupa finds the file, even if the words you remember are inside a document, a photo or a scanned PDF. Everything is read and stored on your computer.

<p align="center">
  <img src="docs/search-en.png" width="820" alt="Lupa searching for “power invoice”, with a preview of the file it found" />
  <br />
  <sub>Searching for “power invoice” across documents, notes and images. Sample files.</sub>
</p>

## Install

### Windows

Download `lupa.exe` from the [latest release](https://github.com/soyangelromero/lupa/releases/latest) and run it. There's no installer. <kbd>Alt</kbd> + <kbd>Space</kbd> shows and hides the window; you can change it in Settings.

### Linux

Download `lupa-linux-x64.tar.gz` from the [latest release](https://github.com/soyangelromero/lupa/releases/latest):

```sh
tar xf lupa-linux-x64.tar.gz
./lupa-linux-x64/install.sh
```

It installs into `~/.local`, without `sudo`. To remove it, run `install.sh --uninstall`.

Reading text in images and scans needs Tesseract with your language. On Arch and Omarchy:

```sh
sudo pacman -S tesseract tesseract-data-eng
```

On Wayland, applications can't register global shortcuts, so you set the shortcut in your desktop and have it run `lupa toggle`. On Omarchy, add this to `~/.config/hypr/bindings.lua` with the keys you like:

```lua
o.bind("SUPER + B", "Lupa", "~/.local/bin/lupa toggle")
```

On Omarchy, Lupa uses your theme's colors and changes with it.

## What it searches

| Files | What gets read |
| --- | --- |
| Text, Markdown, HTML, code, CSV, JSON... | Contents |
| Word (`.docx`), Excel, PowerPoint (`.pptx`), LibreOffice, RTF, EPUB | Contents |
| PDF | Contents; scanned pages go through OCR |
| PNG, JPG, WebP, BMP, TIFF, GIF | Text recognized by OCR |
| Everything else | Name, folder, size and date |

By default it searches Documents, Desktop, Downloads and Pictures, and picks up changes as they happen. It skips `node_modules`, `.git` and the like, and whatever your `.gitignore` ignores. You can change all of that in Settings.

## Narrowing the search

Accents don't matter, and if you get a letter wrong Lupa looks for the closest match. You can also type:

| You type | It finds |
| --- | --- |
| `"payment due"` | the exact phrase |
| `-draft` | files without that word |
| `ext:pdf,docx` | by extension |
| `type:image` | by type: document, sheet, slides, image, code... |
| `name:report` | only in the name |
| `in:Work` | inside a folder |
| `date:2026-03` | modified in March; also `today`, `yesterday`, `week` |
| `since:2025 until:2026-06` | between two dates |
| `size:>10mb` | by size |

## Keys

| Key | Action |
| --- | --- |
| <kbd>↑</kbd> <kbd>↓</kbd> | Move through the results |
| <kbd>Enter</kbd> | Open the file |
| <kbd>Ctrl</kbd> + <kbd>Enter</kbd> | Show it in its folder |
| <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>C</kbd> | Copy the path |
| <kbd>Tab</kbd> | Change filter |
| <kbd>Ctrl</kbd> + <kbd>,</kbd> | Settings |
| <kbd>F1</kbd> | Help |
| <kbd>Esc</kbd> | Clear the search; again, close the window |
| <kbd>Ctrl</kbd> + <kbd>Q</kbd> | Quit Lupa |

## From the terminal

```sh
lupa search invoice power          # results with the bit where it appears
lupa search ext:pdf -0 | xargs -0 ls -l
lupa search contract --json
lupa status                        # how much is indexed and where it's stored
```

`lupa --help` shows the rest. Terminal messages are in Spanish for now.

## Limitations

- OCR only reads the languages you have installed, in Windows or in Tesseract.
- For the old `.doc` and `.ppt` formats, only the name is searched.
- At most 100 pages are read from a scanned PDF.
- By default, documents over 50 MB and images over 25 MB don't have their contents read. The first million characters of each file are indexed.

## Building

You only need [Rust](https://rustup.rs) 1.89 or later and a C compiler (on Windows, the Visual Studio C++ Build Tools).

```sh
cargo test --workspace
cargo build --release          # ends up in target/release
packaging/linux/install.sh     # on Linux, installs it
```

`crates/core` is the engine: it walks folders, extracts text and indexes with SQLite. `crates/app` is the window, built with [iced](https://iced.rs), and the command line. With `LUPA_HOME=/some/folder` it keeps its settings and index there, leaving yours alone.

## License

Copyright © 2026 Angel Romero ([@soyangelromero](https://github.com/soyangelromero)).

Lupa is released under the [PolyForm Noncommercial License 1.0.0](./LICENSE).

- Noncommercial use is free, including personal use, study, research, testing, modification and redistribution, as long as you keep the notices in [LICENSE](./LICENSE) and [NOTICE](./NOTICE).
- Commercial use, including inside a for-profit business, in a paid product or as part of a commercial service, requires a written license from me.

For a commercial license, write to [iangelromero@outlook.com](mailto:iangelromero@outlook.com).

The interface typeface is [Inter](https://rsms.me/inter/), under the SIL Open Font License.
