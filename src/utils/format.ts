export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  const gb = mb / 1024;
  return `${gb.toFixed(1)} GB`;
}

export function formatRelativeTime(mtimeSecs: number): string {
  if (!Number.isFinite(mtimeSecs) || mtimeSecs <= 0) return "";

  const nowSecs = Math.floor(Date.now() / 1000);
  const diffSecs = nowSecs - mtimeSecs;

  if (diffSecs < 0) {
    if (diffSecs > -60) return "hace unos segundos";
    return new Date(mtimeSecs * 1000).toLocaleDateString("es-ES", {
      day: "numeric",
      month: "short",
      year: "numeric",
    });
  }

  if (diffSecs < 60) return "hace unos segundos";

  const diffMins = Math.floor(diffSecs / 60);
  if (diffMins < 60) return `hace ${diffMins} min`;

  const diffHours = Math.floor(diffMins / 60);
  if (diffHours < 24) return `hace ${diffHours} h`;

  const diffDays = Math.floor(diffHours / 24);
  if (diffDays === 1) return "ayer";
  if (diffDays < 30) return `hace ${diffDays} días`;

  return new Date(mtimeSecs * 1000).toLocaleDateString("es-ES", {
    day: "numeric",
    month: "short",
    year: "numeric",
  });
}

export function extractErrorMessage(err: unknown): string {
  if (typeof err === "string") return err;
  if (err instanceof Error) return err.message;
  if (typeof err === "object" && err !== null && "message" in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

const PREVIEWABLE_IMAGE_EXTS = new Set([
  "png",
  "jpg",
  "jpeg",
  "webp",
  "bmp",
  "gif",
]);

export function isPreviewableImageExt(ext: string): boolean {
  const normalized = ext.trim().replace(/^\.+/, "").toLowerCase();
  return PREVIEWABLE_IMAGE_EXTS.has(normalized);
}

export function layerBadgeInfo(layerStatus: number): {
  label: string;
  className: string;
} {
  switch (layerStatus) {
    case 1:
      return {
        label: "Nombre",
        className: "border-zinc-700/80 bg-zinc-800/80 text-zinc-300",
      };
    case 2:
      return {
        label: "Texto",
        className: "border-sky-500/30 bg-sky-500/15 text-sky-300",
      };
    case 3:
      return {
        label: "OCR",
        className: "border-amber-500/30 bg-amber-500/15 text-amber-300",
      };
    default:
      return {
        label: "Error",
        className: "border-rose-500/30 bg-rose-500/15 text-rose-300",
      };
  }
}

export function splitMarkedSnippet(
  snippet: string,
): Array<{ text: string; highlighted: boolean }> {
  if (!snippet) return [];

  const parts = snippet.split(/(<mark>.*?<\/mark>)/g);
  const segments: Array<{ text: string; highlighted: boolean }> = [];

  for (const part of parts) {
    if (!part) continue;
    if (part.startsWith("<mark>") && part.endsWith("</mark>")) {
      const text = part.slice("<mark>".length, -"</mark>".length);
      if (text) {
        segments.push({ text, highlighted: true });
      }
    } else {
      segments.push({ text: part, highlighted: false });
    }
  }

  return segments;
}
