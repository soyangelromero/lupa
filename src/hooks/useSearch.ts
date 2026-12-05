import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { SearchResponse, SearchResult } from "../types/search";
import { extractErrorMessage, isTauri } from "../utils/format";

export function useSearch(
  query: string,
  extFilter: string | null,
  limit = 40,
): {
  results: SearchResult[];
  totalReturned: number;
  elapsedMs: number | null;
  isLoading: boolean;
  error: string | null;
} {
  const [results, setResults] = useState<SearchResult[]>([]);
  const [totalReturned, setTotalReturned] = useState(0);
  const [elapsedMs, setElapsedMs] = useState<number | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const requestIdRef = useRef(0);

  useEffect(() => {
    const trimmed = query.trim();

    if (!trimmed && !extFilter) {
      requestIdRef.current += 1;
      setResults([]);
      setTotalReturned(0);
      setElapsedMs(null);
      setIsLoading(false);
      setError(null);
      return;
    }

    if (!isTauri()) {
      requestIdRef.current += 1;
      setResults([]);
      setTotalReturned(0);
      setElapsedMs(0);
      setIsLoading(false);
      setError(null);
      return;
    }

    const currentRequestId = ++requestIdRef.current;
    setIsLoading(true);
    setError(null);

    const timer = window.setTimeout(async () => {
      try {
        const res = await invoke<SearchResponse>("search_files", {
          query: trimmed,
          limit,
          ext: extFilter,
        });

        if (requestIdRef.current !== currentRequestId) return;

        setResults(res.results);
        setTotalReturned(res.total_returned);
        setElapsedMs(res.elapsed_ms);
        setError(null);
      } catch (err) {
        if (requestIdRef.current !== currentRequestId) return;
        setError(extractErrorMessage(err));
      } finally {
        if (requestIdRef.current === currentRequestId) {
          setIsLoading(false);
        }
      }
    }, 30);

    return () => {
      window.clearTimeout(timer);
    };
  }, [query, extFilter, limit]);

  return {
    results,
    totalReturned,
    elapsedMs,
    isLoading,
    error,
  };
}
