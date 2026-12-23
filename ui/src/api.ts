import { invoke } from "@tauri-apps/api/core";
import type {
  AgentApp,
  AgentStatusItem,
  AppInfo,
  BlendMode,
  ClipSection,
  CodexModelOption,
  DragPayload,
  EditorSnapshot,
  ExportJobStatus,
  ExportSettings,
  InspectorClipboardStatus,
  LicenseBundle,
  LiveSyncPayload,
  MagicStatus,
  MagicTab,
  McpServerStatus,
  MediaAsset,
  MeterSnapshot,
  PlaybackStatus,
  Project,
  UpdateCheckResult,
  Waveform,
} from "./types";

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  editorSnapshot: () => invoke<EditorSnapshot>("editor_snapshot"),
  newTab: () => invoke<EditorSnapshot>("new_tab"),
  selectTab: (index: number) => invoke<EditorSnapshot>("select_tab", { index }),
  moveTab: (fromIndex: number, toIndex: number) =>
    invoke<EditorSnapshot>("move_tab", { fromIndex, toIndex }),
  closeTab: (index: number) => invoke<EditorSnapshot>("close_tab", { index }),
  closeOtherTabs: (index: number) => invoke<EditorSnapshot>("close_other_tabs", { index }),
  openProjectFile: (path: string) => invoke<EditorSnapshot>("open_project_file", { path }),
  saveProjectFile: (path?: string) => invoke<EditorSnapshot>("save_project_file", { path: path ?? null }),

  undo: () => invoke<EditorSnapshot>("project_undo"),
  redo: () => invoke<EditorSnapshot>("project_redo"),
  applyProject: (project: Project, live = false) =>
    invoke<EditorSnapshot>("project_apply", { project, live }),
  commitLive: () => invoke<EditorSnapshot>("project_commit_live"),
  setBlendPreview: (clipId: string | null, mode: BlendMode | null) =>
    invoke<void>("project_set_blend_preview", { clipId, mode }),
  flushDecoders: () => invoke<void>("project_flush_decoders"),
  setSelection: (ids: string[]) => invoke<void>("project_set_selection", { ids }),

  addAtPlayhead: (payload: DragPayload, playhead?: number) =>
    invoke<EditorSnapshot>("project_add_at_playhead", { payload, playhead: playhead ?? null }),
  dropPayload: (payload: DragPayload, start: number, trackId?: string) =>
    invoke<EditorSnapshot>("project_drop_payload", { payload, start, trackId: trackId ?? null }),
  splitAtPlayhead: (playhead?: number) =>
    invoke<EditorSnapshot>("project_split_at_playhead", { playhead: playhead ?? null }),
  splitClip: (clipId: string, timeSec: number) =>
    invoke<EditorSnapshot>("project_split_clip", { clipId, timeSec }),
  deleteSelection: (ripple = false) =>
    invoke<EditorSnapshot>("project_delete_selection", { ripple }),
  deleteAssets: (assetIds: string[]) =>
    invoke<EditorSnapshot>("project_delete_assets", { assetIds }),
  rippleTrim: (head: boolean, playhead?: number) =>
    invoke<EditorSnapshot>("project_ripple_trim", { head, playhead: playhead ?? null }),
  detachAudio: () => invoke<EditorSnapshot>("project_detach_audio"),
  duplicateSelection: () => invoke<EditorSnapshot>("project_duplicate_selection"),
  addDissolve: (playhead?: number) =>
    invoke<EditorSnapshot>("project_add_dissolve", { playhead: playhead ?? null }),
  freezeFrame: (hold?: number, playhead?: number) =>
    invoke<EditorSnapshot>("project_freeze_frame", { hold: hold ?? null, playhead: playhead ?? null }),
  reverseSelection: (asGroup = false) =>
    invoke<EditorSnapshot>("project_reverse_selection", { asGroup }),
  inspectorClipboard: () => invoke<InspectorClipboardStatus>("project_inspector_clipboard"),
  copyProperties: () => invoke<InspectorClipboardStatus>("project_copy_properties"),
  pasteProperties: () => invoke<EditorSnapshot>("project_paste_properties"),
  copySection: (section: ClipSection, clipId: string) =>
    invoke<InspectorClipboardStatus>("project_copy_section", { section, clipId }),
  pasteSection: () => invoke<EditorSnapshot>("project_paste_section"),
  copyGrade: () => invoke<InspectorClipboardStatus>("project_copy_grade"),
  resetAllEffects: () => invoke<EditorSnapshot>("project_reset_all_effects"),
  removeAllEffects: () => invoke<EditorSnapshot>("project_remove_all_effects"),
  closeAllGaps: () => invoke<EditorSnapshot>("project_close_all_gaps"),
  addTrack: (kind: "video" | "audio") => invoke<EditorSnapshot>("project_add_track", { kind }),
  deleteTrack: (trackId: string) => invoke<EditorSnapshot>("project_delete_track", { trackId }),
  addMarker: (timeSec: number, name: string, tint?: string) =>
    invoke<EditorSnapshot>("project_add_marker", { timeSec, name, tint: tint ?? "yellow" }),
  deleteMarker: (id: string) => invoke<EditorSnapshot>("project_delete_marker", { id }),
  setInOut: (inPoint: number | null, outPoint: number | null) =>
    invoke<EditorSnapshot>("project_set_in_out", { inPoint, outPoint }),

  playbackControl: (opts: {
    playing?: boolean;
    timeSec?: number;
    audibleScrub?: boolean;
    looping?: boolean;
  }) =>
    invoke<PlaybackStatus>("project_playback_control", {
      playing: opts.playing ?? null,
      timeSec: opts.timeSec ?? null,
      audibleScrub: opts.audibleScrub ?? null,
      looping: opts.looping ?? null,
    }),
  playbackStatus: () => invoke<PlaybackStatus>("project_playback_status"),
  audioMeters: () => invoke<MeterSnapshot>("audio_meters"),

  renderProjectFrame: (timeSec: number, width: number, height: number, scrubbing: boolean) =>
    invoke<ArrayBuffer>("project_render_frame", { timeSec, width, height, scrubbing }),
  setVideoScopesEnabled: (enabled: boolean) =>
    invoke<void>("project_set_video_scopes", { enabled }),
  videoScopes: () => invoke<ArrayBuffer>("project_video_scopes"),

  importMediaFiles: (paths: string[]) => invoke<MediaAsset[]>("import_media_files", { paths }),
  importSampleMedia: () => invoke<EditorSnapshot>("import_sample_media"),
  mediaThumbnailRaw: (assetId: string) => invoke<ArrayBuffer>("media_thumbnail", { assetId }),
  mediaWaveform: (assetId: string, reversed = false) =>
    invoke<Waveform | null>("media_waveform", { assetId, reversed }),
  mediaScrubStripRaw: (assetId: string, fraction: number) =>
    invoke<ArrayBuffer>("media_scrub_strip_frame", { assetId, fraction }),

  pickMediaFiles: () => invoke<string[]>("dialog_pick_media"),
  pickOpenProject: () => invoke<string | null>("dialog_open_project"),
  pickSaveProject: (defaultName?: string) =>
    invoke<string | null>("dialog_save_project", { defaultName: defaultName ?? null }),
  pickFolder: () => invoke<string | null>("dialog_pick_folder"),
  pickLut: () => invoke<string | null>("dialog_pick_lut"),
  builtInLooks: () => invoke<string[]>("built_in_looks"),
  defaultExportDir: () => invoke<string>("default_export_dir"),

  startExport: (settings: ExportSettings, outputPath: string) =>
    invoke<ExportJobStatus>("start_export", { settings, outputPath }),
  exportStatus: () => invoke<ExportJobStatus | null>("export_status"),
  cancelExport: () => invoke<boolean>("cancel_export"),

  mcpStatus: () => invoke<McpServerStatus>("mcp_status"),
  mcpSetEnabled: (enabled: boolean) => invoke<McpServerStatus>("mcp_set_enabled", { enabled }),
  mcpLiveSync: (sinceCursorSeq: number) =>
    invoke<LiveSyncPayload>("mcp_live_sync", { sinceCursorSeq }),
  agentConnectStatus: () => invoke<AgentStatusItem[]>("agent_connect_status"),
  agentConnect: (app: AgentApp) => invoke<AgentStatusItem[]>("agent_connect", { app }),
  agentDisconnect: (app: AgentApp) => invoke<AgentStatusItem[]>("agent_disconnect", { app }),
  getCodexModels: () => invoke<CodexModelOption[]>("get_codex_models"),

  magicStart: (
    tab: MagicTab,
    request: string,
    model?: string | null,
    effort?: string | null,
  ) =>
    invoke<MagicStatus>("magic_start", {
      tab,
      request,
      model: model ?? null,
      effort: effort ?? null,
    }),
  magicStatus: () => invoke<MagicStatus>("magic_status"),
  magicStop: () => invoke<MagicStatus>("magic_stop"),
  magicClearNote: () => invoke<MagicStatus>("magic_clear_note"),
  aiEnhanceVoice: (assetId: string) => invoke<boolean>("ai_enhance_voice", { assetId }),

  checkUpdates: (feedUrl?: string | null) =>
    invoke<UpdateCheckResult>("check_updates", { feedUrl: feedUrl ?? null }),
  downloadUpdate: (url: string, sha256?: string | null) =>
    invoke<string>("download_update", { url, sha256: sha256 ?? null }),
  getLicenses: () => invoke<LicenseBundle>("get_licenses"),
  openAppFolder: (which: "data" | "install") => invoke<void>("open_app_folder", { which }),
  openExternalUrl: (url: string) => invoke<void>("open_external_url", { url }),
};

// Client-side caches for PNG blob URLs, decoded HTMLImageElements, and Waveforms
const thumbUrlCache = new Map<string, string>();
const thumbImageCache = new Map<string, HTMLImageElement>();
const thumbInFlight = new Map<string, Promise<string | null>>();
const waveformCache = new Map<string, Waveform | null>();
const waveformInFlight = new Map<string, Promise<Waveform | null>>();

export async function getMediaThumbnailUrl(assetId: string): Promise<string | null> {
  const cached = thumbUrlCache.get(assetId);
  if (cached && thumbImageCache.has(assetId)) return cached;
  const pending = thumbInFlight.get(assetId);
  if (pending) return pending;

  const task = (async () => {
    try {
      let url = thumbUrlCache.get(assetId);
      if (!url) {
        const raw = await api.mediaThumbnailRaw(assetId);
        if (!raw || raw.byteLength < 16) return null;
        const blob = new Blob([raw], { type: "image/png" });
        url = URL.createObjectURL(blob);
        thumbUrlCache.set(assetId, url);
      }
      if (!thumbImageCache.has(assetId)) {
        await new Promise<void>((resolve) => {
          const img = new Image();
          img.onload = () => {
            thumbImageCache.set(assetId, img);
            resolve();
          };
          img.onerror = () => resolve();
          img.src = url!;
        });
      }
      return url;
    } catch {
      return null;
    } finally {
      thumbInFlight.delete(assetId);
    }
  })();

  thumbInFlight.set(assetId, task);
  return task;
}

export const getAssetThumbUrl = getMediaThumbnailUrl;

export async function getScrubStripFrameUrl(
  assetId: string,
  fraction: number,
): Promise<string | null> {
  try {
    const raw = await api.mediaScrubStripRaw(assetId, fraction);
    if (!raw || raw.byteLength < 16) return null;
    return URL.createObjectURL(new Blob([raw], { type: "image/png" }));
  } catch {
    return null;
  }
}

export function getCachedThumbImage(assetId: string): HTMLImageElement | undefined {
  return thumbImageCache.get(assetId);
}

export async function getMediaWaveformCached(
  assetId: string,
  reversed = false,
): Promise<Waveform | null> {
  const key = `${assetId}:${reversed ? "r" : "f"}`;
  if (waveformCache.has(key)) return waveformCache.get(key) ?? null;
  const pending = waveformInFlight.get(key);
  if (pending) return pending;

  const task = (async () => {
    try {
      const wf = await api.mediaWaveform(assetId, reversed);
      waveformCache.set(key, wf);
      return wf;
    } catch {
      return null;
    } finally {
      waveformInFlight.delete(key);
    }
  })();

  waveformInFlight.set(key, task);
  return task;
}

export function getCachedWaveform(assetId: string, reversed = false): Waveform | null | undefined {
  return waveformCache.get(`${assetId}:${reversed ? "r" : "f"}`);
}
