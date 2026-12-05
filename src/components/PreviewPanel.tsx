import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  AlertCircle,
  Check,
  Copy,
  ExternalLink,
  Eye,
  FolderOpen,
  Loader2,
} from "lucide-react";
import type {
  FilePreview,
  ImagePreview,
  SearchResult,
} from "../types/search";
import {
  extractErrorMessage,
  formatBytes,
  formatRelativeTime,
  isPreviewableImageExt,
  isTauri,
  layerBadgeInfo,
} from "../utils/format";

export interface PreviewPanelProps {
  selected: SearchResult | null;
  onOpen: (id: number) => void;
  onReveal: (id: number) => void;
}

const PREVIEW_MAX_CHARS = 12000;

export function PreviewPanel({
  selected,
  onOpen,
  onReveal,
}: PreviewPanelProps) {
  const [textPreview, setTextPreview] = useState<FilePreview | null>(null);
  const [imagePreview, setImagePreview] = useState<ImagePreview | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  const selectedId = selected?.id ?? null;
  const selectedExt = selected?.ext ?? "";

  useEffect(() => {
    setCopied(false);
  }, [selectedId]);

  useEffect(() => {
    if (selectedId === null) {
      setTextPreview(null);
      setImagePreview(null);
      setIsLoading(false);
      setError(null);
      return;
    }

    if (!isTauri()) {
      setTextPreview(null);
      setImagePreview(null);
      setIsLoading(false);
      setError(null);
      return;
    }

    let cancelled = false;
    setIsLoading(true);
    setError(null);
    setTextPreview(null);
    setImagePreview(null);

    const loadPreview = async () => {
      try {
        const wantImage = isPreviewableImageExt(selectedExt);
        const textPromise = invoke<FilePreview | null>("get_file_preview", {
          id: selectedId,
          maxChars: PREVIEW_MAX_CHARS,
        });
        const imagePromise = wantImage
          ? invoke<ImagePreview>("read_image_preview", { id: selectedId }).catch(
              () => null,
            )
          : Promise.resolve(null);

        const [textRes, imageRes] = await Promise.all([
          textPromise,
          imagePromise,
        ]);

        if (!cancelled) {
          setTextPreview(textRes);
          setImagePreview(imageRes);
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

    void loadPreview();

    return () => {
      cancelled = true;
    };
  }, [selectedId, selectedExt]);

  const handleCopyPath = async () => {
    if (!selected) return;
    try {
      await navigator.clipboard.writeText(selected.path);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      // Clipboard may be unavailable in restricted contexts
    }
  };

  if (!selected) {
    return (
      <section
        aria-label="Vista previa"
        className="flex flex-1 flex-col items-center justify-center bg-zinc-950/30 p-6 text-center text-zinc-500"
      >
        <div className="flex h-11 w-11 items-center justify-center rounded-xl border border-zinc-800/80 bg-zinc-900/60 text-zinc-600">
          <Eye className="h-5 w-5" />
        </div>
        <p className="mt-3 text-sm text-zinc-400">
          Selecciona un resultado para ver la vista previa
        </p>
      </section>
    );
  }

  const badge = layerBadgeInfo(selected.layer_status);
  const effectiveLayerStatus =
    textPreview?.layer_status ?? selected.layer_status;

  return (
    <section
      aria-label="Vista previa"
      className="flex min-w-0 flex-1 flex-col overflow-hidden bg-zinc-950/30"
    >
      {/* Header */}
      <div className="shrink-0 border-b border-zinc-800/80 bg-zinc-900/35 px-4 py-3">
        <div className="flex items-start justify-between gap-3">
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2">
              <h2 className="truncate text-sm font-semibold text-zinc-100">
                {selected.name}
              </h2>
              <span
                className={`shrink-0 rounded border px-1.5 py-0.5 text-[10px] font-medium ${badge.className}`}
              >
                {badge.label}
              </span>
            </div>

            <div className="mt-1 flex flex-wrap items-center gap-2 text-[11px] text-zinc-400">
              <span>{formatBytes(selected.size_bytes)}</span>
              <span className="text-zinc-600">•</span>
              <span>{formatRelativeTime(selected.mtime_secs)}</span>
              {selected.ext && (
                <>
                  <span className="text-zinc-600">•</span>
                  <span className="uppercase text-zinc-500">
                    .{selected.ext}
                  </span>
                </>
              )}
            </div>
          </div>

          {/* Primary actions */}
          <div className="flex shrink-0 items-center gap-1.5">
            <button
              type="button"
              onClick={() => onOpen(selected.id)}
              title="Abrir archivo (Enter)"
              className="flex items-center gap-1.5 rounded-lg border border-amber-500/40 bg-amber-500/15 px-2.5 py-1 text-xs font-medium text-amber-200 transition-colors hover:bg-amber-500/25"
            >
              <ExternalLink className="h-3.5 w-3.5" />
              <span>Abrir</span>
            </button>
            <button
              type="button"
              onClick={() => onReveal(selected.id)}
              title="Mostrar en carpeta (Ctrl+Enter)"
              className="flex items-center gap-1.5 rounded-lg border border-zinc-700/80 bg-zinc-800/80 px-2.5 py-1 text-xs font-medium text-zinc-200 transition-colors hover:border-zinc-600 hover:bg-zinc-700/80"
            >
              <FolderOpen className="h-3.5 w-3.5" />
              <span>Carpeta</span>
            </button>
          </div>
        </div>

        {/* Exact path + Copy */}
        <div className="mt-2 flex items-center gap-1.5 rounded-lg border border-zinc-800/80 bg-zinc-950/70 px-2.5 py-1">
          <span className="select-text min-w-0 flex-1 truncate font-mono text-[11px] text-zinc-400">
            {selected.path}
          </span>
          <button
            type="button"
            onClick={handleCopyPath}
            title="Copiar ruta completa"
            aria-label="Copiar ruta"
            className="flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[10px] text-zinc-400 transition-colors hover:bg-zinc-800 hover:text-zinc-100"
          >
            {copied ? (
              <>
                <Check className="h-3 w-3 text-emerald-400" />
                <span className="text-emerald-300">Copiado</span>
              </>
            ) : (
              <>
                <Copy className="h-3 w-3" />
                <span>Copiar</span>
              </>
            )}
          </button>
        </div>
      </div>

      {/* Body */}
      <div className="flex-1 overflow-y-auto p-4">
        {!isTauri() ? (
          <div className="rounded-xl border border-zinc-800 bg-zinc-900/50 p-4 text-xs text-zinc-400">
            La vista previa completa de archivos e imágenes requiere ejecutar
            Lupa dentro de la aplicación de escritorio Tauri.
          </div>
        ) : isLoading ? (
          <div className="flex h-full items-center justify-center gap-2 text-xs text-zinc-400">
            <Loader2 className="h-4 w-4 animate-spin text-amber-400" />
            <span>Cargando vista previa…</span>
          </div>
        ) : error ? (
          <div className="flex items-start gap-2 rounded-lg border border-rose-500/30 bg-rose-500/10 p-3 text-xs text-rose-300">
            <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" />
            <span>{error}</span>
          </div>
        ) : imagePreview ? (
          <div className="space-y-3">
            <img
              src={imagePreview.data_url}
              alt={selected.name}
              className="max-h-56 w-full rounded-lg border border-zinc-800 bg-zinc-950 object-contain p-1"
            />
            <div className="rounded-xl border border-zinc-800/80 bg-zinc-900/40 p-3">
              <div className="mb-2 flex items-center justify-between">
                <h3 className="text-[11px] font-semibold uppercase tracking-wider text-zinc-400">
                  Texto OCR extraído
                </h3>
                {textPreview?.truncated && (
                  <span className="text-[10px] text-amber-300/80">
                    Vista previa limitada a 12 000 caracteres
                  </span>
                )}
              </div>
              {textPreview && textPreview.content.trim().length > 0 ? (
                <pre className="select-text whitespace-pre-wrap break-words font-mono text-xs leading-relaxed text-zinc-200">
                  {textPreview.content}
                </pre>
              ) : effectiveLayerStatus === 1 ? (
                <p className="text-xs italic text-zinc-500">
                  Pendiente en cola OCR LIFO...
                </p>
              ) : effectiveLayerStatus === -1 ? (
                <p className="text-xs italic text-rose-400/80">
                  No se pudo extraer texto
                </p>
              ) : (
                <p className="text-xs italic text-zinc-500">
                  No se detectó texto en esta imagen.
                </p>
              )}
            </div>
          </div>
        ) : textPreview ? (
          <div className="space-y-2.5">
            {textPreview.truncated && (
              <div className="rounded-lg border border-amber-500/25 bg-amber-500/10 px-3 py-1.5 text-[11px] text-amber-200">
                Vista previa limitada a 12 000 caracteres (
                {textPreview.total_chars.toLocaleString("es-ES")} en total).
              </div>
            )}

            {textPreview.content.trim().length > 0 ? (
              <pre className="select-text whitespace-pre-wrap break-words font-mono text-xs leading-relaxed text-zinc-200">
                {textPreview.content}
              </pre>
            ) : effectiveLayerStatus === 1 ? (
              <div className="rounded-xl border border-zinc-800 bg-zinc-900/40 p-4 text-xs text-zinc-400">
                Solo metadatos indexados. Este archivo aún no tiene contenido
                de texto extraído o está pendiente de procesamiento.
              </div>
            ) : effectiveLayerStatus === -1 ? (
              <div className="rounded-xl border border-rose-500/20 bg-rose-500/5 p-4 text-xs text-rose-300/90">
                No se pudo extraer texto de este archivo.
              </div>
            ) : (
              <div className="rounded-xl border border-zinc-800 bg-zinc-900/40 p-4 text-xs text-zinc-500">
                Este archivo no contiene texto legible.
              </div>
            )}
          </div>
        ) : (
          <div className="rounded-xl border border-zinc-800 bg-zinc-900/40 p-4 text-xs text-zinc-500">
            No hay vista previa disponible para este archivo.
          </div>
        )}
      </div>
    </section>
  );
}
