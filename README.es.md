<div align="center">

<img src="src-tauri/icons/128x128.png" width="88" height="88" alt="Logo de Lupa" />

<h1>Lupa</h1>

<p><strong>Buscador Local Universal de Archivos con OCR Nativo de Windows — 100 % Offline y Privado</strong></p>

<p>🌐 <a href="./README.md">English</a> · <strong>Español</strong></p>

<p>
  <a href="https://github.com/soyangelromero/lupa/releases/latest">
    <img src="https://img.shields.io/github/v/release/soyangelromero/lupa?style=flat-square&color=f59e0b" alt="Última versión" />
  </a>
  <a href="https://github.com/soyangelromero/lupa/actions/workflows/release-windows.yml">
    <img src="https://github.com/soyangelromero/lupa/actions/workflows/release-windows.yml/badge.svg" alt="CI de Windows" />
  </a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-0ea5e9?style=flat-square&logo=windows&logoColor=white" alt="Windows 10 | 11 x64" />
  <img src="https://img.shields.io/badge/Stack-Rust%20%C2%B7%20Tauri%20v2%20%C2%B7%20SQLite%20FTS5%20%C2%B7%20React%2019-18181b?style=flat-square" alt="Stack tecnológico" />
  <a href="./LICENSE">
    <img src="https://img.shields.io/badge/License-PolyForm_Noncommercial_1.0.0-10b981?style=flat-square" alt="Licencia PolyForm Noncommercial 1.0.0" />
  </a>
</p>

[Descarga](#-descarga-rápida) · [Características](#-características) · [Arquitectura](#-cómo-funciona) · [Atajos](#-atajos-de-teclado) · [Idiomas](#-idiomas-de-la-interfaz) · [Compilación](#-desarrollo-y-compilación) · [Licencia](#-licencia-y-uso-comercial)

</div>

---

**Lupa** es una aplicación de escritorio ultraligera construida con **Rust, Tauri v2, SQLite FTS5 y React 19**. Encuentra archivos en milisegundos no solo por su nombre, sino **por su contenido interno** — incluyendo texto dentro de imágenes y PDFs escaneados mediante el motor nativo **Windows.Media.Ocr**, sin conectarse jamás a la nube.

## ⚡ Descarga rápida

1. Descarga el ejecutable portátil para Windows x64 (`lupa.exe`) desde **[GitHub Releases](https://github.com/soyangelromero/lupa/releases/latest)**.
2. Ejecuta `lupa.exe` directamente — no requiere instalador (**WebView2** viene preinstalado en Windows 10/11).
3. Pulsa <kbd>Alt</kbd> + <kbd>Espacio</kbd> desde cualquier lugar para abrir o ocultar la barra de búsqueda.

### Verificar integridad (SHA-256)

Descarga `SHA256SUMS.txt` desde la misma página de lanzamiento y verifica el hash de `lupa.exe` en PowerShell antes de ejecutarlo:

```powershell
Get-FileHash .\lupa.exe -Algorithm SHA256
# Compara el hash resultante con la entrada correspondiente en SHA256SUMS.txt
Get-Content .\SHA256SUMS.txt
```

## ✨ Características

| Capacidad | Detalles |
| --- | --- |
| **Búsqueda de texto en < 20 ms** | Motor embebido **SQLite FTS5** en **modo WAL** con ranking **BM25** ponderado (`nombre > ruta > contenido`), insensible a tildes y con *snippets* resaltados. |
| **Pipeline no bloqueante en 3 capas** | **Capa 1 (Metadatos):** rutas, nombres, tamaños y fechas de modificación.<br>**Capa 2 (Texto nativo):** `.txt`, `.md`, `.json`, código fuente, `.docx` y `.pdf` con texto seleccionable, protegido contra archivos corruptos y *zip-bombs*.<br>**Capa 3 (OCR silencioso LIFO):** imágenes (`.png`, `.jpg`, `.webp`, etc.) y PDFs escaneados procesados en segundo plano con `Windows.Media.Ocr` a prioridad `THREAD_PRIORITY_BELOW_NORMAL`, priorizando los archivos más recientes. |
| **Vigilancia en tiempo real** | Detecta archivos creados, modificados o eliminados al instante respetando exclusiones configurables de carpetas y extensiones (`node_modules`, `.git`, `target`, binarios, multimedia, archivos comprimidos). |
| **Interfaz flotante tipo Spotlight** | Atajo global <kbd>Alt</kbd> + <kbd>Espacio</kbd>, navegación 100 % por teclado, vista previa lateral instantánea de texto e imágenes e integración con la **bandeja del sistema** (*System Tray*). |
| **Interfaz bilingüe** | **Inglés por defecto** con cambio instantáneo en vivo a **español**, incluyendo la traducción en tiempo real de la **bandeja del sistema**. |
| **100 % offline y privada** | Cero telemetría, cero servidores externos y control local total sobre carpetas indexadas y exclusiones. |

## 🧠 Cómo funciona

Lupa separa la indexación ultrarrápida de metadatos de la extracción profunda de texto y el OCR en segundo plano para mantener tu equipo siempre ágil:

```mermaid
flowchart LR
    W["Carpetas vigiladas y observador en tiempo real"] --> L1
    subgraph Pipeline["Pipeline no bloqueante en 3 capas"]
        direction TB
        L1["Capa 1: Metadatos (Nombre, ruta, tamaño, fechas)"]
        L2["Capa 2: Texto nativo (TXT, MD, código, DOCX, PDF)"]
        L3["Capa 3: OCR silencioso LIFO (Windows.Media.Ocr)"]
    end
    L1 --> DB["SQLite FTS5 (Modo WAL + BM25 ponderado)"]
    L2 --> DB
    L3 --> DB
    DB --> UI["Interfaz Spotlight Tauri v2 + React 19"]
```

## 🎯 Atajos de teclado

Usa atajos globales, navegación por teclado y filtros rápidos directamente desde la barra de búsqueda:

| Atajo / Filtro | Acción |
| --- | --- |
| <kbd>Alt</kbd> + <kbd>Espacio</kbd> | Mostrar u ocultar Lupa *(configurable en Ajustes)* |
| <kbd>↑</kbd> / <kbd>↓</kbd> | Navegar entre resultados |
| <kbd>Enter</kbd> | Abrir el archivo seleccionado |
| <kbd>Ctrl</kbd> + <kbd>Enter</kbd> | Mostrar el archivo en el Explorador de archivos |
| <kbd>Esc</kbd> | Limpiar búsqueda / ocultar ventana flotante |
| <kbd>Ctrl</kbd> + <kbd>,</kbd> | Abrir la ventana de Ajustes |
| <kbd>ext:pdf</kbd> | Filtrar resultados por extensión directamente en la barra |

## 🌐 Idiomas de la interfaz

Lupa inicia en **inglés por defecto** y permite cambiar en vivo entre **English** y **Español** sin reiniciar la aplicación:

- Haz clic en el selector **`EN` / `ES`** en la cabecera de la aplicación, o
- Abre Ajustes (<kbd>Ctrl</kbd> + <kbd>,</kbd>) y elige el idioma deseado.

El cambio se aplica al instante en toda la interfaz, los avisos de búsqueda, la ventana de Ajustes y el menú contextual de la **bandeja del sistema**.

## 🔧 Desarrollo y compilación

### Requisitos

- **Node.js 20+** y `npm`
- **Rust** (toolchain estable)
- **Windows 10/11**: **WebView2** (preinstalado) y **Visual Studio C++ Build Tools**

### Comandos

```bash
# Instalar dependencias del frontend
npm install

# Ejecutar en modo desarrollo
npm run tauri dev

# Compilar frontend y binario de producción para Windows
npm run build
cd src-tauri && cargo build --release --features custom-protocol

# Ejecutar pruebas en Rust
cd src-tauri && cargo test
```

## 📄 Licencia y Uso Comercial

Copyright © 2026 **Angel Romero** ([@soyangelromero](https://github.com/soyangelromero)).

Este software se distribuye bajo la **[PolyForm Noncommercial License 1.0.0](./LICENSE)** (`SPDX: PolyForm-Noncommercial-1.0.0`).

- **Gratis para uso no comercial:** Permitido para uso personal, estudio, investigación, pruebas, modificación y redistribución **sin fines comerciales**, conservando siempre los avisos de autoría y atribución indicados en [LICENSE](./LICENSE) y [NOTICE](./NOTICE).
- **Uso comercial bajo licencia:** Cualquier uso comercial — incluido el uso en empresas con fines de lucro, integración en productos de pago o prestación de servicios comerciales — requiere obtener una **licencia comercial escrita** de **Angel Romero**.

> Para solicitar una licencia comercial, contacta a **Angel Romero** en **[iangelromero@outlook.com](mailto:iangelromero@outlook.com)**.
