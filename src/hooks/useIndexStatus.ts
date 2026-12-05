import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { IndexerStatus, IndexStats, OcrStatus } from "../types/search";
import { extractErrorMessage, isTauri } from "../utils/format";

const POLL_INTERVAL_MS = 2500;

export function useIndexStatus(): {
  stats: IndexStats | null;
  indexerStatus: IndexerStatus | null;
  ocrStatus: OcrStatus | null;
  error: string | null;
  isRescanning: boolean;
  refreshNow: () => Promise<void>;
  triggerRescan: () => Promise<void>;
  togglePauseOcr: () => Promise<void>;
} {
  const [stats, setStats] = useState<IndexStats | null>(null);
  const [indexerStatus, setIndexerStatus] = useState<IndexerStatus | null>(null);
  const [ocrStatus, setOcrStatus] = useState<OcrStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [isRescanning, setIsRescanning] = useState(false);

  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  const refreshNow = useCallback(async () => {
    if (!isTauri()) return;

    try {
      const [nextStats, nextIndexerStatus, nextOcrStatus] = await Promise.all([
        invoke<IndexStats>("get_index_stats"),
        invoke<IndexerStatus>("get_indexer_status"),
        invoke<OcrStatus>("get_ocr_status"),
      ]);

      if (!mountedRef.current) return;

      setStats(nextStats);
      setIndexerStatus(nextIndexerStatus);
      setOcrStatus(nextOcrStatus);
      setError(null);
    } catch (err) {
      if (!mountedRef.current) return;
      setError(extractErrorMessage(err));
    }
  }, []);

  useEffect(() => {
    if (!isTauri()) return;

    void refreshNow();
    const timer = window.setInterval(() => {
      void refreshNow();
    }, POLL_INTERVAL_MS);

    return () => {
      window.clearInterval(timer);
    };
  }, [refreshNow]);

  const triggerRescan = useCallback(async () => {
    if (!isTauri()) return;

    setIsRescanning(true);
    setError(null);

    try {
      const nextStatus = await invoke<IndexerStatus>("trigger_rescan");
      if (!mountedRef.current) return;
      setIndexerStatus(nextStatus);
      await refreshNow();
    } catch (err) {
      if (!mountedRef.current) return;
      setError(extractErrorMessage(err));
    } finally {
      if (mountedRef.current) {
        setIsRescanning(false);
      }
    }
  }, [refreshNow]);

  const togglePauseOcr = useCallback(async () => {
    if (!isTauri()) return;

    try {
      const command = ocrStatus?.paused ? "resume_ocr" : "pause_ocr";
      const nextOcrStatus = await invoke<OcrStatus>(command);
      if (!mountedRef.current) return;
      setOcrStatus(nextOcrStatus);
      setError(null);
    } catch (err) {
      if (!mountedRef.current) return;
      setError(extractErrorMessage(err));
    }
  }, [ocrStatus?.paused]);

  return {
    stats,
    indexerStatus,
    ocrStatus,
    error,
    isRescanning,
    refreshNow,
    triggerRescan,
    togglePauseOcr,
  };
}
