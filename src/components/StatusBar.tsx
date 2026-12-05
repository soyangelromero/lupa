import { Pause, Play, RefreshCw } from "lucide-react";
import type {
  IndexerStatus,
  IndexStats,
  OcrStatus,
} from "../types/search";
import { useLanguage } from "../i18n";
import { formatNumber } from "../utils/format";

export interface StatusBarProps {
  stats: IndexStats | null;
  indexerStatus: IndexerStatus | null;
  ocrStatus: OcrStatus | null;
  elapsedMs: number | null;
  isRescanning: boolean;
  onTriggerRescan: () => void;
  onTogglePauseOcr: () => void;
}

export function StatusBar({
  stats,
  indexerStatus,
  ocrStatus,
  elapsedMs,
  isRescanning,
  onTriggerRescan,
  onTogglePauseOcr,
}: StatusBarProps) {
  const { language, t } = useLanguage();
  const scanning = isRescanning || Boolean(indexerStatus?.is_scanning);
  const folderCount = indexerStatus?.watched_dirs.length ?? 0;

  return (
    <footer className="flex h-8 shrink-0 items-center justify-between gap-2 border-t border-zinc-800/80 bg-zinc-950/90 px-3 text-[11px] text-zinc-400">
      {/* Left: indexer status & counts */}
      <div className="flex shrink-0 items-center gap-2.5">
        <div className="flex items-center gap-1.5">
          <span
            className={`h-2 w-2 rounded-full ${
              scanning
                ? "animate-pulse bg-amber-400"
                : indexerStatus?.watcher_active
                  ? "bg-emerald-400"
                  : "bg-zinc-600"
            }`}
          />
          <span className="text-zinc-300">
            {scanning
              ? t.statusBar.scanning
              : t.statusBar.watchingFolders(folderCount)}
          </span>
        </div>

        <span className="text-zinc-700">|</span>

        <div className="flex items-center gap-2">
          <span>
            {t.statusBar.total}{" "}
            <strong className="font-medium text-zinc-200">
              {stats ? formatNumber(stats.total_files, language) : "—"}
            </strong>
          </span>
          <span>
            {t.statusBar.text}{" "}
            <strong className="font-medium text-zinc-200">
              {stats ? formatNumber(stats.native_text_files, language) : "—"}
            </strong>
          </span>
          <span>
            {t.statusBar.ocr}{" "}
            <strong className="font-medium text-zinc-200">
              {stats ? formatNumber(stats.ocr_done_files, language) : "—"}
            </strong>
          </span>
        </div>
      </div>

      {/* Draggable spacer */}
      <div
        data-tauri-drag-region
        className="h-full min-w-2 flex-1 cursor-grab active:cursor-grabbing"
      />

      {/* Right: OCR queue, rescan & latency */}
      <div className="flex shrink-0 items-center gap-2">
        {ocrStatus && !ocrStatus.engine_available && (
          <span
            title={t.statusBar.ocrWindowsOnlyTitle}
            className="rounded border border-zinc-800 bg-zinc-900/90 px-1.5 py-0.5 text-[10px] text-zinc-500"
          >
            {t.statusBar.ocrWindowsOnlyBadge}
          </span>
        )}

        {ocrStatus && ocrStatus.engine_available && (
          <div className="flex items-center gap-1.5 rounded border border-zinc-800 bg-zinc-900/80 px-1.5 py-0.5">
            {ocrStatus.paused ? (
              <span className="text-[10px] text-amber-300/90">
                {t.statusBar.ocrPaused(ocrStatus.pending_count)}
              </span>
            ) : (
              <span className="flex items-center gap-1 text-[10px] text-zinc-300">
                {ocrStatus.current_file ? (
                  <span
                    className="max-w-[130px] truncate text-amber-200"
                    title={ocrStatus.current_file}
                  >
                    OCR: {ocrStatus.current_file}
                  </span>
                ) : (
                  <span>OCR</span>
                )}
                <span className="text-zinc-500">
                  {t.statusBar.ocrPendingShort(ocrStatus.pending_count)}
                </span>
              </span>
            )}

            <button
              type="button"
              onClick={onTogglePauseOcr}
              title={
                ocrStatus.paused ? t.statusBar.resumeOcr : t.statusBar.pauseOcr
              }
              aria-label={
                ocrStatus.paused ? t.statusBar.resumeOcr : t.statusBar.pauseOcr
              }
              className="flex h-4 w-4 items-center justify-center rounded text-zinc-300 transition-colors hover:bg-zinc-700 hover:text-zinc-100"
            >
              {ocrStatus.paused ? (
                <Play className="h-2.5 w-2.5" />
              ) : (
                <Pause className="h-2.5 w-2.5" />
              )}
            </button>
          </div>
        )}

        <button
          type="button"
          onClick={onTriggerRescan}
          disabled={scanning}
          title={t.statusBar.rescanFolders}
          aria-label={t.statusBar.rescanFolders}
          className="flex h-5 w-5 items-center justify-center rounded text-zinc-400 transition-colors hover:bg-zinc-800 hover:text-zinc-100 disabled:opacity-50"
        >
          <RefreshCw
            className={`h-3 w-3 ${scanning ? "animate-spin text-amber-400" : ""}`}
          />
        </button>

        <span className="min-w-[46px] text-right font-mono text-[10.5px] text-zinc-400">
          {elapsedMs !== null ? `${elapsedMs.toFixed(2)} ms` : t.statusBar.ready}
        </span>
      </div>
    </footer>
  );
}
