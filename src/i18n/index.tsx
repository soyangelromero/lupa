import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import type { AppConfig, AppLanguage } from "../types/search";
import { formatNumber, isTauri } from "../utils/format";

export type Language = AppLanguage;

export const DEFAULT_LANGUAGE: Language = "en";

const LANGUAGE_STORAGE_KEY = "lupa.language";

export function normalizeLanguage(value?: string | null): Language {
  return (value ?? "").trim().toLowerCase() === "es" ? "es" : "en";
}

export interface Translations {
  searchBar: {
    dragWindow: string;
    placeholder: string;
    searchAria: string;
    clearTitle: string;
    clearLabel: string;
    settingsTitle: string;
    settingsAria: string;
    hideTitle: string;
    hideAria: string;
    typeLabel: string;
    allFilter: string;
    switchLangLabel: string;
    switchLangTitle: string;
    switchLangAria: string;
  };
  results: {
    sectionAria: string;
    emptyTitle: string;
    emptyDescription: string;
    shortcutsHeading: string;
    shortcuts: Array<{ keys: string; desc: string }>;
    indexReady: string;
    fileCount: (n: number) => string;
    waitingStats: string;
    noResults: string;
    noMatchesFor: (q: string) => string;
    noFilesWithFilter: string;
    inExt: (ext: string) => string;
  };
  preview: {
    sectionAria: string;
    emptyState: string;
    openLabel: string;
    openTitle: string;
    folderLabel: string;
    folderTitle: string;
    copyLabel: string;
    copiedLabel: string;
    copyTitle: string;
    copyAria: string;
    tauriOnlyNote: string;
    loading: string;
    ocrHeading: string;
    ocrTruncated: string;
    ocrPending: string;
    ocrFailed: string;
    ocrEmpty: string;
    textTruncated: (totalFormatted: string) => string;
    metadataOnly: string;
    extractionFailed: string;
    noReadableText: string;
    noPreviewAvailable: string;
  };
  statusBar: {
    scanning: string;
    watchingFolders: (count: number) => string;
    total: string;
    text: string;
    ocr: string;
    ocrWindowsOnlyBadge: string;
    ocrWindowsOnlyTitle: string;
    ocrPaused: (pending: number) => string;
    ocrPendingShort: (pending: number) => string;
    resumeOcr: string;
    pauseOcr: string;
    rescanFolders: string;
    ready: string;
  };
  settings: {
    title: string;
    closeAria: string;
    loading: string;
    languageLabel: string;
    languageHint: string;
    languageEnglish: string;
    languageSpanish: string;
    watchedFolders: string;
    noFoldersConfigured: string;
    removeFolderTitle: string;
    removeFolderAria: (dir: string) => string;
    folderPlaceholder: string;
    addButton: string;
    excludedDirsLabel: string;
    excludedExtsLabel: string;
    maxTextLabel: string;
    maxOcrLabel: string;
    ocrThreadsLabel: string;
    globalShortcutLabel: string;
    errMaxText: string;
    errMaxOcr: string;
    previewSavedMsg: string;
    savedMsg: string;
    quitApp: string;
    closeButton: string;
    saveChanges: string;
  };
}

const TRANSLATIONS: Record<Language, Translations> = {
  en: {
    searchBar: {
      dragWindow: "Drag window",
      placeholder:
        "Search files, code, documents, or OCR text… (e.g., invoice ext:pdf)",
      searchAria: "Search in Lupa",
      clearTitle: "Clear search",
      clearLabel: "Clear",
      settingsTitle: "Settings (Ctrl+,)",
      settingsAria: "Settings",
      hideTitle: "Hide (Esc)",
      hideAria: "Hide window",
      typeLabel: "Type:",
      allFilter: "All",
      switchLangLabel: "EN",
      switchLangTitle: "Switch to Spanish (Español)",
      switchLangAria: "Switch language to Spanish",
    },
    results: {
      sectionAria: "Search results",
      emptyTitle: "Instant local search",
      emptyDescription:
        "Type to search by file name, document content, source code, or OCR-extracted text.",
      shortcutsHeading: "Quick shortcuts",
      shortcuts: [
        { keys: "Alt+Space", desc: "Show or hide Lupa" },
        { keys: "↑ / ↓", desc: "Navigate results" },
        { keys: "Enter", desc: "Open selected file" },
        { keys: "Ctrl+Enter", desc: "Reveal in folder" },
        { keys: "ext:pdf", desc: "Filter by extension" },
        { keys: "Ctrl+,", desc: "Open settings" },
      ],
      indexReady: "Local index ready",
      fileCount: (n: number) =>
        `${formatNumber(n, "en")} ${n === 1 ? "file" : "files"}`,
      waitingStats: "Waiting for index stats…",
      noResults: "No results",
      noMatchesFor: (q: string) => `No matches for "${q}"`,
      noFilesWithFilter: "No files match this filter",
      inExt: (ext: string) => ` in .${ext}`,
    },
    preview: {
      sectionAria: "Preview",
      emptyState: "Select a result to preview",
      openLabel: "Open",
      openTitle: "Open file (Enter)",
      folderLabel: "Folder",
      folderTitle: "Reveal in folder (Ctrl+Enter)",
      copyLabel: "Copy",
      copiedLabel: "Copied",
      copyTitle: "Copy full path",
      copyAria: "Copy path",
      tauriOnlyNote:
        "Full file and image previews require running Lupa inside the Tauri desktop app.",
      loading: "Loading preview…",
      ocrHeading: "Extracted OCR text",
      ocrTruncated: "Preview limited to 12,000 characters",
      ocrPending: "Pending in LIFO OCR queue...",
      ocrFailed: "Could not extract text",
      ocrEmpty: "No text detected in this image.",
      textTruncated: (totalFormatted: string) =>
        `Preview limited to 12,000 characters (${totalFormatted} total).`,
      metadataOnly:
        "Metadata indexed only. This file does not have extracted text yet or is pending processing.",
      extractionFailed: "Could not extract text from this file.",
      noReadableText: "This file contains no readable text.",
      noPreviewAvailable: "No preview available for this file.",
    },
    statusBar: {
      scanning: "Scanning…",
      watchingFolders: (count: number) =>
        `Watching ${count} ${count === 1 ? "folder" : "folders"}`,
      total: "Total:",
      text: "Text:",
      ocr: "OCR:",
      ocrWindowsOnlyBadge: "Native OCR on Windows only",
      ocrWindowsOnlyTitle:
        "The Windows.Media.Ocr engine is only available on Windows",
      ocrPaused: (pending: number) => `OCR paused (${pending} pending)`,
      ocrPendingShort: (pending: number) => `(${pending} pend.)`,
      resumeOcr: "Resume OCR",
      pauseOcr: "Pause OCR",
      rescanFolders: "Rescan folders",
      ready: "Ready",
    },
    settings: {
      title: "Lupa Settings",
      closeAria: "Close settings",
      loading: "Loading configuration…",
      languageLabel: "Language",
      languageHint:
        "English is the default language. Switch to Spanish anytime.",
      languageEnglish: "English",
      languageSpanish: "Español",
      watchedFolders: "Watched folders",
      noFoldersConfigured: "No folders configured. Add at least one path.",
      removeFolderTitle: "Remove folder",
      removeFolderAria: (dir: string) => `Remove ${dir}`,
      folderPlaceholder: "e.g., C:\\Users\\User\\Projects",
      addButton: "Add",
      excludedDirsLabel: "Excluded folders (comma-separated)",
      excludedExtsLabel: "Excluded extensions (comma-separated)",
      maxTextLabel: "Max text (MB)",
      maxOcrLabel: "Max OCR (MB)",
      ocrThreadsLabel: "OCR threads",
      globalShortcutLabel: "Global shortcut",
      errMaxText: "Max text size must be greater than 0 MB.",
      errMaxOcr: "Max OCR size must be greater than 0 MB.",
      previewSavedMsg: "Preview: configuration applied in memory.",
      savedMsg: "Settings saved and applied successfully.",
      quitApp: "Quit Lupa",
      closeButton: "Close",
      saveChanges: "Save changes",
    },
  },
  es: {
    searchBar: {
      dragWindow: "Arrastrar ventana",
      placeholder:
        "Buscar archivos, código, documentos o texto OCR… (ej: factura ext:pdf)",
      searchAria: "Buscar en Lupa",
      clearTitle: "Limpiar búsqueda",
      clearLabel: "Limpiar",
      settingsTitle: "Ajustes (Ctrl+,)",
      settingsAria: "Ajustes",
      hideTitle: "Ocultar (Esc)",
      hideAria: "Ocultar ventana",
      typeLabel: "Tipo:",
      allFilter: "Todos",
      switchLangLabel: "ES",
      switchLangTitle: "Cambiar a inglés (English)",
      switchLangAria: "Cambiar idioma a inglés",
    },
    results: {
      sectionAria: "Resultados de búsqueda",
      emptyTitle: "Búsqueda instantánea local",
      emptyDescription:
        "Escribe para buscar por nombre de archivo, contenido de documentos, código fuente o texto extraído con OCR.",
      shortcutsHeading: "Atajos rápidos",
      shortcuts: [
        { keys: "Alt+Espacio", desc: "Mostrar u ocultar Lupa" },
        { keys: "↑ / ↓", desc: "Navegar entre resultados" },
        { keys: "Enter", desc: "Abrir archivo seleccionado" },
        { keys: "Ctrl+Enter", desc: "Mostrar en carpeta" },
        { keys: "ext:pdf", desc: "Filtrar por extensión" },
        { keys: "Ctrl+,", desc: "Abrir ajustes" },
      ],
      indexReady: "Índice local listo",
      fileCount: (n: number) =>
        `${formatNumber(n, "es")} ${n === 1 ? "archivo" : "archivos"}`,
      waitingStats: "Esperando estadísticas del índice…",
      noResults: "Sin resultados",
      noMatchesFor: (q: string) => `No hay coincidencias para «${q}»`,
      noFilesWithFilter: "No hay archivos con este filtro",
      inExt: (ext: string) => ` en .${ext}`,
    },
    preview: {
      sectionAria: "Vista previa",
      emptyState: "Selecciona un resultado para ver la vista previa",
      openLabel: "Abrir",
      openTitle: "Abrir archivo (Enter)",
      folderLabel: "Carpeta",
      folderTitle: "Mostrar en carpeta (Ctrl+Enter)",
      copyLabel: "Copiar",
      copiedLabel: "Copiado",
      copyTitle: "Copiar ruta completa",
      copyAria: "Copiar ruta",
      tauriOnlyNote:
        "La vista previa completa de archivos e imágenes requiere ejecutar Lupa dentro de la aplicación de escritorio Tauri.",
      loading: "Cargando vista previa…",
      ocrHeading: "Texto OCR extraído",
      ocrTruncated: "Vista previa limitada a 12 000 caracteres",
      ocrPending: "Pendiente en cola OCR LIFO...",
      ocrFailed: "No se pudo extraer texto",
      ocrEmpty: "No se detectó texto en esta imagen.",
      textTruncated: (totalFormatted: string) =>
        `Vista previa limitada a 12 000 caracteres (${totalFormatted} en total).`,
      metadataOnly:
        "Solo metadatos indexados. Este archivo aún no tiene contenido de texto extraído o está pendiente de procesamiento.",
      extractionFailed: "No se pudo extraer texto de este archivo.",
      noReadableText: "Este archivo no contiene texto legible.",
      noPreviewAvailable: "No hay vista previa disponible para este archivo.",
    },
    statusBar: {
      scanning: "Escaneando…",
      watchingFolders: (count: number) =>
        `Vigilando ${count} ${count === 1 ? "carpeta" : "carpetas"}`,
      total: "Total:",
      text: "Texto:",
      ocr: "OCR:",
      ocrWindowsOnlyBadge: "OCR nativo solo en Windows",
      ocrWindowsOnlyTitle:
        "El motor Windows.Media.Ocr solo está disponible en Windows",
      ocrPaused: (pending: number) =>
        `OCR en pausa (${pending} ${pending === 1 ? "pendiente" : "pendientes"})`,
      ocrPendingShort: (pending: number) => `(${pending} pend.)`,
      resumeOcr: "Reanudar OCR",
      pauseOcr: "Pausar OCR",
      rescanFolders: "Reescanear carpetas",
      ready: "Listo",
    },
    settings: {
      title: "Ajustes de Lupa",
      closeAria: "Cerrar ajustes",
      loading: "Cargando configuración…",
      languageLabel: "Idioma",
      languageHint:
        "Inglés es el idioma principal. Cambia a español cuando quieras.",
      languageEnglish: "English",
      languageSpanish: "Español",
      watchedFolders: "Carpetas vigiladas",
      noFoldersConfigured:
        "No hay carpetas configuradas. Añade al menos una ruta.",
      removeFolderTitle: "Quitar carpeta",
      removeFolderAria: (dir: string) => `Quitar ${dir}`,
      folderPlaceholder: "Ej: C:\\Users\\Usuario\\Proyectos",
      addButton: "Añadir",
      excludedDirsLabel: "Carpetas excluidas (separadas por coma)",
      excludedExtsLabel: "Extensiones excluidas (separadas por coma)",
      maxTextLabel: "Máx. texto (MB)",
      maxOcrLabel: "Máx. OCR (MB)",
      ocrThreadsLabel: "Hilos OCR",
      globalShortcutLabel: "Atajo global",
      errMaxText: "El tamaño máximo de texto debe ser mayor que 0 MB.",
      errMaxOcr: "El tamaño máximo para OCR debe ser mayor que 0 MB.",
      previewSavedMsg: "Vista previa: configuración aplicada en memoria.",
      savedMsg: "Ajustes guardados y aplicados correctamente.",
      quitApp: "Salir de Lupa",
      closeButton: "Cerrar",
      saveChanges: "Guardar cambios",
    },
  },
};

export interface LanguageContextValue {
  language: Language;
  t: Translations;
  setLanguage: (next: Language) => void;
  changeLanguageAndPersist: (next: Language) => Promise<void>;
}

const LanguageContext = createContext<LanguageContextValue | null>(null);

function readStoredLanguage(): Language {
  if (typeof window === "undefined") return DEFAULT_LANGUAGE;
  try {
    return normalizeLanguage(window.localStorage.getItem(LANGUAGE_STORAGE_KEY));
  } catch {
    return DEFAULT_LANGUAGE;
  }
}

function writeStoredLanguage(lang: Language): void {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(LANGUAGE_STORAGE_KEY, lang);
  } catch {
    // Ignore storage errors in restricted contexts
  }
}

export function LanguageProvider({ children }: { children: ReactNode }) {
  const [language, setLanguageState] = useState<Language>(readStoredLanguage);

  useEffect(() => {
    if (typeof document !== "undefined") {
      document.documentElement.lang = language;
    }
    writeStoredLanguage(language);
  }, [language]);

  useEffect(() => {
    if (!isTauri()) return;

    let cancelled = false;
    void invoke<AppConfig>("get_config")
      .then((cfg) => {
        if (!cancelled) {
          setLanguageState(normalizeLanguage(cfg.language));
        }
      })
      .catch(() => {
        // Keep stored/default language if config fetch fails
      });

    return () => {
      cancelled = true;
    };
  }, []);

  const setLanguage = useCallback((next: Language) => {
    setLanguageState(normalizeLanguage(next));
  }, []);

  const changeLanguageAndPersist = useCallback(async (next: Language) => {
    const normalized = normalizeLanguage(next);
    setLanguageState(normalized);
    writeStoredLanguage(normalized);

    if (!isTauri()) return;
    try {
      const cfg = await invoke<AppConfig>("get_config");
      await invoke<AppConfig>("update_config", {
        newConfig: { ...cfg, language: normalized },
      });
    } catch {
      // Keep UI responsive if background persistence fails
    }
  }, []);

  const value = useMemo<LanguageContextValue>(
    () => ({
      language,
      t: TRANSLATIONS[language],
      setLanguage,
      changeLanguageAndPersist,
    }),
    [language, setLanguage, changeLanguageAndPersist],
  );

  return (
    <LanguageContext.Provider value={value}>
      {children}
    </LanguageContext.Provider>
  );
}

export function useLanguage(): LanguageContextValue {
  const ctx = useContext(LanguageContext);
  if (!ctx) {
    throw new Error("useLanguage must be used within a LanguageProvider");
  }
  return ctx;
}
