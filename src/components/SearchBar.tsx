import type { RefObject } from "react";
import { Loader2, Minus, Search, Settings, X } from "lucide-react";

export interface SearchBarProps {
  query: string;
  onQueryChange: (value: string) => void;
  extFilter: string | null;
  onExtFilterChange: (ext: string | null) => void;
  isLoading: boolean;
  inputRef: RefObject<HTMLInputElement | null>;
  onOpenSettings: () => void;
  onHideWindow: () => void;
}

const EXT_FILTERS: Array<{ label: string; value: string | null }> = [
  { label: "Todos", value: null },
  { label: "PDF", value: "pdf" },
  { label: "DOCX", value: "docx" },
  { label: "PNG", value: "png" },
  { label: "JPG", value: "jpg" },
  { label: "TXT", value: "txt" },
  { label: "MD", value: "md" },
];

export function SearchBar({
  query,
  onQueryChange,
  extFilter,
  onExtFilterChange,
  isLoading,
  inputRef,
  onOpenSettings,
  onHideWindow,
}: SearchBarProps) {
  const handleClear = () => {
    onQueryChange("");
    inputRef.current?.focus();
  };

  return (
    <header className="shrink-0 border-b border-zinc-800/80 bg-zinc-950/95">
      {/* Top search row */}
      <div className="flex items-center gap-2.5 px-3.5 pt-2.5 pb-2">
        {/* Draggable brand badge */}
        <div
          data-tauri-drag-region
          className="flex shrink-0 cursor-grab items-center gap-2 pr-1 active:cursor-grabbing"
          title="Arrastrar ventana"
        >
          <span
            data-tauri-drag-region
            className="flex h-6 w-6 items-center justify-center rounded-lg border border-amber-500/30 bg-amber-500/15 text-amber-300"
          >
            {isLoading ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : (
              <Search className="h-3.5 w-3.5" />
            )}
          </span>
          <span
            data-tauri-drag-region
            className="text-xs font-semibold tracking-wide text-zinc-300"
          >
            Lupa
          </span>
        </div>

        {/* Search input */}
        <div className="relative flex min-w-0 flex-1 items-center">
          <input
            ref={inputRef}
            type="text"
            value={query}
            onChange={(e) => onQueryChange(e.target.value)}
            placeholder="Buscar archivos, código, documentos o texto OCR… (ej: factura ext:pdf)"
            autoFocus
            spellCheck={false}
            autoComplete="off"
            aria-label="Buscar en Lupa"
            className="w-full bg-transparent py-1 text-[15px] text-zinc-100 placeholder-zinc-500 outline-none"
          />
        </div>

        {/* Clear query pill */}
        {query.length > 0 && (
          <button
            type="button"
            onClick={handleClear}
            title="Limpiar búsqueda"
            aria-label="Limpiar búsqueda"
            className="flex shrink-0 items-center gap-1 rounded-full border border-zinc-700/80 bg-zinc-800/80 px-2 py-0.5 text-[11px] text-zinc-300 transition-colors hover:border-zinc-600 hover:bg-zinc-700/80 hover:text-zinc-100"
          >
            <X className="h-3 w-3" />
            <span>Limpiar</span>
          </button>
        )}

        {/* Draggable spacer */}
        <div
          data-tauri-drag-region
          className="h-5 w-2 shrink-0 cursor-grab active:cursor-grabbing"
        />

        {/* Window action buttons */}
        <div className="flex shrink-0 items-center gap-1">
          <button
            type="button"
            onClick={onOpenSettings}
            title="Ajustes (Ctrl+,)"
            aria-label="Ajustes"
            className="flex h-7 w-7 items-center justify-center rounded-lg text-zinc-400 transition-colors hover:bg-zinc-800 hover:text-zinc-100"
          >
            <Settings className="h-4 w-4" />
          </button>
          <button
            type="button"
            onClick={onHideWindow}
            title="Ocultar (Esc)"
            aria-label="Ocultar ventana"
            className="flex h-7 w-7 items-center justify-center rounded-lg text-zinc-400 transition-colors hover:bg-zinc-800 hover:text-zinc-100"
          >
            <Minus className="h-4 w-4" />
          </button>
        </div>
      </div>

      {/* Slim quick-filter pill bar */}
      <div className="flex items-center gap-1.5 px-3.5 pb-2">
        <span className="mr-0.5 text-[11px] font-medium text-zinc-500">
          Tipo:
        </span>
        <div className="flex flex-wrap items-center gap-1">
          {EXT_FILTERS.map((item) => {
            const isActive = extFilter === item.value;
            return (
              <button
                key={item.label}
                type="button"
                onClick={() => {
                  if (item.value === null) {
                    onExtFilterChange(null);
                  } else {
                    onExtFilterChange(isActive ? null : item.value);
                  }
                }}
                className={`rounded-full px-2.5 py-0.5 text-[11px] font-medium transition-colors ${
                  isActive
                    ? "border border-amber-500/40 bg-amber-500/15 text-amber-200"
                    : "border border-zinc-800 bg-zinc-900/80 text-zinc-400 hover:border-zinc-700 hover:bg-zinc-800/80 hover:text-zinc-200"
                }`}
              >
                {item.label}
              </button>
            );
          })}
        </div>
        <div data-tauri-drag-region className="h-4 flex-1 cursor-grab active:cursor-grabbing" />
      </div>
    </header>
  );
}
