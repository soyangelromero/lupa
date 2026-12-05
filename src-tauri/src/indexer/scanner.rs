use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Instant, UNIX_EPOCH};

use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};

use crate::config::AppConfig;
use crate::db::queries::{FileMetadataInput, LayerStatus, UpsertOutcome};
use crate::db::Database;
use crate::error::AppResult;
use crate::extractors::{classify_extension, extract_file, ExtractionOutcome, FileKind};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScanReport {
    pub roots_scanned: usize,
    pub files_seen: usize,
    pub inserted: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub layer2_extracted: usize,
    pub queued_for_ocr: usize,
    pub deleted: usize,
    pub errors: usize,
    pub elapsed_ms: u64,
}

impl ScanReport {
    pub fn merge(&mut self, other: &ScanReport) {
        self.roots_scanned += other.roots_scanned;
        self.files_seen += other.files_seen;
        self.inserted += other.inserted;
        self.updated += other.updated;
        self.unchanged += other.unchanged;
        self.layer2_extracted += other.layer2_extracted;
        self.queued_for_ocr += other.queued_for_ocr;
        self.deleted += other.deleted;
        self.errors += other.errors;
        self.elapsed_ms += other.elapsed_ms;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleFileOutcome {
    Inserted,
    Updated,
    Unchanged,
    Excluded,
    Error,
}

pub fn is_excluded_dir(dir_name: &str, config: &AppConfig) -> bool {
    config.excluded_dirs.iter().any(|excluded| {
        excluded.eq_ignore_ascii_case(dir_name)
            || ((!excluded.is_ascii() || !dir_name.is_ascii())
                && excluded.to_lowercase() == dir_name.to_lowercase())
    })
}

pub fn is_excluded_extension(ext: &str, config: &AppConfig) -> bool {
    let normalized = ext.trim_start_matches('.');
    if normalized.is_empty() {
        return false;
    }
    config.excluded_extensions.iter().any(|excluded| {
        let excluded_norm = excluded.trim_start_matches('.');
        excluded_norm.eq_ignore_ascii_case(normalized)
            || ((!excluded_norm.is_ascii() || !normalized.is_ascii())
                && excluded_norm.to_lowercase() == normalized.to_lowercase())
    })
}

fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(s) = path.to_str() {
            if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{rest}"));
            }
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                return PathBuf::from(rest);
            }
        }
    }
    path.to_path_buf()
}

fn canonicalize_best_effort(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return strip_windows_verbatim_prefix(&canon);
    }

    let mut tail_parts = Vec::new();
    let mut cursor = path;
    while let Some(name) = cursor.file_name() {
        tail_parts.push(name.to_os_string());
        match cursor.parent() {
            Some(parent) => {
                if let Ok(canon_parent) = std::fs::canonicalize(parent) {
                    let mut out = strip_windows_verbatim_prefix(&canon_parent);
                    for part in tail_parts.into_iter().rev() {
                        out.push(part);
                    }
                    return out;
                }
                cursor = parent;
            }
            None => break,
        }
    }

    strip_windows_verbatim_prefix(path)
}

fn strip_prefix_platform(path: &Path, base: &Path) -> Option<PathBuf> {
    if let Ok(rel) = path.strip_prefix(base) {
        return Some(rel.to_path_buf());
    }

    #[cfg(target_os = "windows")]
    {
        let path_comps: Vec<Component<'_>> = path.components().collect();
        let base_comps: Vec<Component<'_>> = base.components().collect();
        if base_comps.is_empty() || path_comps.len() < base_comps.len() {
            return None;
        }
        let matches = base_comps.iter().zip(path_comps.iter()).all(|(b, p)| {
            b.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&p.as_os_str().to_string_lossy())
        });
        if matches {
            let mut rel = PathBuf::new();
            for comp in &path_comps[base_comps.len()..] {
                rel.push(comp.as_os_str());
            }
            return Some(rel);
        }
    }

    None
}

pub fn is_path_excluded(path: &Path, config: &AppConfig) -> bool {
    let is_dir = path.is_dir();

    // Find the most specific configured watch_dir that contains `path`, so that
    // ancestor directories above a watch_dir (e.g. `/tmp/build/watch_root/...`
    // or `C:\Users\RUNNER~1\AppData\Local\Temp\...`) never cause false exclusions.
    let mut best_rel: Option<PathBuf> = None;
    let mut best_components = 0usize;
    for watch_dir in &config.watch_dirs {
        let wd_path = Path::new(watch_dir);
        if let Some(rel) = strip_prefix_platform(path, wd_path) {
            let count = wd_path.components().count();
            if best_rel.is_none() || count > best_components {
                best_rel = Some(rel);
                best_components = count;
            }
        }
    }

    if best_rel.is_none() && !config.watch_dirs.is_empty() {
        let canon_path = canonicalize_best_effort(path);
        for watch_dir in &config.watch_dirs {
            let canon_wd = canonicalize_best_effort(Path::new(watch_dir));
            if let Some(rel) = strip_prefix_platform(&canon_path, &canon_wd) {
                let count = canon_wd.components().count();
                if best_rel.is_none() || count > best_components {
                    best_rel = Some(rel);
                    best_components = count;
                }
            }
        }
    }

    let dir_portion_buf: PathBuf = match best_rel {
        Some(rel) => {
            if is_dir {
                rel
            } else {
                rel.parent().unwrap_or_else(|| Path::new("")).to_path_buf()
            }
        }
        None => {
            if is_dir {
                path.to_path_buf()
            } else {
                path.parent().unwrap_or_else(|| Path::new("")).to_path_buf()
            }
        }
    };

    for component in dir_portion_buf.components() {
        if let Component::Normal(name) = component {
            if let Some(name_str) = name.to_str() {
                if is_excluded_dir(name_str, config) {
                    return true;
                }
            }
        }
    }

    if !is_dir {
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if is_excluded_extension(ext, config) {
                return true;
            }
        }
    }

    false
}

fn extract_mtime_secs(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

fn normalized_extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .trim_start_matches('.')
        .to_lowercase()
}

fn build_metadata_input(
    path: &Path,
    meta: &std::fs::Metadata,
    ext: &str,
    kind: FileKind,
    config: &AppConfig,
) -> FileMetadataInput {
    let path_str = path.to_string_lossy().into_owned();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent_dir = path
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let size_bytes = i64::try_from(meta.len()).unwrap_or(i64::MAX);
    let mtime_secs = extract_mtime_secs(meta);
    let needs_ocr = matches!(kind, FileKind::OcrImage) && meta.len() <= config.max_ocr_file_bytes;

    FileMetadataInput {
        path: path_str,
        name,
        ext: ext.to_string(),
        parent_dir,
        size_bytes,
        mtime_secs,
        needs_ocr,
    }
}

pub fn index_single_file(
    db: &Database,
    path: &Path,
    config: &AppConfig,
) -> AppResult<SingleFileOutcome> {
    if is_path_excluded(path, config) {
        return Ok(SingleFileOutcome::Excluded);
    }

    let meta = std::fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Ok(SingleFileOutcome::Excluded);
    }

    let ext = normalized_extension(path);
    let kind = classify_extension(&ext);
    let input = build_metadata_input(path, &meta, &ext, kind, config);

    let (id, base_outcome) = match db.upsert_file_metadata(&input)? {
        UpsertOutcome::Unchanged(_) => return Ok(SingleFileOutcome::Unchanged),
        UpsertOutcome::Inserted(id) => (id, SingleFileOutcome::Inserted),
        UpsertOutcome::Updated(id) => (id, SingleFileOutcome::Updated),
    };

    if matches!(kind, FileKind::NativeText | FileKind::Pdf | FileKind::Docx) {
        match extract_file(path, &ext, meta.len(), config) {
            Ok(ExtractionOutcome::Text(text)) => {
                db.update_file_content(id, &text, LayerStatus::NativeText.as_i32(), false)?;
            }
            Ok(ExtractionOutcome::NeedsOcr) => {
                db.update_file_content(id, "", LayerStatus::Metadata.as_i32(), true)?;
            }
            Ok(ExtractionOutcome::SkipMetadataOnly) => {}
            Err(err) => {
                tracing::warn!("Layer 2 extraction failed for {}: {err}", path.display());
                let _ = db.mark_file_error(id, false);
                return Ok(SingleFileOutcome::Error);
            }
        }
    }

    Ok(base_outcome)
}

fn build_walker(root: &Path, config: &AppConfig) -> ignore::Walk {
    let cfg_clone = config.clone();
    let mut builder = WalkBuilder::new(root);
    builder
        .hidden(false)
        .follow_links(false)
        .git_ignore(true)
        .git_exclude(true)
        .git_global(false)
        .require_git(true)
        .parents(false)
        .filter_entry(move |entry| {
            if entry.depth() == 0 {
                return true;
            }
            let is_dir = entry
                .file_type()
                .map(|ft| ft.is_dir())
                .unwrap_or(false);
            if is_dir {
                if let Some(name) = entry.file_name().to_str() {
                    return !is_excluded_dir(name, &cfg_clone);
                }
            }
            true
        });
    builder.build()
}

fn scan_subtree(
    db: &Database,
    root: &Path,
    config: &AppConfig,
    cancel: &AtomicBool,
    reconcile_deletions: bool,
) -> AppResult<ScanReport> {
    let started = Instant::now();
    let mut report = ScanReport::default();

    if !root.exists() || !root.is_dir() {
        return Ok(report);
    }

    let mut seen_paths = HashSet::new();
    let mut layer2_queue: Vec<(i64, PathBuf, String, u64)> = Vec::new();
    let mut cancelled = false;

    for entry_res in build_walker(root, config) {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }

        let entry = match entry_res {
            Ok(e) => e,
            Err(err) => {
                tracing::warn!("Directory walk error under {}: {err}", root.display());
                report.errors += 1;
                continue;
            }
        };

        let is_file = entry
            .file_type()
            .map(|ft| ft.is_file())
            .unwrap_or(false);
        if !is_file {
            continue;
        }

        let path = entry.path();
        let ext = normalized_extension(path);
        if is_excluded_extension(&ext, config) {
            continue;
        }

        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(err) => {
                tracing::warn!("Failed to read metadata for {}: {err}", path.display());
                report.errors += 1;
                continue;
            }
        };

        if !meta.is_file() {
            continue;
        }

        let size_u64 = meta.len();
        let kind = classify_extension(&ext);
        let input = build_metadata_input(path, &meta, &ext, kind, config);

        if reconcile_deletions {
            seen_paths.insert(input.path.clone());
        }
        report.files_seen += 1;

        match db.upsert_file_metadata(&input) {
            Ok(UpsertOutcome::Unchanged(_)) => {
                report.unchanged += 1;
            }
            Ok(UpsertOutcome::Inserted(id)) => {
                report.inserted += 1;
                if input.needs_ocr {
                    report.queued_for_ocr += 1;
                }
                if matches!(kind, FileKind::NativeText | FileKind::Pdf | FileKind::Docx) {
                    layer2_queue.push((id, path.to_path_buf(), ext, size_u64));
                }
            }
            Ok(UpsertOutcome::Updated(id)) => {
                report.updated += 1;
                if input.needs_ocr {
                    report.queued_for_ocr += 1;
                }
                if matches!(kind, FileKind::NativeText | FileKind::Pdf | FileKind::Docx) {
                    layer2_queue.push((id, path.to_path_buf(), ext, size_u64));
                }
            }
            Err(err) => {
                tracing::warn!("Layer 1 upsert failed for {}: {err}", path.display());
                report.errors += 1;
            }
        }
    }

    if reconcile_deletions && !cancelled && !cancel.load(Ordering::Relaxed) {
        let root_str = root.to_string_lossy();
        report.deleted = db.delete_missing_paths_under(&root_str, &seen_paths)?;
    }

    if !cancelled {
        for (id, path, ext, size_u64) in layer2_queue {
            if cancel.load(Ordering::Relaxed) {
                break;
            }

            match extract_file(&path, &ext, size_u64, config) {
                Ok(ExtractionOutcome::Text(text)) => {
                    if let Err(err) =
                        db.update_file_content(id, &text, LayerStatus::NativeText.as_i32(), false)
                    {
                        tracing::warn!(
                            "Failed to store extracted text for {}: {err}",
                            path.display()
                        );
                        report.errors += 1;
                    } else {
                        report.layer2_extracted += 1;
                    }
                }
                Ok(ExtractionOutcome::NeedsOcr) => {
                    if let Err(err) =
                        db.update_file_content(id, "", LayerStatus::Metadata.as_i32(), true)
                    {
                        tracing::warn!("Failed to queue OCR for {}: {err}", path.display());
                        report.errors += 1;
                    } else {
                        report.queued_for_ocr += 1;
                    }
                }
                Ok(ExtractionOutcome::SkipMetadataOnly) => {}
                Err(err) => {
                    tracing::warn!("Layer 2 extraction failed for {}: {err}", path.display());
                    let _ = db.mark_file_error(id, false);
                    report.errors += 1;
                }
            }
        }
    }

    report.roots_scanned = 1;
    report.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(report)
}

pub fn scan_root(
    db: &Database,
    root: &Path,
    config: &AppConfig,
    cancel: &AtomicBool,
) -> AppResult<ScanReport> {
    scan_subtree(db, root, config, cancel, true)
}

pub fn scan_directory_incremental(
    db: &Database,
    dir: &Path,
    config: &AppConfig,
    cancel: &AtomicBool,
) -> AppResult<ScanReport> {
    if is_path_excluded(dir, config) {
        return Ok(ScanReport::default());
    }
    scan_subtree(db, dir, config, cancel, false)
}

pub fn scan_all_roots(
    db: &Database,
    config: &AppConfig,
    cancel: &AtomicBool,
) -> AppResult<ScanReport> {
    let started = Instant::now();
    let mut total = ScanReport::default();

    for root_str in &config.watch_dirs {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let root_report = scan_root(db, Path::new(root_str), config, cancel)?;
        total.merge(&root_report);
    }

    total.elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::Write;
    use std::time::{Duration, SystemTime};
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    use crate::search::{search, SearchOptions};

    fn test_config(watch_dirs: Vec<String>) -> AppConfig {
        AppConfig {
            watch_dirs,
            max_text_file_bytes: 512,
            ..AppConfig::default()
        }
    }

    fn write_test_docx(path: &Path, text: &str) {
        let file = File::create(path).unwrap();
        let mut writer = ZipWriter::new(file);
        writer
            .start_file("word/document.xml", SimpleFileOptions::default())
            .unwrap();
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>{text}</w:t></w:r></w:p>
  </w:body>
</w:document>"#
        );
        writer.write_all(xml.as_bytes()).unwrap();
        writer.finish().unwrap();
    }

    #[test]
    fn full_scan_respects_exclusions_and_oversized_text() {
        let temp = tempdir().unwrap();
        let root = temp.path();

        fs::create_dir_all(root.join("node_modules").join("pkg")).unwrap();
        fs::create_dir_all(root.join(".git").join("objects")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();

        fs::write(root.join("node_modules").join("pkg").join("index.js"), "console.log('ignored')").unwrap();
        fs::write(root.join(".git").join("config"), "[core]\nrepositoryformatversion = 0").unwrap();
        fs::write(root.join("docs").join("installer.exe"), b"MZbinary").unwrap();
        fs::write(root.join("docs").join("archive.zip"), b"PK\x03\x04zipped").unwrap();
        fs::write(root.join("docs").join("small.txt"), "quarterly budget report").unwrap();

        let oversized_body = format!("oversized_unique_token {}", "x".repeat(600));
        fs::write(root.join("docs").join("big.txt"), &oversized_body).unwrap();

        let db = Database::open_in_memory().unwrap();
        let cfg = test_config(vec![root.to_string_lossy().into_owned()]);
        let cancel = AtomicBool::new(false);

        let report = scan_all_roots(&db, &cfg, &cancel).unwrap();
        assert_eq!(report.roots_scanned, 1);
        assert_eq!(report.files_seen, 2);
        assert_eq!(report.inserted, 2);
        assert_eq!(report.layer2_extracted, 1);
        assert_eq!(report.errors, 0);

        // Excluded dirs and extensions should never enter SQLite.
        assert!(db
            .get_file_by_path(&root.join("node_modules").join("pkg").join("index.js").to_string_lossy())
            .unwrap()
            .is_none());
        assert!(db
            .get_file_by_path(&root.join(".git").join("config").to_string_lossy())
            .unwrap()
            .is_none());
        assert!(db
            .get_file_by_path(&root.join("docs").join("installer.exe").to_string_lossy())
            .unwrap()
            .is_none());
        assert!(db
            .get_file_by_path(&root.join("docs").join("archive.zip").to_string_lossy())
            .unwrap()
            .is_none());

        // Oversized text file keeps Layer 1 metadata only and skips Layer 2 content.
        let big_rec = db
            .get_file_by_path(&root.join("docs").join("big.txt").to_string_lossy())
            .unwrap()
            .unwrap();
        assert_eq!(big_rec.layer_status, LayerStatus::Metadata.as_i32());
        assert_eq!(big_rec.content, "");

        let body_search = search(&db, "oversized_unique_token", SearchOptions::default()).unwrap();
        assert!(body_search.results.is_empty());

        let small_search = search(&db, "quarterly", SearchOptions::default()).unwrap();
        assert_eq!(small_search.results.len(), 1);
        assert_eq!(small_search.results[0].name, "small.txt");

        db.verify_fts_integrity().unwrap();
    }

    #[test]
    fn indexes_text_markdown_rust_and_docx_for_search() {
        let temp = tempdir().unwrap();
        let root = temp.path();

        fs::write(root.join("notes.txt"), "alpha_needle in plain text").unwrap();
        fs::write(root.join("readme.md"), "# Heading\nbeta_needle in markdown").unwrap();
        fs::write(root.join("main.rs"), "fn gamma_needle() { println!(\"ok\"); }").unwrap();
        write_test_docx(&root.join("proposal.docx"), "delta_needle inside word document");

        let db = Database::open_in_memory().unwrap();
        let cfg = AppConfig {
            watch_dirs: vec![root.to_string_lossy().into_owned()],
            ..AppConfig::default()
        };
        let cancel = AtomicBool::new(false);

        let report = scan_root(&db, root, &cfg, &cancel).unwrap();
        assert_eq!(report.files_seen, 4);
        assert_eq!(report.inserted, 4);
        assert_eq!(report.layer2_extracted, 4);
        assert_eq!(report.errors, 0);

        for (query, expected_name) in [
            ("alpha_needle", "notes.txt"),
            ("beta_needle", "readme.md"),
            ("gamma_needle", "main.rs"),
            ("delta_needle", "proposal.docx"),
        ] {
            let res = search(&db, query, SearchOptions::default()).unwrap();
            assert_eq!(res.results.len(), 1, "expected 1 hit for {query}");
            assert_eq!(res.results[0].name, expected_name);
        }

        db.verify_fts_integrity().unwrap();
    }

    #[test]
    fn queues_png_images_for_ocr() {
        let temp = tempdir().unwrap();
        let root = temp.path();
        let png_path = root.join("receipt.png");
        fs::write(&png_path, b"\x89PNG\r\n\x1a\nfake_png_bytes").unwrap();

        let db = Database::open_in_memory().unwrap();
        let cfg = test_config(vec![root.to_string_lossy().into_owned()]);
        let cancel = AtomicBool::new(false);

        let report = scan_root(&db, root, &cfg, &cancel).unwrap();
        assert_eq!(report.files_seen, 1);
        assert_eq!(report.inserted, 1);
        assert_eq!(report.queued_for_ocr, 1);

        let pending = db.next_pending_ocr(10).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].name, "receipt.png");
        assert!(pending[0].needs_ocr);
        assert_eq!(pending[0].layer_status, LayerStatus::Metadata.as_i32());
    }

    #[test]
    fn incremental_rescan_handles_unchanged_modified_and_deleted_files() {
        let temp = tempdir().unwrap();
        let root = temp.path();

        let keep_path = root.join("keep.txt");
        let modify_path = root.join("modify.txt");
        let delete_path = root.join("delete.txt");

        fs::write(&keep_path, "unchanged_token").unwrap();
        fs::write(&modify_path, "initial_token").unwrap();
        fs::write(&delete_path, "obsolete_token").unwrap();

        let db = Database::open_in_memory().unwrap();
        let cfg = test_config(vec![root.to_string_lossy().into_owned()]);
        let cancel = AtomicBool::new(false);

        let first = scan_root(&db, root, &cfg, &cancel).unwrap();
        assert_eq!(first.inserted, 3);
        assert_eq!(first.layer2_extracted, 3);
        assert_eq!(first.deleted, 0);

        // Immediate rescan with no changes should skip all 3.
        let second = scan_root(&db, root, &cfg, &cancel).unwrap();
        assert_eq!(second.files_seen, 3);
        assert_eq!(second.unchanged, 3);
        assert_eq!(second.inserted, 0);
        assert_eq!(second.updated, 0);
        assert_eq!(second.layer2_extracted, 0);
        assert_eq!(second.deleted, 0);

        // Modify one file (size + mtime) and delete another.
        {
            let mut f = File::create(&modify_path).unwrap();
            f.write_all(b"updated_replacement_token with extra length").unwrap();
            let future_mtime = SystemTime::now() + Duration::from_secs(10);
            f.set_modified(future_mtime).unwrap();
        }
        fs::remove_file(&delete_path).unwrap();

        let third = scan_root(&db, root, &cfg, &cancel).unwrap();
        assert_eq!(third.files_seen, 2);
        assert_eq!(third.unchanged, 1);
        assert_eq!(third.updated, 1);
        assert_eq!(third.layer2_extracted, 1);
        assert_eq!(third.deleted, 1);

        assert!(search(&db, "initial_token", SearchOptions::default())
            .unwrap()
            .results
            .is_empty());
        assert_eq!(
            search(&db, "updated_replacement_token", SearchOptions::default())
                .unwrap()
                .results
                .len(),
            1
        );
        assert!(search(&db, "obsolete_token", SearchOptions::default())
            .unwrap()
            .results
            .is_empty());
        assert!(db
            .get_file_by_path(&delete_path.to_string_lossy())
            .unwrap()
            .is_none());

        db.verify_fts_integrity().unwrap();
    }

    #[test]
    fn is_path_excluded_ignores_excluded_ancestor_above_watch_dir() {
        let temp = tempdir().unwrap();
        let build_ancestor_watch = temp.path().join("build").join("watch_root");
        let target_ancestor_watch = temp.path().join("target").join("my_docs");
        fs::create_dir_all(build_ancestor_watch.join("docs")).unwrap();
        fs::create_dir_all(build_ancestor_watch.join("target")).unwrap();
        fs::create_dir_all(target_ancestor_watch.join("notes")).unwrap();

        let inside_build_ancestor = build_ancestor_watch.join("docs").join("a.txt");
        let excluded_inside_watch = build_ancestor_watch.join("target").join("out.txt");
        let inside_target_ancestor = target_ancestor_watch.join("notes").join("b.md");
        let excluded_ext = build_ancestor_watch.join("docs").join("app.exe");

        fs::write(&inside_build_ancestor, "hello").unwrap();
        fs::write(&excluded_inside_watch, "ignored").unwrap();
        fs::write(&inside_target_ancestor, "world").unwrap();

        let cfg = AppConfig {
            watch_dirs: vec![
                build_ancestor_watch.to_string_lossy().into_owned(),
                target_ancestor_watch.to_string_lossy().into_owned(),
            ],
            ..AppConfig::default()
        };

        assert!(!is_path_excluded(&inside_build_ancestor, &cfg));
        assert!(!is_path_excluded(&inside_target_ancestor, &cfg));
        assert!(is_path_excluded(&excluded_inside_watch, &cfg));
        assert!(is_path_excluded(&excluded_ext, &cfg));
        assert!(is_path_excluded(&build_ancestor_watch.join("target"), &cfg));
        assert!(!is_path_excluded(&build_ancestor_watch, &cfg));
    }

    #[test]
    fn index_single_file_and_incremental_dir_respect_exclusions() {
        let temp = tempdir().unwrap();
        let watch_root = temp.path().join("build").join("watch_root");
        fs::create_dir_all(watch_root.join("sub")).unwrap();
        fs::create_dir_all(watch_root.join("node_modules")).unwrap();

        let allowed_file = watch_root.join("sub").join("report.txt");
        let excluded_file = watch_root.join("node_modules").join("dep.txt");
        fs::write(&allowed_file, "single_file_searchable").unwrap();
        fs::write(&excluded_file, "should_not_index").unwrap();

        let db = Database::open_in_memory().unwrap();
        let cfg = test_config(vec![watch_root.to_string_lossy().into_owned()]);

        assert_eq!(
            index_single_file(&db, &excluded_file, &cfg).unwrap(),
            SingleFileOutcome::Excluded
        );
        assert_eq!(
            index_single_file(&db, &allowed_file, &cfg).unwrap(),
            SingleFileOutcome::Inserted
        );
        assert_eq!(
            index_single_file(&db, &allowed_file, &cfg).unwrap(),
            SingleFileOutcome::Unchanged
        );

        let cancel = AtomicBool::new(false);
        let extra_file = watch_root.join("sub").join("extra.txt");
        fs::write(&extra_file, "incremental_dir_searchable").unwrap();

        let inc_report = scan_directory_incremental(&db, &watch_root.join("sub"), &cfg, &cancel).unwrap();
        assert_eq!(inc_report.files_seen, 2);
        assert_eq!(inc_report.unchanged, 1);
        assert_eq!(inc_report.inserted, 1);
        assert_eq!(inc_report.deleted, 0);

        let hits = search(&db, "incremental_dir_searchable", SearchOptions::default()).unwrap();
        assert_eq!(hits.results.len(), 1);
    }
}
