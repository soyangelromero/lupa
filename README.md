<div align="center">

<img src="src-tauri/icons/128x128.png" width="88" height="88" alt="Lupa logo" />

# Lupa

Search your files by name and by what's inside them, on Windows, without uploading anything.

**English** · [Español](./README.es.md)

[![Latest release](https://img.shields.io/github/v/release/soyangelromero/lupa?style=flat-square)](https://github.com/soyangelromero/lupa/releases/latest)
[![Windows build](https://github.com/soyangelromero/lupa/actions/workflows/release-windows.yml/badge.svg)](https://github.com/soyangelromero/lupa/actions/workflows/release-windows.yml)
[![License](https://img.shields.io/badge/license-PolyForm_Noncommercial-blue?style=flat-square)](./LICENSE)

</div>

Lupa is a desktop file search app. Press <kbd>Alt</kbd> + <kbd>Space</kbd>, type, and it finds the file, even if the words you remember are inside a document, a photo or a scanned PDF. For images and scans it uses the OCR built into Windows, so your files never leave your PC.

<p align="center">
  <img src="docs/demo-en.gif" width="820" alt="Typing invoice in Lupa and moving through the results" />
  <br />
  <sub>Searching for “invoice” across a PDF, a CSV, a Word file, notes and an image. Sample files.</sub>
</p>

## Install

1. Download `lupa.exe` from the [latest release](https://github.com/soyangelromero/lupa/releases/latest).
2. Run it. There's no installer. It needs WebView2, which Windows 10 and 11 already include.
3. Press <kbd>Alt</kbd> + <kbd>Space</kbd> to show or hide the search bar.

To check the download, compare its hash with the one in `SHA256SUMS.txt`, published in the same release:

```powershell
Get-FileHash .\lupa.exe -Algorithm SHA256
```

## What it searches

| Files | What gets indexed |
| --- | --- |
| Text, Markdown, JSON, source code and similar | Contents |
| `.docx` | Contents |
| PDFs with selectable text | Contents |
| Images and scanned PDFs | Text recognized by OCR |
| Everything else | Name, path, size and date |

By default it watches your Documents, Desktop, Downloads and Pictures folders, and picks up changes as they happen. It skips things like `node_modules`, `.git`, executables, video, audio and archives. You can change folders and exclusions in Settings.

Names and paths are indexed first, then document text. OCR runs last, in the background at lower priority, starting with your newest files.

<p align="center">
  <img src="docs/screenshot-en.png" width="820" alt="Image preview with the text recognized by OCR" />
  <br />
  <sub>An image found by its text, with the OCR result next to it.</sub>
</p>

## Shortcuts

| Key | Action |
| --- | --- |
| <kbd>Alt</kbd> + <kbd>Space</kbd> | Show or hide Lupa (configurable) |
| <kbd>↑</kbd> / <kbd>↓</kbd> | Move through results |
| <kbd>Enter</kbd> | Open the file |
| <kbd>Ctrl</kbd> + <kbd>Enter</kbd> | Show it in File Explorer |
| <kbd>Esc</kbd> | Clear the search, or hide the window |
| <kbd>Ctrl</kbd> + <kbd>,</kbd> | Settings |

Add `ext:pdf` (or any other extension) to your search to filter by file type.

The interface is in English by default. You can switch to Spanish from the `EN` / `ES` button or from Settings.

## Limitations

- Windows only.
- OCR depends on the language packs installed in Windows.
- Scanned PDFs are read up to page 30.
- A PDF that already has some selectable text isn't run through OCR, so scanned pages mixed into it won't be searchable.
- By default, contents aren't read from documents over 20 MB, or text from images over 25 MB. Very long files are only indexed up to 500,000 characters.

## Building from source

You need Node.js 20 or later, stable Rust, and the Visual Studio C++ Build Tools.

```powershell
npm install

# development
npm run tauri dev

# release build
npm run build
cd src-tauri
cargo build --release --features custom-protocol

# tests
cargo test
```

Built with Rust, Tauri 2, React 19 and SQLite (FTS5).

## License

Copyright © 2026 Angel Romero ([@soyangelromero](https://github.com/soyangelromero)).

Lupa is released under the [PolyForm Noncommercial License 1.0.0](./LICENSE).

- Noncommercial use is free, including personal use, study, research, testing, modification and redistribution, as long as you keep the notices in [LICENSE](./LICENSE) and [NOTICE](./NOTICE).
- Commercial use, including inside a for-profit business, in a paid product or as part of a commercial service, requires a written license from me.

For a commercial license, write to [iangelromero@outlook.com](mailto:iangelromero@outlook.com).
