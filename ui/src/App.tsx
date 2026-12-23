import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api } from "./api";
import { AgentCursorOverlay, type LiveAgentCursor } from "./components/AgentCursorOverlay";
import { ExportSheet } from "./components/ExportSheet";
import { InspectorView } from "./components/InspectorView";
import { LibraryView } from "./components/LibraryView";
import { MagicPopover } from "./components/MagicPopover";
import { PreviewView } from "./components/PreviewView";
import { SettingsModal } from "./components/SettingsModal";
import { TimelinePanel } from "./components/TimelinePanel";
import { TopBar } from "./components/TopBar";
import {
  loadShortcutOverrides,
  matchShortcut,
  normalizeEventKey,
  saveShortcutOverrides,
  type ShortcutAction,
  type ShortcutOverrides,
} from "./shortcuts";
import {
  applyThemeToDocument,
  PALETTES,
  resolveTheme,
  type AppTheme,
  type MediaLayout,
  type TimeStyle,
} from "./theme";
import {
  projectDuration,
  type AppInfo,
  type ClipSection,
  type DragPayload,
  type EditorSnapshot,
  type EditorTool,
  type InspectorClipboardStatus,
  type MagicStatus,
  type MeterSnapshot,
  type Project,
  type SourceHoverPreview,
  type TabSummary,
} from "./types";

const MEDIA_FILE_RE =
  /\.(mp4|mov|mkv|webm|mxf|avi|wav|m4a|mp3|aac|flac|jpg|jpeg|png|webp)$/i;

const EMPTY_PROJECT: Project = {
  width: 1920,
  height: 1080,
  fps: 30,
  settingsLocked: false,
  videoTracks: [],
  audioTracks: [],
  clips: [],
  assets: [],
};

const EMPTY_METERS: MeterSnapshot = {
  master: { level: -60, peak: -60, clipped: false },
  tracks: {},
};

function readPref<T extends string>(key: string, fallback: T): T {
  try {
    return (localStorage.getItem(key) as T) || fallback;
  } catch {
    return fallback;
  }
}

export default function App() {
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [project, setProject] = useState<Project>(EMPTY_PROJECT);
  const [tabs, setTabs] = useState<TabSummary[]>([]);
  const [selection, setSelection] = useState<string[]>([]);
  const [mediaSelection, setMediaSelection] = useState<string[]>([]);
  const [playhead, setPlayhead] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [loop, setLoop] = useState(false);
  const [tool, setTool] = useState<EditorTool>("move");
  const [thumbnails, setThumbnails] = useState(true);
  const [followPlayhead, setFollowPlayhead] = useState(
    () => readPref("editmw.followPlayhead", "1") === "1",
  );
  const [snapping, setSnapping] = useState(true);
  const [sticky, setSticky] = useState(true);
  const [skimming, setSkimming] = useState(false);
  const [audioScrub, setAudioScrub] = useState(false);
  const [pps, setPps] = useState(72);
  const [scrollX, setScrollX] = useState(0);
  const [fullscreen, setFullscreen] = useState(false);
  const [meters, setMeters] = useState<MeterSnapshot>(EMPTY_METERS);
  const [sourceHover, setSourceHover] = useState<SourceHoverPreview | null>(null);
  const [dropHover, setDropHover] = useState(false);
  const [renderNonce, setRenderNonce] = useState(0);

  // Panel split sizes (matches ContentView.swift defaults)
  const [libraryWidth, setLibraryWidth] = useState(252);
  const [timelineHeight, setTimelineHeight] = useState(290);

  // User Preferences
  const [theme, setTheme] = useState<AppTheme>(() => readPref("editmw.theme", "dark"));
  const [mediaLayout, setMediaLayout] = useState<MediaLayout>(() =>
    readPref("editmw.mediaLayout", "thumbnails"),
  );
  const [timeStyle, setTimeStyle] = useState<TimeStyle>(() =>
    readPref("editmw.timeStyle", "timecode"),
  );
  const [autosave, setAutosave] = useState(() => readPref("editmw.autosave", "1") === "1");
  const [fcpxmlEnabled, setFcpxmlEnabled] = useState(
    () => readPref<string>("editmw.fcpxml", "0") === "1",
  );
  const [magicEnabled, setMagicEnabled] = useState(() => readPref("editmw.magic", "1") === "1");
  const [shortcutOverrides, setShortcutOverrides] = useState<ShortcutOverrides>(() =>
    loadShortcutOverrides(),
  );

  // Modals & Toasts
  const [showExport, setShowExport] = useState(false);
  const [showMagic, setShowMagic] = useState(false);
  const [magicStatus, setMagicStatus] = useState<MagicStatus>({
    running: false,
    toolCalls: 0,
    elapsedSec: 0,
    replaySteps: [],
  });
  const [liveCursors, setLiveCursors] = useState<LiveAgentCursor[]>([]);
  const lastSyncRevRef = useRef<number>(0);
  const lastCursorSeqRef = useRef<number>(0);
  const lastMagicRunningRef = useRef<boolean>(false);
  const [settingsTab, setSettingsTab] = useState<null | "general" | "shortcuts" | "magic" | "about">(
    null,
  );
  const [toast, setToast] = useState<string | null>(null);
  const toastTimer = useRef<number | null>(null);

  // Unified Inspector clipboard backed by Rust WorkspaceState (`8befbff`)
  const [inspClip, setInspClip] = useState<InspectorClipboardStatus>({
    canPasteProperties: false,
    pasteableSection: null,
    pasteableSectionLabel: null,
  });

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    if (toastTimer.current) window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToast(null), 3000);
  }, []);

  // Apply theme CSS vars
  const palette = useMemo(() => PALETTES[resolveTheme(theme)], [theme]);
  useEffect(() => {
    applyThemeToDocument(theme);
    try {
      localStorage.setItem("editmw.theme", theme);
    } catch {
      // ignore
    }
  }, [theme]);

  const applySnapshot = useCallback((snap: EditorSnapshot) => {
    setProject(snap.project);
    setTabs(snap.tabs);
    setSelection(snap.selection);
    setPlayhead(snap.playhead);
    setRenderNonce((n) => n + 1);
  }, []);

  // Initial load from Rust backend
  useEffect(() => {
    api
      .appInfo()
      .then((info) => {
        setAppInfo(info);
        if (info.p6_verify) setShowMagic(true);
        if (info.p7_verify) setSettingsTab("about");
      })
      .catch(() => {});
    api.editorSnapshot().then(applySnapshot).catch(() => {});
  }, [applySnapshot]);

  // Live MCP / Magic synchronization (updates timeline + AI cursors when Codex CLI edits!)
  useEffect(() => {
    const id = window.setInterval(async () => {
      try {
        const sync = await api.mcpLiveSync(lastCursorSeqRef.current);
        if (sync.projectRev > lastSyncRevRef.current) {
          lastSyncRevRef.current = sync.projectRev;
          const snap = await api.editorSnapshot();
          applySnapshot(snap);
        }
        if (sync.cursors.length > 0) {
          const maxSeq = sync.cursors.reduce((m, c) => Math.max(m, c.seq), lastCursorSeqRef.current);
          lastCursorSeqRef.current = maxSeq;
          const now = Date.now();
          setLiveCursors((prev) => {
            const byAgent = new Map(prev.map((c) => [c.agent, c]));
            for (const ev of sync.cursors) {
              byAgent.set(ev.agent, {
                id: `${ev.agent}-${ev.seq}`,
                agent: ev.agent,
                color: ev.color,
                label: ev.label,
                timeSec: ev.timeSec,
                track: ev.track,
                seenAtMs: now,
              });
            }
            return Array.from(byAgent.values());
          });
        }
      } catch {
        // ignore transient errors
      }
    }, 400);
    return () => window.clearInterval(id);
  }, [applySnapshot]);

  // Poll Magic status while a Magic edit is running, then animate replay steps on completion
  useEffect(() => {
    if (!magicStatus.running) {
      if (lastMagicRunningRef.current && magicStatus.replaySteps.length > 0) {
        magicStatus.replaySteps.slice(0, 6).forEach((step, i) => {
          window.setTimeout(() => {
            setLiveCursors([
              {
                id: `magic-${i}-${Date.now()}`,
                agent: step.agent,
                color: step.color,
                label: step.label,
                timeSec: step.timeSec,
                track: step.track,
                seenAtMs: Date.now(),
              },
            ]);
          }, i * 320);
        });
      }
      lastMagicRunningRef.current = false;
      return;
    }
    lastMagicRunningRef.current = true;
    const id = window.setInterval(async () => {
      try {
        const st = await api.magicStatus();
        setMagicStatus(st);
        if (!st.running) {
          const snap = await api.editorSnapshot();
          applySnapshot(snap);
        }
      } catch {
        // ignore
      }
    }, 250);
    return () => window.clearInterval(id);
  }, [magicStatus.running, magicStatus.replaySteps, applySnapshot]);

  // OS File Drag-and-Drop (Tauri 2 native drag-drop event -> import media or open .room)
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    try {
      getCurrentWebview()
        .onDragDropEvent(async (ev) => {
          const payload = ev.payload;
          if (payload.type === "over" || payload.type === "enter") {
            setDropHover(true);
          } else if (payload.type === "leave") {
            setDropHover(false);
          } else if (payload.type === "drop") {
            setDropHover(false);
            const paths = payload.paths ?? [];
            if (paths.length === 0) return;
            const roomFiles = paths.filter((p) => /\.(room|cutplay)$/i.test(p));
            const mediaFiles = paths.filter((p) => MEDIA_FILE_RE.test(p));
            for (const rf of roomFiles) {
              try {
                const snap = await api.openProjectFile(rf);
                applySnapshot(snap);
                showToast(`Opened ${rf.split(/[\\/]/).pop()}`);
              } catch (err) {
                showToast(`Open failed: ${String(err)}`);
              }
            }
            if (mediaFiles.length > 0) {
              try {
                const added = await api.importMediaFiles(mediaFiles);
                const snap = await api.editorSnapshot();
                applySnapshot(snap);
                showToast(`Imported ${added.length} file${added.length === 1 ? "" : "s"}`);
              } catch (err) {
                showToast(`Import failed: ${String(err)}`);
              }
            }
          }
        })
        .then((fn) => {
          unlisten = fn;
        })
        .catch(() => {});
    } catch {
      // running outside Tauri webview (e.g. browser preview)
    }
    return () => unlisten?.();
  }, [applySnapshot, showToast]);

  // Keep Rust AudioEngine loop flag in sync immediately when toggled (paused or playing)
  useEffect(() => {
    api.playbackControl({ looping: loop }).catch(() => {});
  }, [loop]);

  // Real-time playback polling & audio meters
  useEffect(() => {
    if (!playing) return;
    let alive = true;
    const dur = projectDuration(project);
    const id = window.setInterval(async () => {
      if (!alive) return;
      try {
        const [st, m] = await Promise.all([api.playbackStatus(), api.audioMeters()]);
        if (!alive) return;
        setMeters(m);
        const endLimit =
          project.outPoint !== undefined
            ? project.outPoint
            : Math.max(dur, 0.1);
        if (!st.playing && !loop) {
          setPlaying(false);
          setPlayhead(st.timeSec);
        } else if (dur > 0 && st.timeSec >= endLimit) {
          if (loop) {
            setPlayhead(st.timeSec);
          } else {
            await api.playbackControl({ playing: false, timeSec: endLimit, looping: false });
            setPlaying(false);
            setPlayhead(endLimit);
          }
        } else {
          setPlayhead(st.timeSec);
        }
      } catch {
        // ignore
      }
    }, 33);
    return () => {
      alive = false;
      window.clearInterval(id);
    };
  }, [playing, project, loop]);

  // Selection sync
  const handleSelectClips = useCallback((ids: string[]) => {
    setSelection(ids);
    api
      .setSelection(ids)
      .then(() => api.inspectorClipboard().then(setInspClip))
      .catch(() => {});
  }, []);

  // Seek / Playback helpers
  const handleSeek = useCallback(
    async (t: number, audible = false) => {
      const clamped = Math.max(0, t);
      setPlayhead(clamped);
      try {
        await api.playbackControl({
          playing: playing ? false : undefined,
          timeSec: clamped,
          audibleScrub: audible,
        });
        if (playing) setPlaying(false);
      } catch {
        // ignore
      }
    },
    [playing],
  );

  const handleTogglePlay = useCallback(async () => {
    const next = !playing;
    const dur = projectDuration(project);
    let startT = playhead;
    if (next && dur > 0 && playhead >= dur - 0.02) {
      startT = project.inPoint ?? 0;
    }
    setPlaying(next);
    setPlayhead(startT);
    try {
      await api.playbackControl({ playing: next, timeSec: startT, looping: loop });
      if (!next) {
        setMeters(EMPTY_METERS);
      }
    } catch {
      // ignore
    }
  }, [playing, playhead, project, loop]);

  const handleStepFrames = useCallback(
    (delta: number) => {
      const step = 1 / Math.max(1, project.fps || 30);
      handleSeek(Math.max(0, playhead + delta * step), audioScrub);
    },
    [playhead, project.fps, handleSeek, audioScrub],
  );

  const handleJumpEdit = useCallback(
    (forward: boolean) => {
      const cuts = new Set<number>([0, projectDuration(project)]);
      for (const c of project.clips) {
        cuts.add(c.start);
        cuts.add(c.start + c.duration);
      }
      const sorted = Array.from(cuts).sort((a, b) => a - b);
      const eps = 1e-3;
      const target = forward
        ? sorted.find((t) => t > playhead + eps) ?? sorted[sorted.length - 1]
        : [...sorted].reverse().find((t) => t < playhead - eps) ?? 0;
      handleSeek(target, false);
    },
    [playhead, project, handleSeek],
  );

  // Project live/mutate wrappers
  const pendingLiveRef = useRef<Project | null>(null);
  const editChainRef = useRef(Promise.resolve());

  const enqueueEdit = useCallback((task: () => Promise<void>) => {
    editChainRef.current = editChainRef.current.then(task).catch(() => {});
  }, []);

  const flushPendingLive = useCallback(async () => {
    while (pendingLiveRef.current) {
      const next = pendingLiveRef.current;
      pendingLiveRef.current = null;
      await api.applyProject(next, true);
      setRenderNonce((n) => n + 1);
    }
  }, []);

  const handleLiveProject = useCallback(
    (next: Project) => {
      setProject(next);
      pendingLiveRef.current = next;
      enqueueEdit(flushPendingLive);
    },
    [enqueueEdit, flushPendingLive],
  );

  const handleCommitProject = useCallback(() => {
    enqueueEdit(async () => {
      await flushPendingLive();
      applySnapshot(await api.commitLive());
    });
  }, [applySnapshot, enqueueEdit, flushPendingLive]);

  const handleMutateProject = useCallback(
    (next: Project) => {
      setProject(next);
      enqueueEdit(async () => {
        await flushPendingLive();
        applySnapshot(await api.applyProject(next, false));
      });
    },
    [applySnapshot, enqueueEdit, flushPendingLive],
  );

  // File / Import / Tab actions
  const handleImportMedia = useCallback(async () => {
    try {
      const paths = await api.pickMediaFiles();
      if (!paths || paths.length === 0) return;
      const added = await api.importMediaFiles(paths);
      const snap = await api.editorSnapshot();
      applySnapshot(snap);
      showToast(`Imported ${added.length} media file${added.length === 1 ? "" : "s"}`);
    } catch (err) {
      showToast(`Import error: ${String(err)}`);
    }
  }, [applySnapshot, showToast]);

  const handleImportSamples = useCallback(async () => {
    try {
      const snap = await api.importSampleMedia();
      applySnapshot(snap);
      showToast(`Loaded ${snap.project.assets.length} test clips`);
    } catch (err) {
      showToast(String(err));
    }
  }, [applySnapshot, showToast]);

  const handleOpenProject = useCallback(async () => {
    const path = await api.pickOpenProject();
    if (!path) return;
    try {
      const snap = await api.openProjectFile(path);
      applySnapshot(snap);
      showToast(`Opened ${path.split(/[\\/]/).pop()}`);
    } catch (err) {
      showToast(`Open failed: ${String(err)}`);
    }
  }, [applySnapshot, showToast]);

  const handleSaveProject = useCallback(
    async (saveAs = false) => {
      const active = tabs.find((t) => t.active);
      let path = saveAs ? null : active?.filePath ?? null;
      if (!path) {
        path = await api.pickSaveProject(active?.title || "Untitled");
        if (!path) return;
      }
      try {
        const snap = await api.saveProjectFile(path);
        applySnapshot(snap);
        showToast(`Saved ${path.split(/[\\/]/).pop()}`);
      } catch (err) {
        showToast(`Save failed: ${String(err)}`);
      }
    },
    [tabs, applySnapshot, showToast],
  );

  const handleZoomToFit = useCallback(() => {
    const dur = Math.max(4, projectDuration(project));
    const approxWidth = Math.max(400, window.innerWidth - 200);
    setPps(Math.max(8, Math.min(200, (approxWidth - 40) / dur)));
    setScrollX(0);
  }, [project]);

  // Unified Copy/Paste Properties, Grade & Individual Sections (`8befbff`)
  const handleCopyProperties = useCallback(() => {
    api
      .copyProperties()
      .then((st) => {
        setInspClip(st);
        showToast("Copied clip properties");
      })
      .catch(() => {});
  }, [showToast]);

  const handlePasteProperties = useCallback(() => {
    api
      .pasteProperties()
      .then((snap) => {
        applySnapshot(snap);
        showToast("Pasted clip properties");
      })
      .catch(() => {});
  }, [applySnapshot, showToast]);

  const handleCopyGrade = useCallback(() => {
    api
      .copyGrade()
      .then((st) => {
        setInspClip(st);
        showToast("Copied grade");
      })
      .catch(() => {});
  }, [showToast]);

  const handlePasteGrade = useCallback(() => {
    api
      .pasteSection()
      .then((snap) => {
        applySnapshot(snap);
        showToast("Pasted grade");
      })
      .catch(() => {});
  }, [applySnapshot, showToast]);

  const handleCopySection = useCallback(
    (section: ClipSection, clipId: string) => {
      api
        .copySection(section, clipId)
        .then((st) => {
          setInspClip(st);
          showToast(`Copied ${section}`);
        })
        .catch(() => {});
    },
    [showToast],
  );

  const handlePasteSection = useCallback(() => {
    api
      .pasteSection()
      .then((snap) => {
        applySnapshot(snap);
        showToast(
          inspClip.pasteableSectionLabel
            ? `Pasted ${inspClip.pasteableSectionLabel}`
            : "Pasted settings",
        );
      })
      .catch(() => {});
  }, [applySnapshot, inspClip.pasteableSectionLabel, showToast]);

  // Unified Shortcut Dispatcher (exact match of ContentView.swift KeyCommands.perform)
  const runAction = useCallback(
    async (action: ShortcutAction) => {
      switch (action) {
        case "new":
          applySnapshot(await api.newTab());
          break;
        case "open":
          await handleOpenProject();
          break;
        case "save":
          await handleSaveProject(false);
          break;
        case "saveAs":
          await handleSaveProject(true);
          break;
        case "importMedia":
          await handleImportMedia();
          break;
        case "export":
          setShowExport(true);
          break;
        case "settings":
          setSettingsTab("general");
          break;
        case "closeTab": {
          const idx = tabs.findIndex((t) => t.active);
          if (idx >= 0) applySnapshot(await api.closeTab(idx));
          break;
        }
        case "previousTab": {
          const idx = tabs.findIndex((t) => t.active);
          if (tabs.length > 1) applySnapshot(await api.selectTab((idx - 1 + tabs.length) % tabs.length));
          break;
        }
        case "nextTab": {
          const idx = tabs.findIndex((t) => t.active);
          if (tabs.length > 1) applySnapshot(await api.selectTab((idx + 1) % tabs.length));
          break;
        }
        case "undo":
          applySnapshot(await api.undo());
          break;
        case "redo":
          applySnapshot(await api.redo());
          break;
        case "playPause":
          await handleTogglePlay();
          break;
        case "stepBack":
          handleStepFrames(-1);
          break;
        case "stepForward":
          handleStepFrames(1);
          break;
        case "previousEdit":
          handleJumpEdit(false);
          break;
        case "nextEdit":
          handleJumpEdit(true);
          break;
        case "goToStart":
          handleSeek(0, false);
          break;
        case "goToEnd":
          handleSeek(projectDuration(project), false);
          break;
        case "loop":
          setLoop((v) => !v);
          break;
        case "fullScreenViewer":
          setFullscreen((v) => !v);
          break;
        case "selectTool":
          setTool("move");
          break;
        case "cutTool":
          setTool("cut");
          break;
        case "split":
          applySnapshot(await api.splitAtPlayhead(playhead));
          break;
        case "addDissolve":
          applySnapshot(await api.addDissolve(playhead));
          break;
        case "detachAudio":
          applySnapshot(await api.detachAudio());
          break;
        case "duplicate":
          applySnapshot(await api.duplicateSelection());
          break;
        case "freezeFrame":
          applySnapshot(await api.freezeFrame(2.0, playhead));
          break;
        case "reverse":
          applySnapshot(await api.reverseSelection());
          break;
        case "copyProperties":
          handleCopyProperties();
          break;
        case "pasteProperties":
          handlePasteProperties();
          break;
        case "copyGrade":
          handleCopyGrade();
          break;
        case "pasteGrade":
          handlePasteGrade();
          break;
        case "delete":
          if (selection.length > 0) applySnapshot(await api.deleteSelection(false));
          else if (mediaSelection.length > 0) {
            applySnapshot(await api.deleteAssets(mediaSelection));
            setMediaSelection([]);
          }
          break;
        case "rippleDelete":
          applySnapshot(await api.deleteSelection(true));
          break;
        case "rippleTrimStart":
          applySnapshot(await api.rippleTrim(true, playhead));
          break;
        case "rippleTrimEnd":
          applySnapshot(await api.rippleTrim(false, playhead));
          break;
        case "addText":
          applySnapshot(await api.addAtPlayhead({ kind: "text" }, playhead));
          break;
        case "addMarker":
          applySnapshot(await api.addMarker(playhead, "", "yellow"));
          break;
        case "setIn":
          applySnapshot(await api.setInOut(playhead, project.outPoint ?? null));
          break;
        case "setOut":
          applySnapshot(await api.setInOut(project.inPoint ?? null, playhead));
          break;
        case "clearInOut":
          applySnapshot(await api.setInOut(null, null));
          break;
        case "zoomIn":
          setPps((p) => Math.min(400, p * 1.4));
          break;
        case "zoomOut":
          setPps((p) => Math.max(8, p / 1.4));
          break;
        case "zoomToFit":
          handleZoomToFit();
          break;
        case "snapping":
          setSnapping((v) => !v);
          break;
        case "sticky":
          setSticky((v) => !v);
          break;
        case "skimming":
          setSkimming((v) => !v);
          break;
        case "audioScrubbing":
          setAudioScrub((v) => !v);
          break;
      }
    },
    [
      applySnapshot,
      handleOpenProject,
      handleSaveProject,
      handleImportMedia,
      tabs,
      handleTogglePlay,
      handleStepFrames,
      handleJumpEdit,
      handleSeek,
      project,
      playhead,
      handleCopyProperties,
      handlePasteProperties,
      handleCopyGrade,
      handlePasteGrade,
      selection,
      mediaSelection,
      handleZoomToFit,
    ],
  );

  // Global keyboard listener
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (settingsTab !== null || showExport) {
        if (e.key === "Escape") {
          setSettingsTab(null);
          setShowExport(false);
        }
        return;
      }
      if (showMagic && e.key === "Escape") {
        setShowMagic(false);
        return;
      }
      const tag = (e.target as HTMLElement | null)?.tagName;
      const isTextInput = tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
      if (e.key === "Escape") {
        if (fullscreen) {
          setFullscreen(false);
        } else {
          handleSelectClips([]);
          setMediaSelection([]);
          setTool("move");
        }
        return;
      }
      const combo = normalizeEventKey(e);
      if (!combo) return;
      if (isTextInput && !combo.ctrl && !combo.alt) return;
      const action = matchShortcut(combo, shortcutOverrides);
      if (!action) return;
      e.preventDefault();
      runAction(action);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [settingsTab, showExport, fullscreen, shortcutOverrides, runAction, handleSelectClips]);

  // Draggable splitters
  const startLibraryResize = (e: React.MouseEvent) => {
    e.preventDefault();
    const startX = e.clientX;
    const initW = libraryWidth;
    const onMove = (ev: MouseEvent) => {
      setLibraryWidth(Math.max(190, Math.min(440, initW + (ev.clientX - startX))));
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const startTimelineResize = (e: React.MouseEvent) => {
    e.preventDefault();
    const startY = e.clientY;
    const initH = timelineHeight;
    const onMove = (ev: MouseEvent) => {
      const maxH = Math.max(200, window.innerHeight - 240);
      setTimelineHeight(Math.max(170, Math.min(maxH, initH - (ev.clientY - startY))));
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  return (
    <div className="app-shell">
      {/* Top Bar with EditMW logo, TabStrip, Magic, Export & Settings */}
      <TopBar
        tabs={tabs}
        onSelectTab={(i) => api.selectTab(i).then(applySnapshot)}
        onMoveTab={(from, to) => api.moveTab(from, to).then(applySnapshot)}
        onNewTab={() => api.newTab().then(applySnapshot)}
        onCloseTab={(i) => api.closeTab(i).then(applySnapshot)}
        onCloseOtherTabs={(i) => api.closeOtherTabs(i).then(applySnapshot)}
        onOpenProject={handleOpenProject}
        onSaveProject={handleSaveProject}
        onImportMedia={handleImportMedia}
        onImportSamples={handleImportSamples}
        onUndo={() => api.undo().then(applySnapshot)}
        onRedo={() => api.redo().then(applySnapshot)}
        onOpenMagic={() => setShowMagic((v) => !v)}
        onOpenExport={() => setShowExport(true)}
        onOpenSettings={() => setSettingsTab("general")}
        magicEnabled={magicEnabled}
        magicStatus={magicStatus}
        magicOpen={showMagic}
      />

      {/* Upper 3-column workspace: Library | Preview | Inspector */}
      <div className="workspace-upper">
        <LibraryView
          width={libraryWidth}
          assets={project.assets}
          layout={mediaLayout}
          mediaSelection={mediaSelection}
          onSelectMedia={setMediaSelection}
          onAddPayload={(p: DragPayload) =>
            api.addAtPlayhead(p, playhead).then(applySnapshot)
          }
          onImportFiles={handleImportMedia}
          onImportSamples={handleImportSamples}
          onDeleteAssets={(ids) => {
            api.deleteAssets(ids).then(applySnapshot);
            setMediaSelection([]);
          }}
          onHoverPreview={setSourceHover}
          dropHover={dropHover}
        />

        <div className="splitter-v" onMouseDown={startLibraryResize} />

        <PreviewView
          project={project}
          playhead={playhead}
          renderNonce={renderNonce}
          playing={playing}
          loop={loop}
          selection={selection}
          timeStyle={timeStyle}
          fullscreen={fullscreen}
          meters={meters}
          sourceHover={sourceHover}
          onTogglePlay={handleTogglePlay}
          onSeek={(t) => handleSeek(t, false)}
          onStep={handleStepFrames}
          onToggleLoop={() => setLoop((v) => !v)}
          onToggleFullscreen={() => setFullscreen((v) => !v)}
          onImportMedia={handleImportMedia}
          onLiveProject={handleLiveProject}
          onCommitProject={handleCommitProject}
        />

        <InspectorView
          project={project}
          selection={selection}
          onLiveProject={handleLiveProject}
          onCommitProject={handleCommitProject}
          onMutateProject={handleMutateProject}
          onRequestRender={() => setRenderNonce((n) => n + 1)}
          onFreezeFrame={() => api.freezeFrame(2.0, playhead).then(applySnapshot)}
          onReverse={(asGroup) => api.reverseSelection(Boolean(asGroup)).then(applySnapshot)}
          onDetachAudio={() => api.detachAudio().then(applySnapshot)}
          onCopyProperties={handleCopyProperties}
          onPasteProperties={handlePasteProperties}
          onCopyGrade={handleCopyGrade}
          onPasteGrade={handlePasteGrade}
          onCopySection={handleCopySection}
          onPasteSection={handlePasteSection}
          hasCopiedProps={inspClip.canPasteProperties || Boolean(inspClip.pasteableSection)}
          hasCopiedGrade={inspClip.pasteableSection === "grade"}
          pasteableSectionLabel={inspClip.pasteableSectionLabel}
        />
      </div>

      {/* Horizontal Splitter */}
      <div className="splitter-h" onMouseDown={startTimelineResize} />

      {/* Bottom Multi-Track Timeline */}
      <TimelinePanel
        height={timelineHeight}
        project={project}
        palette={palette}
        playhead={playhead}
        playing={playing}
        selection={selection}
        tool={tool}
        followPlayhead={followPlayhead}
        thumbnails={thumbnails}
        snapping={snapping}
        sticky={sticky}
        skimming={skimming}
        audioScrub={audioScrub}
        timeStyle={timeStyle}
        meters={meters}
        pps={pps}
        scrollX={scrollX}
        onSetPps={setPps}
        onSetScrollX={setScrollX}
        onZoomToFit={handleZoomToFit}
        onSetTool={setTool}
        onToggleFollowPlayhead={() =>
          setFollowPlayhead((v) => {
            const next = !v;
            try {
              localStorage.setItem("editmw.followPlayhead", next ? "1" : "0");
            } catch {
              // ignore
            }
            return next;
          })
        }
        onToggleThumbnails={() => setThumbnails((v) => !v)}
        onToggleSnapping={() => setSnapping((v) => !v)}
        onToggleSticky={() => setSticky((v) => !v)}
        onToggleSkimming={() => setSkimming((v) => !v)}
        onToggleAudioScrub={() => setAudioScrub((v) => !v)}
        onSelect={handleSelectClips}
        onSeek={handleSeek}
        onSplitAtPlayhead={() => api.splitAtPlayhead(playhead).then(applySnapshot)}
        onSplitClip={(id, t) => api.splitClip(id, t).then(applySnapshot)}
        onDeleteSelection={(r) => api.deleteSelection(Boolean(r)).then(applySnapshot)}
        onDetachAudio={() => api.detachAudio().then(applySnapshot)}
        onDuplicate={() => api.duplicateSelection().then(applySnapshot)}
        onFreezeFrame={() => api.freezeFrame(2.0, playhead).then(applySnapshot)}
        onReverse={() => api.reverseSelection().then(applySnapshot)}
        onAddDissolve={() => api.addDissolve(playhead).then(applySnapshot)}
        onCloseAllGaps={() => api.closeAllGaps().then(applySnapshot)}
        onAddTrack={(k) => api.addTrack(k).then(applySnapshot)}
        onDeleteTrack={(id) => api.deleteTrack(id).then(applySnapshot)}
        onAddMarker={(t) => api.addMarker(t, "", "yellow").then(applySnapshot)}
        onClearInOut={() => api.setInOut(null, null).then(applySnapshot)}
        onDropPayload={(payload, start, trackId) =>
          api.dropPayload(payload, start, trackId).then(applySnapshot)
        }
        onLiveProject={handleLiveProject}
        onCommitProject={handleCommitProject}
        onMutateProject={handleMutateProject}
      />

      {/* Modals & Popovers */}
      {showMagic && (
        <MagicPopover
          magicStatus={magicStatus}
          onMagicStatusChange={setMagicStatus}
          onUndo={() => api.undo().then(applySnapshot)}
          onOpenAgentSettings={() => setSettingsTab("magic")}
          onClose={() => setShowMagic(false)}
          onToast={showToast}
        />
      )}

      <AgentCursorOverlay
        cursors={liveCursors}
        pps={pps}
        scrollX={scrollX}
        timelineHeight={timelineHeight}
      />

      {showExport && (
        <ExportSheet
          project={project}
          fcpxmlEnabled={fcpxmlEnabled}
          onClose={() => setShowExport(false)}
          onToast={showToast}
        />
      )}

      {settingsTab && (
        <SettingsModal
          initialTab={settingsTab}
          theme={theme}
          onSetTheme={setTheme}
          mediaLayout={mediaLayout}
          onSetMediaLayout={(l) => {
            setMediaLayout(l);
            localStorage.setItem("editmw.mediaLayout", l);
          }}
          timeStyle={timeStyle}
          onSetTimeStyle={(s) => {
            setTimeStyle(s);
            localStorage.setItem("editmw.timeStyle", s);
          }}
          autosave={autosave}
          onSetAutosave={(v) => {
            setAutosave(v);
            localStorage.setItem("editmw.autosave", v ? "1" : "0");
          }}
          fcpxmlEnabled={fcpxmlEnabled}
          onSetFcpxmlEnabled={(v) => {
            setFcpxmlEnabled(v);
            localStorage.setItem("editmw.fcpxml", v ? "1" : "0");
          }}
          magicEnabled={magicEnabled}
          onSetMagicEnabled={(v) => {
            setMagicEnabled(v);
            localStorage.setItem("editmw.magic", v ? "1" : "0");
          }}
          shortcutOverrides={shortcutOverrides}
          onUpdateShortcuts={(ov) => {
            setShortcutOverrides(ov);
            saveShortcutOverrides(ov);
          }}
          appInfo={appInfo}
          onClose={() => setSettingsTab(null)}
        />
      )}

      {toast && <div className="toast-banner">{toast}</div>}
    </div>
  );
}
