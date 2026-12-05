import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  AlertCircle,
  CheckCircle2,
  Languages,
  Loader2,
  Plus,
  Power,
  Settings,
  Trash2,
  X,
} from "lucide-react";
import type { AppConfig, AppLanguage } from "../types/search";
import { normalizeLanguage, useLanguage } from "../i18n";
import { extractErrorMessage, isTauri } from "../utils/format";

export interface SettingsModalProps {
  isOpen: boolean;
  onClose: () => void;
  onSaved: () => void;
}

const BYTES_PER_MB = 1024 * 1024;

const SAMPLE_CONFIG: AppConfig = {
  watch_dirs: ["C:\\Users\\User\\Documents", "C:\\Users\\User\\Desktop"],
  excluded_dirs: ["node_modules", ".git", "target", "AppData", "dist", "build"],
  excluded_extensions: ["exe", "dll", "zip", "mp4", "mp3", "iso"],
  max_text_file_bytes: 20 * BYTES_PER_MB,
  max_ocr_file_bytes: 25 * BYTES_PER_MB,
  shortcut: "Alt+Space",
  ocr_concurrency: 1,
  language: "en",
};

function parseCommaList(raw: string, stripLeadingDot = false): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const part of raw.split(",")) {
    let cleaned = part.trim();
    if (stripLeadingDot) {
      cleaned = cleaned.replace(/^\.+/, "").toLowerCase();
    }
    if (cleaned.length > 0 && !seen.has(cleaned)) {
      seen.add(cleaned);
      out.push(cleaned);
    }
  }
  return out;
}

export function SettingsModal({
  isOpen,
  onClose,
  onSaved,
}: SettingsModalProps) {
  const { language, t, setLanguage, changeLanguageAndPersist } = useLanguage();

  const [selectedLanguage, setSelectedLanguage] =
    useState<AppLanguage>(language);
  const [watchDirs, setWatchDirs] = useState<string[]>([]);
  const [newWatchDir, setNewWatchDir] = useState("");
  const [excludedDirsText, setExcludedDirsText] = useState("");
  const [excludedExtsText, setExcludedExtsText] = useState("");
  const [maxTextMb, setMaxTextMb] = useState("20");
  const [maxOcrMb, setMaxOcrMb] = useState("25");
  const [ocrConcurrency, setOcrConcurrency] = useState<number>(1);
  const [shortcut, setShortcut] = useState("Alt+Space");

  const [isLoading, setIsLoading] = useState(false);
  const [isSaving, setIsSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);

  const applyConfig = (cfg: AppConfig, fallbackLanguage: AppLanguage) => {
    const resolvedLang = cfg.language
      ? normalizeLanguage(cfg.language)
      : fallbackLanguage;
    setSelectedLanguage(resolvedLang);
    setWatchDirs(cfg.watch_dirs);
    setExcludedDirsText(cfg.excluded_dirs.join(", "));
    setExcludedExtsText(cfg.excluded_extensions.join(", "));
    setMaxTextMb(
      String(Math.max(1, Math.round(cfg.max_text_file_bytes / BYTES_PER_MB))),
    );
    setMaxOcrMb(
      String(Math.max(1, Math.round(cfg.max_ocr_file_bytes / BYTES_PER_MB))),
    );
    setOcrConcurrency(Math.min(4, Math.max(1, cfg.ocr_concurrency || 1)));
    setShortcut(cfg.shortcut || "Alt+Space");
  };

  useEffect(() => {
    if (!isOpen) return;

    setError(null);
    setStatusMessage(null);
    setNewWatchDir("");

    if (!isTauri()) {
      applyConfig({ ...SAMPLE_CONFIG, language }, language);
      setIsLoading(false);
      return;
    }

    let cancelled = false;
    setIsLoading(true);

    const load = async () => {
      try {
        const cfg = await invoke<AppConfig>("get_config");
        if (!cancelled) {
          applyConfig(cfg, language);
        }
      } catch (err) {
        if (!cancelled) {
          setError(extractErrorMessage(err));
        }
      } finally {
        if (!cancelled) {
          setIsLoading(false);
        }
      }
    };

    void load();

    return () => {
      cancelled = true;
    };
  }, [isOpen]);

  if (!isOpen) return null;

  const handleSelectLanguage = (next: AppLanguage) => {
    setSelectedLanguage(next);
    void changeLanguageAndPersist(next);
    setStatusMessage(null);
  };

  const handleAddWatchDir = () => {
    const trimmed = newWatchDir.trim();
    if (!trimmed) return;
    if (!watchDirs.includes(trimmed)) {
      setWatchDirs((prev) => [...prev, trimmed]);
    }
    setNewWatchDir("");
    setStatusMessage(null);
  };

  const handleRemoveWatchDir = (dir: string) => {
    setWatchDirs((prev) => prev.filter((item) => item !== dir));
    setStatusMessage(null);
  };

  const handleSave = async () => {
    setError(null);
    setStatusMessage(null);

    const parsedTextMb = Number(maxTextMb);
    const parsedOcrMb = Number(maxOcrMb);
    if (!Number.isFinite(parsedTextMb) || parsedTextMb <= 0) {
      setError(t.settings.errMaxText);
      return;
    }
    if (!Number.isFinite(parsedOcrMb) || parsedOcrMb <= 0) {
      setError(t.settings.errMaxOcr);
      return;
    }

    const trimmedShortcut = shortcut.trim() || "Alt+Space";
    const newConfig: AppConfig = {
      watch_dirs: watchDirs,
      excluded_dirs: parseCommaList(excludedDirsText),
      excluded_extensions: parseCommaList(excludedExtsText, true),
      max_text_file_bytes: Math.round(parsedTextMb * BYTES_PER_MB),
      max_ocr_file_bytes: Math.round(parsedOcrMb * BYTES_PER_MB),
      shortcut: trimmedShortcut,
      ocr_concurrency: Math.min(4, Math.max(1, ocrConcurrency)),
      language: selectedLanguage,
    };

    if (!isTauri()) {
      applyConfig(newConfig, selectedLanguage);
      setLanguage(selectedLanguage);
      setStatusMessage(t.settings.previewSavedMsg);
      onSaved();
      return;
    }

    setIsSaving(true);
    try {
      const saved = await invoke<AppConfig>("update_config", { newConfig });
      applyConfig(saved, selectedLanguage);
      setLanguage(normalizeLanguage(saved.language));
      setStatusMessage(t.settings.savedMsg);
      onSaved();
    } catch (err) {
      setError(extractErrorMessage(err));
    } finally {
      setIsSaving(false);
    }
  };

  const handleQuitApp = async () => {
    if (!isTauri()) {
      onClose();
      return;
    }
    try {
      await invoke("quit_app");
    } catch (err) {
      setError(extractErrorMessage(err));
    }
  };

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="settings-modal-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="flex max-h-[520px] w-full max-w-[660px] flex-col overflow-hidden rounded-2xl border border-zinc-800 bg-zinc-950 shadow-2xl">
        {/* Modal header */}
        <div className="flex shrink-0 items-center justify-between border-b border-zinc-800/80 px-4 py-3">
          <div className="flex items-center gap-2">
            <Settings className="h-4 w-4 text-amber-400" />
            <h2
              id="settings-modal-title"
              className="text-sm font-semibold text-zinc-100"
            >
              {t.settings.title}
            </h2>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={t.settings.closeAria}
            className="flex h-7 w-7 items-center justify-center rounded-lg text-zinc-400 transition-colors hover:bg-zinc-800 hover:text-zinc-100"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Modal body */}
        <div className="flex-1 space-y-4 overflow-y-auto px-4 py-3.5 text-xs">
          {isLoading ? (
            <div className="flex items-center justify-center gap-2 py-12 text-zinc-400">
              <Loader2 className="h-4 w-4 animate-spin text-amber-400" />
              <span>{t.settings.loading}</span>
            </div>
          ) : (
            <>
              {/* Language selector */}
              <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-zinc-900/40 px-3 py-2.5">
                <div className="flex items-start gap-2">
                  <Languages className="mt-0.5 h-4 w-4 shrink-0 text-amber-400" />
                  <div>
                    <div className="font-medium text-zinc-200">
                      {t.settings.languageLabel}
                    </div>
                    <p className="mt-0.5 text-[11px] text-zinc-400">
                      {t.settings.languageHint}
                    </p>
                  </div>
                </div>

                <div className="inline-flex shrink-0 rounded-lg border border-zinc-800 bg-zinc-950/90 p-0.5">
                  <button
                    type="button"
                    onClick={() => handleSelectLanguage("en")}
                    className={`rounded-md px-2.5 py-1 text-[11px] font-medium transition-colors ${
                      selectedLanguage === "en"
                        ? "bg-amber-500/20 text-amber-200"
                        : "text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    {t.settings.languageEnglish}
                  </button>
                  <button
                    type="button"
                    onClick={() => handleSelectLanguage("es")}
                    className={`rounded-md px-2.5 py-1 text-[11px] font-medium transition-colors ${
                      selectedLanguage === "es"
                        ? "bg-amber-500/20 text-amber-200"
                        : "text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    {t.settings.languageSpanish}
                  </button>
                </div>
              </div>

              {/* Watch directories */}
              <div>
                <label className="mb-1.5 block font-medium text-zinc-200">
                  {t.settings.watchedFolders}
                </label>
                <div className="space-y-1.5">
                  {watchDirs.length === 0 ? (
                    <div className="rounded-lg border border-dashed border-zinc-800 px-3 py-2 text-zinc-500">
                      {t.settings.noFoldersConfigured}
                    </div>
                  ) : (
                    watchDirs.map((dir) => (
                      <div
                        key={dir}
                        className="flex items-center justify-between gap-2 rounded-lg border border-zinc-800 bg-zinc-900/70 px-2.5 py-1.5"
                      >
                        <span className="select-text truncate font-mono text-[11px] text-zinc-200">
                          {dir}
                        </span>
                        <button
                          type="button"
                          onClick={() => handleRemoveWatchDir(dir)}
                          title={t.settings.removeFolderTitle}
                          aria-label={t.settings.removeFolderAria(dir)}
                          className="shrink-0 rounded p-1 text-zinc-500 transition-colors hover:bg-zinc-800 hover:text-rose-400"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </div>
                    ))
                  )}
                </div>

                <div className="mt-2 flex items-center gap-2">
                  <input
                    type="text"
                    value={newWatchDir}
                    onChange={(e) => setNewWatchDir(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        e.preventDefault();
                        handleAddWatchDir();
                      }
                    }}
                    placeholder={t.settings.folderPlaceholder}
                    className="min-w-0 flex-1 rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 font-mono text-[11px] text-zinc-100 placeholder-zinc-500 outline-none focus:border-amber-500/50"
                  />
                  <button
                    type="button"
                    onClick={handleAddWatchDir}
                    className="flex shrink-0 items-center gap-1 rounded-lg border border-zinc-700 bg-zinc-800 px-2.5 py-1.5 font-medium text-zinc-200 transition-colors hover:border-zinc-600 hover:bg-zinc-700"
                  >
                    <Plus className="h-3.5 w-3.5" />
                    <span>{t.settings.addButton}</span>
                  </button>
                </div>
              </div>

              {/* Excluded dirs & extensions */}
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div>
                  <label
                    htmlFor="excluded-dirs-input"
                    className="mb-1 block font-medium text-zinc-200"
                  >
                    {t.settings.excludedDirsLabel}
                  </label>
                  <input
                    id="excluded-dirs-input"
                    type="text"
                    value={excludedDirsText}
                    onChange={(e) => setExcludedDirsText(e.target.value)}
                    placeholder="node_modules, .git, target"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 font-mono text-[11px] text-zinc-100 placeholder-zinc-500 outline-none focus:border-amber-500/50"
                  />
                </div>

                <div>
                  <label
                    htmlFor="excluded-exts-input"
                    className="mb-1 block font-medium text-zinc-200"
                  >
                    {t.settings.excludedExtsLabel}
                  </label>
                  <input
                    id="excluded-exts-input"
                    type="text"
                    value={excludedExtsText}
                    onChange={(e) => setExcludedExtsText(e.target.value)}
                    placeholder="exe, dll, zip, mp4"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 font-mono text-[11px] text-zinc-100 placeholder-zinc-500 outline-none focus:border-amber-500/50"
                  />
                </div>
              </div>

              {/* Limits, OCR concurrency & shortcut */}
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
                <div>
                  <label
                    htmlFor="max-text-mb"
                    className="mb-1 block font-medium text-zinc-200"
                  >
                    {t.settings.maxTextLabel}
                  </label>
                  <input
                    id="max-text-mb"
                    type="number"
                    min={1}
                    max={500}
                    value={maxTextMb}
                    onChange={(e) => setMaxTextMb(e.target.value)}
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-zinc-100 outline-none focus:border-amber-500/50"
                  />
                </div>

                <div>
                  <label
                    htmlFor="max-ocr-mb"
                    className="mb-1 block font-medium text-zinc-200"
                  >
                    {t.settings.maxOcrLabel}
                  </label>
                  <input
                    id="max-ocr-mb"
                    type="number"
                    min={1}
                    max={500}
                    value={maxOcrMb}
                    onChange={(e) => setMaxOcrMb(e.target.value)}
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-zinc-100 outline-none focus:border-amber-500/50"
                  />
                </div>

                <div>
                  <span className="mb-1 block font-medium text-zinc-200">
                    {t.settings.ocrThreadsLabel}
                  </span>
                  <div className="grid grid-cols-4 gap-1">
                    {[1, 2, 3, 4].map((n) => (
                      <button
                        key={n}
                        type="button"
                        onClick={() => setOcrConcurrency(n)}
                        className={`rounded-lg border py-1.5 font-medium transition-colors ${
                          ocrConcurrency === n
                            ? "border-amber-500/50 bg-amber-500/20 text-amber-200"
                            : "border-zinc-800 bg-zinc-900 text-zinc-400 hover:border-zinc-700 hover:text-zinc-200"
                        }`}
                      >
                        {n}
                      </button>
                    ))}
                  </div>
                </div>

                <div>
                  <label
                    htmlFor="shortcut-input"
                    className="mb-1 block font-medium text-zinc-200"
                  >
                    {t.settings.globalShortcutLabel}
                  </label>
                  <input
                    id="shortcut-input"
                    type="text"
                    value={shortcut}
                    onChange={(e) => setShortcut(e.target.value)}
                    placeholder="Alt+Space"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 font-mono text-[11px] text-zinc-100 placeholder-zinc-500 outline-none focus:border-amber-500/50"
                  />
                </div>
              </div>

              {error && (
                <div className="flex items-start gap-2 rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-rose-300">
                  <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
                  <span>{error}</span>
                </div>
              )}

              {statusMessage && (
                <div className="flex items-start gap-2 rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-3 py-2 text-emerald-300">
                  <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" />
                  <span>{statusMessage}</span>
                </div>
              )}
            </>
          )}
        </div>

        {/* Modal footer */}
        <div className="flex shrink-0 items-center justify-between border-t border-zinc-800/80 bg-zinc-900/40 px-4 py-2.5">
          <button
            type="button"
            onClick={handleQuitApp}
            className="flex items-center gap-1.5 rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-1.5 text-xs font-medium text-rose-300 transition-colors hover:bg-rose-500/20"
          >
            <Power className="h-3.5 w-3.5" />
            <span>{t.settings.quitApp}</span>
          </button>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onClose}
              className="rounded-lg border border-zinc-700/80 bg-zinc-800/80 px-3 py-1.5 text-xs font-medium text-zinc-300 transition-colors hover:bg-zinc-700/80 hover:text-zinc-100"
            >
              {t.settings.closeButton}
            </button>
            <button
              type="button"
              onClick={handleSave}
              disabled={isLoading || isSaving}
              className="flex items-center gap-1.5 rounded-lg border border-amber-500/40 bg-amber-500/20 px-3.5 py-1.5 text-xs font-semibold text-amber-200 transition-colors hover:bg-amber-500/30 disabled:opacity-50"
            >
              {isSaving && <Loader2 className="h-3.5 w-3.5 animate-spin" />}
              <span>{t.settings.saveChanges}</span>
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
