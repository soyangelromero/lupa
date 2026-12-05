import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { PreviewPanel } from "./components/PreviewPanel";
import { ResultList } from "./components/ResultList";
import { SearchBar } from "./components/SearchBar";
import { SettingsModal } from "./components/SettingsModal";
import { StatusBar } from "./components/StatusBar";
import { useIndexStatus } from "./hooks/useIndexStatus";
import { useKeyboardNav } from "./hooks/useKeyboardNav";
import { useSearch } from "./hooks/useSearch";
import { extractErrorMessage, isTauri } from "./utils/format";

const SEARCH_LIMIT = 40;

export default function App() {
  const [query, setQuery] = useState("");
  const [extFilter, setExtFilter] = useState<string | null>(null);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);

  const searchInputRef = useRef<HTMLInputElement | null>(null);

  const {
    results,
    elapsedMs,
    isLoading,
    error: searchError,
  } = useSearch(query, extFilter, SEARCH_LIMIT);

  const {
    stats,
    indexerStatus,
    ocrStatus,
    error: statusError,
    isRescanning,
    refreshNow,
    triggerRescan,
    togglePauseOcr,
  } = useIndexStatus();

  // Reset selection when search results update
  useEffect(() => {
    setSelectedIndex(0);
  }, [results]);

  // Listen to Alt+Space window summon focus event from Tauri
  useEffect(() => {
    if (!isTauri()) return;

    let cancelled = false;
    let unlistenFn: (() => void) | null = null;

    void listen("lupa://focus-search", () => {
      searchInputRef.current?.focus();
      searchInputRef.current?.select();
    })
      .then((unlisten) => {
        if (cancelled) {
          unlisten();
        } else {
          unlistenFn = unlisten;
        }
      })
      .catch(() => {
        // Ignore listener errors outside active window lifecycle
      });

    return () => {
      cancelled = true;
      if (unlistenFn) {
        unlistenFn();
      }
    };
  }, []);

  const selected = results[selectedIndex] ?? null;

  const handleHideWindow = useCallback(async () => {
    if (!isTauri()) return;
    try {
      await invoke("hide_window");
    } catch (err) {
      setActionError(extractErrorMessage(err));
    }
  }, []);

  const handleOpenById = useCallback(async (id: number) => {
    setActionError(null);
    if (!isTauri()) return;
    try {
      await invoke("open_file", { id, hideAfter: true });
    } catch (err) {
      setActionError(extractErrorMessage(err));
    }
  }, []);

  const handleRevealById = useCallback(async (id: number) => {
    setActionError(null);
    if (!isTauri()) return;
    try {
      await invoke("reveal_in_folder", { id });
    } catch (err) {
      setActionError(extractErrorMessage(err));
    }
  }, []);

  const handleOpenSelected = useCallback(() => {
    if (!selected) return;
    void handleOpenById(selected.id);
  }, [selected, handleOpenById]);

  const handleRevealSelected = useCallback(() => {
    if (!selected) return;
    void handleRevealById(selected.id);
  }, [selected, handleRevealById]);

  const handleOpenByIndex = useCallback(
    (idx: number) => {
      const target = results[idx];
      if (!target) return;
      void handleOpenById(target.id);
    },
    [results, handleOpenById],
  );

  const handleClearQuery = useCallback(() => {
    setQuery("");
    setExtFilter(null);
    setActionError(null);
    searchInputRef.current?.focus();
  }, []);

  const handleCloseSettings = useCallback(() => {
    setSettingsOpen(false);
    searchInputRef.current?.focus();
  }, []);

  useKeyboardNav({
    itemCount: results.length,
    selectedIndex,
    setSelectedIndex,
    isModalOpen: settingsOpen,
    hasQuery: query.length > 0 || extFilter !== null,
    onOpenSelected: handleOpenSelected,
    onRevealSelected: handleRevealSelected,
    onClearQuery: handleClearQuery,
    onHideWindow: () => {
      void handleHideWindow();
    },
    onCloseModal: handleCloseSettings,
    onToggleSettings: () => setSettingsOpen((prev) => !prev),
  });

  const combinedError = actionError ?? searchError ?? statusError;

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden bg-zinc-950 text-zinc-100">
      <SearchBar
        query={query}
        onQueryChange={(val) => {
          setActionError(null);
          setQuery(val);
        }}
        extFilter={extFilter}
        onExtFilterChange={(ext) => {
          setActionError(null);
          setExtFilter(ext);
        }}
        isLoading={isLoading}
        inputRef={searchInputRef}
        onOpenSettings={() => setSettingsOpen(true)}
        onHideWindow={() => {
          void handleHideWindow();
        }}
      />

      <main className="flex min-h-0 flex-1 overflow-hidden">
        <ResultList
          results={results}
          selectedIndex={selectedIndex}
          query={query}
          extFilter={extFilter}
          stats={stats}
          error={combinedError}
          onSelect={setSelectedIndex}
          onOpen={handleOpenByIndex}
        />

        <PreviewPanel
          selected={selected}
          onOpen={(id) => {
            void handleOpenById(id);
          }}
          onReveal={(id) => {
            void handleRevealById(id);
          }}
        />
      </main>

      <StatusBar
        stats={stats}
        indexerStatus={indexerStatus}
        ocrStatus={ocrStatus}
        elapsedMs={elapsedMs}
        isRescanning={isRescanning}
        onTriggerRescan={() => {
          void triggerRescan();
        }}
        onTogglePauseOcr={() => {
          void togglePauseOcr();
        }}
      />

      <SettingsModal
        isOpen={settingsOpen}
        onClose={() => {
          setSettingsOpen(false);
          searchInputRef.current?.focus();
        }}
        onSaved={() => {
          void refreshNow();
        }}
      />
    </div>
  );
}
