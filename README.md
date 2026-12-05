<div align="center">

<img src="src-tauri/icons/128x128.png" width="88" height="88" alt="Lupa logo" />

<h1>Lupa</h1>

<p><strong>Universal Local File Search with Native Windows OCR — 100% Offline &amp; Private</strong></p>

<p>🌐 <strong>English</strong> · <a href="./README.es.md">Español</a></p>

<p>
  <a href="https://github.com/soyangelromero/lupa/releases/latest">
    <img src="https://img.shields.io/github/v/release/soyangelromero/lupa?style=flat-square&color=f59e0b" alt="Latest Release" />
  </a>
  <a href="https://github.com/soyangelromero/lupa/actions/workflows/release-windows.yml">
    <img src="https://github.com/soyangelromero/lupa/actions/workflows/release-windows.yml/badge.svg" alt="Windows CI" />
  </a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-0ea5e9?style=flat-square&logo=windows&logoColor=white" alt="Windows 10 | 11 x64" />
  <img src="https://img.shields.io/badge/Stack-Rust%20%C2%B7%20Tauri%20v2%20%C2%B7%20SQLite%20FTS5%20%C2%B7%20React%2019-18181b?style=flat-square" alt="Tech Stack" />
  <a href="./LICENSE">
    <img src="https://img.shields.io/badge/License-PolyForm_Noncommercial_1.0.0-10b981?style=flat-square" alt="PolyForm Noncommercial 1.0.0 License" />
  </a>
</p>

[Download](#-download--quick-start) · [Features](#-features) · [Architecture](#-how-it-works) · [Shortcuts](#-keyboard-shortcuts) · [Languages](#-interface-languages) · [Build](#-development--building) · [License](#-license--commercial-use)

</div>

---

**Lupa** is an ultra-lightweight desktop file search engine built with **Rust, Tauri v2, SQLite FTS5, and React 19**. It locates files in milliseconds not only by filename, but **by their inner contents** — including text inside images and scanned PDFs via the native **Windows.Media.Ocr** engine, with zero cloud calls.

## ⚡ Download & Quick Start

1. Download the latest portable Windows x64 executable (`lupa.exe`) from **[GitHub Releases](https://github.com/soyangelromero/lupa/releases/latest)**.
2. Run `lupa.exe` directly — no installer required (**WebView2** is preinstalled on Windows 10/11).
3. Press <kbd>Alt</kbd> + <kbd>Space</kbd> from anywhere to toggle the search bar.

### Verify Release Integrity (SHA-256)

Download `SHA256SUMS.txt` from the same release page and verify `lupa.exe` in PowerShell before running:

```powershell
Get-FileHash .\lupa.exe -Algorithm SHA256
# Compare the resulting Hash with the entry in SHA256SUMS.txt
Get-Content .\SHA256SUMS.txt
```

## ✨ Features

| Capability | Details |
| --- | --- |
| **Sub-20 ms Full-Text Search** | Embedded **SQLite FTS5** in **WAL mode** with weighted **BM25** ranking (`name > path > content`), accent-insensitive matching, and highlighted snippets. |
| **3-Layer Non-Blocking Pipeline** | **Layer 1 (Metadata):** paths, filenames, sizes, and modification dates.<br>**Layer 2 (Native Text):** `.txt`, `.md`, `.json`, source code, `.docx`, and `.pdf` with selectable text, hardened with corruption & zip-bomb guards.<br>**Layer 3 (Silent LIFO OCR):** background OCR for images (`.png`, `.jpg`, `.webp`, etc.) and scanned PDFs via native `Windows.Media.Ocr` running at `THREAD_PRIORITY_BELOW_NORMAL`, prioritizing newest files first. |
| **Real-Time File Watcher** | Detects created, modified, and deleted files immediately while respecting configurable folder and extension exclusions (e.g., `node_modules`, `.git`, `target`, binaries, media, archives). |
| **Spotlight-Style Floating UI** | Global <kbd>Alt</kbd> + <kbd>Space</kbd> hotkey, 100% keyboard-first navigation, instant side-by-side text & image preview, and **System Tray** integration. |
| **Bilingual Interface** | **English by default** with instant live switching to **Spanish**, including real-time **System Tray** menu localization. |
| **100% Offline & Private** | Zero telemetry, zero external servers, and full local control over indexed folders and exclusions. |

## 🧠 How It Works

Lupa decouples fast metadata indexing from deeper text extraction and background OCR so your system stays responsive at all times:

```mermaid
flowchart LR
    W["Watched Folders & File Watcher"] --> L1
    subgraph Pipeline["3-Layer Non-Blocking Pipeline"]
        direction TB
        L1["Layer 1: Metadata (Name, Path, Size, Dates)"]
        L2["Layer 2: Native Text (TXT, MD, Code, DOCX, PDF)"]
        L3["Layer 3: Silent LIFO OCR (Windows.Media.Ocr)"]
    end
    L1 --> DB["SQLite FTS5 (WAL Mode + Weighted BM25)"]
    L2 --> DB
    L3 --> DB
    DB --> UI["Tauri v2 + React 19 Spotlight UI"]
```

## 🎯 Keyboard Shortcuts

Use global hotkeys, keyboard navigation, and inline query filters directly from the search bar:

| Shortcut / Filter | Action |
| --- | --- |
| <kbd>Alt</kbd> + <kbd>Space</kbd> | Show or hide Lupa *(configurable in Settings)* |
| <kbd>↑</kbd> / <kbd>↓</kbd> | Navigate search results |
| <kbd>Enter</kbd> | Open the selected file |
| <kbd>Ctrl</kbd> + <kbd>Enter</kbd> | Reveal the selected file in File Explorer |
| <kbd>Esc</kbd> | Clear search query / hide floating window |
| <kbd>Ctrl</kbd> + <kbd>,</kbd> | Open the Settings window |
| <kbd>ext:pdf</kbd> | Filter search results by file extension inline |

## 🌐 Interface Languages

Lupa ships in **English by default** and supports instant, live language switching between **English** and **Español** without restarting:

- Click the **`EN` / `ES`** toggle in the app header, or
- Open Settings (<kbd>Ctrl</kbd> + <kbd>,</kbd>) and select your preferred interface language.

Switching languages immediately updates all UI labels, search hints, Settings views, and the **Windows System Tray** context menu.

## 🔧 Development & Building

### Prerequisites

- **Node.js 20+** and `npm`
- **Rust** (stable toolchain)
- **Windows 10/11**: **WebView2** (preinstalled) and **Visual Studio C++ Build Tools**

### Commands

```bash
# Install frontend dependencies
npm install

# Run in development mode
npm run tauri dev

# Build frontend & production Windows binary
npm run build
cd src-tauri && cargo build --release --features custom-protocol

# Run Rust test suite
cd src-tauri && cargo test
```

## 📄 License & Commercial Use

Copyright © 2026 **Angel Romero** ([@soyangelromero](https://github.com/soyangelromero)).

Distributed under the **[PolyForm Noncommercial License 1.0.0](./LICENSE)** (`SPDX: PolyForm-Noncommercial-1.0.0`).

- **Free for Noncommercial Use:** Permitted without charge for personal use, study, research, testing, modification, and noncommercial redistribution, provided you retain the copyright and notice attributions in [LICENSE](./LICENSE) and [NOTICE](./NOTICE).
- **Commercial Use Requires a License:** Any commercial use — including use inside for-profit businesses, integration into paid products, or commercial service delivery — requires a **written commercial license** from **Angel Romero**.

> For commercial licensing inquiries, contact **Angel Romero** at **[iangelromero@outlook.com](mailto:iangelromero@outlook.com)**.
