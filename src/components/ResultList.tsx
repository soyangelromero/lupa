import { useCallback } from "react";
import {
  AlertCircle,
  File,
  FileCode,
  FileSpreadsheet,
  FileText,
  Image as ImageIcon,
  Keyboard,
  SearchX,
  Sparkles,
} from "lucide-react";
import type { IndexStats, SearchResult } from "../types/search";
import {
  formatBytes,
  formatRelativeTime,
  layerBadgeInfo,
  splitMarkedSnippet,
} from "../utils/format";

export interface ResultListProps {
  results: SearchResult[];
  selectedIndex: number;
  query: string;
  extFilter: string | null;
  stats: IndexStats | null;
  error: string | null;
  onSelect: (index: number) => void;
  onOpen: (index: number) => void;
}

const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "webp", "bmp", "gif", "tiff", "tif"]);
const CODE_EXTS = new Set([
  "ts",
  "tsx",
  "js",
  "jsx",
  "rs",
  "py",
  "go",
  "java",
  "c",
  "cpp",
  "h",
  "hpp",
  "cs",
  "rb",
  "php",
  "sh",
  "bash",
  "ps1",
  "sql",
  "json",
  "toml",
  "yaml",
  "yml",
  "xml",
  "html",
  "css",
  "scss",
]);
const SHEET_EXTS = new Set(["csv", "tsv", "xlsx", "xls", "ods"]);
const DOC_EXTS = new Set(["pdf", "docx", "doc", "txt", "md", "markdown", "rtf", "odt", "log"]);

function renderFileIcon(ext: string) {
  const normalized = ext.toLowerCase().replace(/^\./, "");
  if (IMAGE_EXTS.has(normalized)) {
    return <ImageIcon className="h-4 w-4 text-sky-400" />;
  }
  if (CODE_EXTS.has(normalized)) {
    return <FileCode className="h-4 w-4 text-emerald-400" />;
  }
  if (SHEET_EXTS.has(normalized)) {
    return <FileSpreadsheet className="h-4 w-4 text-lime-400" />;
  }
  if (DOC_EXTS.has(normalized)) {
    return <FileText className="h-4 w-4 text-amber-300" />;
  }
  return <File className="h-4 w-4 text-zinc-400" />;
}

function renderMarkedText(snippet: string) {
  const segments = splitMarkedSnippet(snippet);
  return segments.map((seg, idx) =>
    seg.highlighted ? (
      <mark
        key={idx}
        className="rounded bg-amber-500/25 px-0.5 text-amber-200"
      >
        {seg.text}
      </mark>
    ) : (
      <span key={idx}>{seg.text}</span>
    ),
  );
}

const SHORTCUTS: Array<{ keys: string; desc: string }> = [
  { keys: "Alt+Espacio", desc: "Mostrar u ocultar Lupa" },
  { keys: "↑ / ↓", desc: "Navegar entre resultados" },
  { keys: "Enter", desc: "Abrir archivo seleccionado" },
  { keys: "Ctrl+Enter", desc: "Mostrar en carpeta" },
  { keys: "ext:pdf", desc: "Filtrar por extensión" },
  { keys: "Ctrl+,", desc: "Abrir ajustes" },
];

export function ResultList({
  results,
  selectedIndex,
  query,
  extFilter,
  stats,
  error,
  onSelect,
  onOpen,
}: ResultListProps) {
  const hasActiveSearch = Boolean(query.trim() || extFilter);

  const activeRowRef = useCallback(
    (el: HTMLButtonElement | null) => {
      if (el) {
        el.scrollIntoView({ block: "nearest" });
      }
    },
    // Re-run only when selection or results change so polling doesn't hijack manual scroll
    [selectedIndex, results],
  );

  return (
    <section
      aria-label="Resultados de búsqueda"
      className="flex w-[46%] min-w-[340px] shrink-0 flex-col overflow-y-auto border-r border-zinc-800/80 bg-zinc-950/60"
    >
      {error && (
        <div className="m-2.5 flex items-start gap-2 rounded-lg border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-300">
          <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span className="break-words">{error}</span>
        </div>
      )}

      {!hasActiveSearch ? (
        <div className="flex flex-1 flex-col justify-between p-4">
          <div className="rounded-xl border border-zinc-800/80 bg-zinc-900/50 p-4">
            <div className="flex items-center gap-2 text-zinc-200">
              <Sparkles className="h-4 w-4 text-amber-400" />
              <h2 className="text-sm font-semibold">
                Búsqueda instantánea local
              </h2>
            </div>
            <p className="mt-1.5 text-xs leading-relaxed text-zinc-400">
              Escribe para buscar por nombre de archivo, contenido de documentos,
              código fuente o texto extraído con OCR.
            </p>

            <div className="mt-4 border-t border-zinc-800/80 pt-3">
              <div className="mb-2 flex items-center gap-1.5 text-[11px] font-medium uppercase tracking-wider text-zinc-500">
                <Keyboard className="h-3.5 w-3.5" />
                <span>Atajos rápidos</span>
              </div>
              <div className="grid grid-cols-1 gap-1.5">
                {SHORTCUTS.map((sc) => (
                  <div
                    key={sc.keys}
                    className="flex items-center justify-between gap-2 text-xs"
                  >
                    <span className="text-zinc-400">{sc.desc}</span>
                    <kbd className="shrink-0 rounded border border-zinc-700/80 bg-zinc-800/90 px-1.5 py-0.5 font-mono text-[10px] text-zinc-200">
                      {sc.keys}
                    </kbd>
                  </div>
                ))}
              </div>
            </div>
          </div>

          <div className="mt-3 rounded-lg border border-zinc-800/60 bg-zinc-900/30 px-3 py-2 text-[11px] text-zinc-400">
            {stats ? (
              <div className="flex items-center justify-between">
                <span>Índice local listo</span>
                <span className="font-medium text-zinc-200">
                  {stats.total_files.toLocaleString("es-ES")} archivos
                </span>
              </div>
            ) : (
              <span>Esperando estadísticas del índice…</span>
            )}
          </div>
        </div>
      ) : results.length === 0 && !error ? (
        <div className="flex flex-1 flex-col items-center justify-center px-6 py-10 text-center">
          <div className="flex h-10 w-10 items-center justify-center rounded-full border border-zinc-800 bg-zinc-900 text-zinc-500">
            <SearchX className="h-5 w-5" />
          </div>
          <p className="mt-3 text-sm font-medium text-zinc-300">
            Sin resultados
          </p>
          <p className="mt-1 text-xs text-zinc-500">
            {query.trim()
              ? `No hay coincidencias para «${query.trim()}»`
              : "No hay archivos con este filtro"}
            {extFilter ? ` en .${extFilter}` : ""}.
          </p>
        </div>
      ) : (
        <div className="divide-y divide-zinc-800/50 py-1">
          {results.map((item, idx) => {
            const active = idx === selectedIndex;
            const badge = layerBadgeInfo(item.layer_status);
            return (
              <button
                key={item.id}
                ref={active ? activeRowRef : undefined}
                type="button"
                onClick={() => onSelect(idx)}
                onDoubleClick={() => onOpen(idx)}
                className={`flex w-full items-start gap-2.5 px-3 py-2.5 text-left transition-colors ${
                  active
                    ? "border-l-2 border-l-amber-400 bg-zinc-800/80"
                    : "border-l-2 border-l-transparent hover:bg-zinc-900/80"
                }`}
              >
                <div className="mt-0.5 flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border border-zinc-800 bg-zinc-900">
                  {renderFileIcon(item.ext)}
                </div>

                <div className="min-w-0 flex-1">
                  <div className="flex items-center justify-between gap-2">
                    <div className="truncate text-[13px] font-medium text-zinc-100">
                      {renderMarkedText(item.name_snippet || item.name)}
                    </div>
                    <span
                      className={`shrink-0 rounded border px-1.5 py-0.5 text-[10px] font-medium ${badge.className}`}
                    >
                      {badge.label}
                    </span>
                  </div>

                  <div className="mt-0.5 flex items-center gap-1.5 text-[11px] text-zinc-500">
                    <span className="min-w-0 flex-1 truncate">
                      {item.parent_dir}
                    </span>
                    <span className="shrink-0 text-zinc-600">•</span>
                    <span className="shrink-0">
                      {formatBytes(item.size_bytes)}
                    </span>
                    <span className="shrink-0 text-zinc-600">•</span>
                    <span className="shrink-0">
                      {formatRelativeTime(item.mtime_secs)}
                    </span>
                  </div>

                  {item.content_snippet && (
                    <p className="mt-1 line-clamp-2 text-[11.5px] leading-snug text-zinc-300">
                      {renderMarkedText(item.content_snippet)}
                    </p>
                  )}
                </div>
              </button>
            );
          })}
        </div>
      )}
    </section>
  );
}
