export interface SearchResult {
  id: number;
  path: string;
  name: string;
  ext: string;
  parent_dir: string;
  size_bytes: number;
  mtime_secs: number;
  layer_status: number;
  name_snippet: string;
  content_snippet: string;
  score: number;
}

export interface SearchResponse {
  query: string;
  results: SearchResult[];
  total_returned: number;
  elapsed_ms: number;
  ext_filter: string | null;
}

export interface FileRecord {
  id: number;
  path: string;
  name: string;
  ext: string;
  parent_dir: string;
  size_bytes: number;
  mtime_secs: number;
  content: string;
  layer_status: number;
  needs_ocr: boolean;
  ocr_attempts: number;
  indexed_at: number;
}

export interface FilePreview {
  id: number;
  path: string;
  name: string;
  ext: string;
  parent_dir: string;
  size_bytes: number;
  mtime_secs: number;
  layer_status: number;
  content: string;
  truncated: boolean;
  total_chars: number;
}

export interface IndexStats {
  total_files: number;
  metadata_only_files: number;
  native_text_files: number;
  ocr_done_files: number;
  pending_ocr_files: number;
  error_files: number;
  total_bytes: number;
}

export type AppLanguage = "en" | "es";

export interface AppConfig {
  watch_dirs: string[];
  excluded_dirs: string[];
  excluded_extensions: string[];
  max_text_file_bytes: number;
  max_ocr_file_bytes: number;
  shortcut: string;
  ocr_concurrency: number;
  language: AppLanguage;
}

export interface ScanReport {
  roots_scanned: number;
  files_seen: number;
  inserted: number;
  updated: number;
  unchanged: number;
  layer2_extracted: number;
  queued_for_ocr: number;
  deleted: number;
  errors: number;
  elapsed_ms: number;
}

export interface IndexerStatus {
  is_scanning: boolean;
  watcher_active: boolean;
  watched_dirs: string[];
  last_scan: ScanReport | null;
  last_error: string | null;
}

export interface OcrStatus {
  engine_available: boolean;
  running: boolean;
  paused: boolean;
  active_workers: number;
  concurrency: number;
  processed_count: number;
  failed_count: number;
  pending_count: number;
  current_file: string | null;
  last_error: string | null;
}

export interface ImagePreview {
  mime_type: string;
  data_url: string;
  size_bytes: number;
}

