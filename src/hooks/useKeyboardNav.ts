import { useEffect, useRef } from "react";

export interface UseKeyboardNavOptions {
  itemCount: number;
  selectedIndex: number;
  setSelectedIndex: (idx: number) => void;
  isModalOpen: boolean;
  hasQuery: boolean;
  onOpenSelected: () => void;
  onRevealSelected: () => void;
  onClearQuery: () => void;
  onHideWindow: () => void;
  onCloseModal: () => void;
  onToggleSettings: () => void;
}

export function useKeyboardNav(options: UseKeyboardNavOptions): void {
  const optionsRef = useRef(options);
  optionsRef.current = options;

  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      const {
        itemCount,
        selectedIndex,
        setSelectedIndex,
        isModalOpen,
        hasQuery,
        onOpenSelected,
        onRevealSelected,
        onClearQuery,
        onHideWindow,
        onCloseModal,
        onToggleSettings,
      } = optionsRef.current;

      if ((e.ctrlKey || e.metaKey) && e.key === ",") {
        e.preventDefault();
        onToggleSettings();
        return;
      }

      if (isModalOpen) {
        if (e.key === "Escape") {
          e.preventDefault();
          onCloseModal();
        }
        return;
      }

      switch (e.key) {
        case "ArrowDown":
          e.preventDefault();
          setSelectedIndex(itemCount > 0 ? (selectedIndex + 1) % itemCount : 0);
          break;
        case "ArrowUp":
          e.preventDefault();
          setSelectedIndex(
            itemCount > 0 ? (selectedIndex - 1 + itemCount) % itemCount : 0,
          );
          break;
        case "Enter":
          if (itemCount > 0) {
            e.preventDefault();
            if (e.ctrlKey || e.metaKey) {
              onRevealSelected();
            } else {
              onOpenSelected();
            }
          }
          break;
        case "Escape":
          e.preventDefault();
          if (hasQuery) {
            onClearQuery();
          } else {
            onHideWindow();
          }
          break;
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => {
      window.removeEventListener("keydown", handleKeyDown);
    };
  }, []);
}
