export interface DocumentSummary {
  document_id: string;
  visible_name: string;
  doc_type: string;
  current_manifest: string;
  current_version_id: number;
  last_observed_at: string;
  parent: string | null;
  size_bytes: number;
  page_count: number | null;
  has_unpushed_changes: boolean;
}

export interface FolderEntry {
  folder_id: string;
  parent: string | null;
  visible_name: string;
  /** Local-only ordering hint within the parent's children. Lower
   *  comes first; ties break alphabetically. Not synced to the device. */
  sort_index: number;
}

/** Tally of children that were lifted out of a deleted folder.
 *  Mirrors `reenergyse_core::DeleteFolderOutcome`. The UI uses this
 *  to phrase the post-delete toast precisely. */
export interface DeleteFolderOutcome {
  folders_moved: number;
  documents_moved: number;
}

/** Summary of what "Revert unpushed changes" undid. Mirrors
 *  `reenergyse_core::RevertReport`. Imports are NOT counted —
 *  revert deliberately leaves locally-imported documents alone so
 *  the user doesn't lose a fresh PDF when reverting an unrelated
 *  folder edit. */
export interface RevertReport {
  folders_restored: number;
  folders_dropped: number;
  documents_rolled_back: number;
}

export type ArchiveReason = "local" | "device";

export interface ArchivedDocument {
  document_id: string;
  visible_name: string;
  doc_type: string;
  parent: string | null;
  manifest_hash: string;
  version_id: number;
  reason: ArchiveReason;
  archived_at: string;
}

export interface VersionEntry {
  id: number;
  document_id: string;
  manifest_hash: string;
  parent_version_id: number | null;
  observed_at: string;
  source: "pulled" | "imported" | "restored";
  note: string | null;
  total_size_bytes: number | null;
  file_count: number | null;
}

export interface ExportResult {
  path: string;
  file_count: number;
}

export interface ExportAsPdfsResult {
  exported: number;
  skipped: number;
  deleted: number;
  /** Documents that failed to render/write; the run continues past them. */
  failed: number;
  target_dir: string;
}

export interface ExportProgressEvent {
  current: number;
  total: number;
  current_file: string;
}

/// Paths returned by `ipc.prepareExportPdf`. `file` is the staged
/// document (passed as the `item` to the native drag-out plugin so
/// the OS sees a real file drop), `icon` is the drag-preview PNG
/// the plugin requires alongside it.
export interface ExportDragPaths {
  file: string;
  icon: string;
}

export interface LibrarySummary {
  path: string;
  document_count: number;
  version_count: number;
  blob_count: number;
  size_bytes: number;
}

export interface RecentLibraryEntry {
  path: string;
  label: string;
  last_opened: string;
  available: boolean;
  current: boolean;
}

export interface PickedLibraryDirectory {
  path: string;
  /** "empty" → directory exists but has no library.json yet (caller
   *  should prompt the user "create here?" before opening). "existing"
   *  → already a stamped reEnergyse library; open without further prompt. */
  kind: "empty" | "existing";
}

export interface DeviceInfo {
  model: string;
  serial: string | null;
  software_version: string | null;
}

export interface DeviceState {
  reachable: boolean;
  connected: boolean;
  info: DeviceInfo | null;
  has_stored_password: boolean;
  has_recorded_host_key: boolean;
  /** How the tablet is currently reachable; null when it isn't. */
  reachable_via: DeviceTransport | null;
  /** Transport of the live session; null when not connected. */
  connected_via: DeviceTransport | null;
  /** Address of the live session, else the reachable one, else USB. */
  endpoint: string;
  wifi_host: string | null;
  auto_connect: boolean;
}

export type DeviceTransport = "usb" | "wifi";

export type RemoteEntryKind = "folder" | "document";

export interface RemoteEntry {
  uuid: string;
  visible_name: string;
  doc_type: string;
  parent: string | null;
  kind: RemoteEntryKind;
  device_mtime_hint: string | null;
  metadata: unknown;
}

export type PlanItemStatus = "new" | "changed" | "unchanged" | "skipped";

export interface DocumentPlan {
  entry: RemoteEntry;
  status: PlanItemStatus;
  reason: string | null;
}

export interface PullPlan {
  items: DocumentPlan[];
}

export interface SyncReport {
  recorded: number;
  unchanged: number;
  skipped: number;
}

export interface PushReport {
  pushed: number;
  unchanged: number;
  skipped: number;
}

export interface TwoWayReport {
  pull: SyncReport;
  push: PushReport;
}

export type PushItemStatus = "outbound" | "unchanged" | "skipped";

export interface PushItem {
  document: DocumentSummary;
  status: PushItemStatus;
  reason: string | null;
}

export interface PushPlan {
  items: PushItem[];
  /** Folder creates/renames/deletes queued for the next push. Not in
   * `items` because they have no per-document progress events; exposed
   * here so the UI can count them when deciding whether to enable sync. */
  pending_folders: number;
}

export interface VerifyReport {
  manifests_total: number;
  manifests_ok: number;
  manifests_missing: number;
  manifests_invalid: number;
  blobs_total: number;
  blobs_missing: number;
  blobs_orphan: number;
  blobs_corrupted: number;
  missing_examples: string[];
  orphan_examples: string[];
}

export interface GarbageCollectReport {
  scanned: number;
  deleted: number;
  bytes_freed: number;
  errors: number;
}

export interface LogTail {
  lines: string[];
  log_dir: string | null;
}

export type ProgressEvent =
  | { kind: "plan_ready"; total_documents: number }
  | { kind: "document_started"; document_id: string; visible_name: string }
  | { kind: "file_fetched"; document_id: string; file: string; bytes: number; deduped: boolean }
  | { kind: "document_completed"; document_id: string; unchanged: boolean }
  | { kind: "document_skipped"; document_id: string; reason: string }
  | { kind: "warning"; message: string }
  | { kind: "done"; recorded: number; unchanged: number; skipped: number }
  | { kind: "cancelled" };
