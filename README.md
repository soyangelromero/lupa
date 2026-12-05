# Lupa — Buscador Local Universal con OCR

**Lupa** es una aplicación de escritorio ultraligera, **100 % offline y privada**, construida con **Rust, Tauri v2, SQLite FTS5 y React + Tailwind CSS**. Permite encontrar archivos en milisegundos no solo por su nombre, sino **por su contenido interno**, incluyendo texto dentro de imágenes y PDFs escaneados mediante el motor nativo **Windows.Media.Ocr**.

---

## Características principales

- **Búsqueda instantánea (< 20 ms):** Motor embebido SQLite FTS5 en modo WAL con ranking BM25 ponderado (nombre > ruta > contenido), insensible a tildes y con *snippets* resaltados.
- **Indexación inteligente en 3 capas (sin congelar la PC):**
  - **Capa 1 (Metadatos):** Rutas, nombres, tamaños y fechas de modificación.
  - **Capa 2 (Texto nativo):** `.txt`, `.md`, `.json`, código fuente, `.docx` y `.pdf` con texto seleccionable (protegido contra archivos corruptos y *zip-bombs*).
  - **Capa 3 (OCR silencioso LIFO):** Imágenes (`.png`, `.jpg`, `.webp`, etc.) y PDFs escaneados procesados en segundo plano con prioridad baja (`THREAD_PRIORITY_BELOW_NORMAL`), priorizando siempre los archivos más recientes.
- **Vigilancia en tiempo real:** Detecta archivos creados, modificados o eliminados al instante respetando exclusiones (`node_modules`, `.git`, `target`, binarios, multimedia, archivos comprimidos).
- **Interfaz flotante tipo Spotlight:** Invocable desde cualquier lugar con `Alt + Espacio`, navegación 100 % por teclado, vista previa lateral de texto e imágenes y soporte de bandeja del sistema (*System Tray*).
- **Privacidad total:** Sin telemetría, sin servidores externos y con exclusión configurable de carpetas y extensiones.

---

## Atajos de teclado

| Atajo | Acción |
| --- | --- |
| `Alt + Espacio` | Mostrar u ocultar Lupa (configurable) |
| `↑` / `↓` | Navegar entre resultados |
| `Enter` | Abrir el archivo seleccionado |
| `Ctrl + Enter` | Mostrar el archivo en el Explorador |
| `Esc` | Limpiar búsqueda / ocultar ventana |
| `Ctrl + ,` | Abrir ventana de Ajustes |
| `ext:pdf` | Filtrar resultados por extensión directamente en la barra |

---

## Desarrollo y compilación

### Requisitos
- **Node.js 20+** y `npm`
- **Rust** (toolchain estable)
- En Windows 10/11: WebView2 (preinstalado) y Visual Studio C++ Build Tools.

### Comandos

```bash
# Instalar dependencias del frontend
npm install

# Ejecutar en modo desarrollo
npm run tauri dev

# Compilar binario de producción
npm run build
cd src-tauri && cargo build --release --features custom-protocol

# Ejecutar pruebas en Rust
cd src-tauri && cargo test
```

---

## Licencia y Uso Comercial

Copyright © 2026 **Angel Romero** ([@soyangelromero](https://github.com/soyangelromero)).

Este software se distribuye bajo la **[PolyForm Noncommercial License 1.0.0](./LICENSE)** (`SPDX: PolyForm-Noncommercial-1.0.0`).

- **Permitido gratis:** Uso personal, estudio, investigación, pruebas, modificación y redistribución **sin fines comerciales**, conservando siempre los avisos de autoría indicados en [LICENSE](./LICENSE) y [NOTICE](./NOTICE).
- **Uso comercial:** Cualquier uso comercial (incluido uso en empresas con fines de lucro, integración en productos de pago o prestación de servicios comerciales) **requiere adquirir una licencia comercial directamente del autor**.

> Para solicitar una licencia comercial, contacta a **Angel Romero** en [iangelromero@outlook.com](mailto:iangelromero@outlook.com).
