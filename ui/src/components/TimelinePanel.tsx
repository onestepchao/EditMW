import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  getCachedThumbImage,
  getCachedWaveform,
  getMediaThumbnailUrl,
  getMediaWaveformCached,
} from "../api";
import {
  CLIP_FLAT_COLORS,
  formatTime,
  type Palette,
  type TimeStyle,
} from "../theme";
import {
  clipDisplayName,
  MARKER_HEX,
  projectDuration,
  type Clip,
  type DragPayload,
  type EditorTool,
  type MeterSnapshot,
  type Project,
  type Track,
} from "../types";
import {
  CursorIcon,
  EyeIcon,
  FitHorizontalIcon,
  LockIcon,
  ScissorsIcon,
} from "./Icons";

const RULER_H = 26;
const ZONE_H = 26;
const DIVIDER_H = 9;
const ROW_GAP = 1;
const ROW_H = 54;

type RowLayout = {
  track: Track;
  label: string;
  y: number;
  h: number;
  kind: "video" | "audio";
};

function buildTimelineRows(project: Project): {
  rows: RowLayout[];
  videoZoneY: number;
  dividerY: number;
  audioZoneY: number;
  contentH: number;
} {
  const rows: RowLayout[] = [];
  let y = 0;
  const videoZoneY = y;
  y += ZONE_H;
  for (let i = project.videoTracks.length - 1; i >= 0; i--) {
    const tr = project.videoTracks[i];
    rows.push({ track: tr, label: `V${i + 1}`, y, h: ROW_H, kind: "video" });
    y += ROW_H + ROW_GAP;
  }
  const dividerY = y;
  y += DIVIDER_H;
  for (let i = 0; i < project.audioTracks.length; i++) {
    const tr = project.audioTracks[i];
    rows.push({ track: tr, label: `A${i + 1}`, y, h: ROW_H, kind: "audio" });
    y += ROW_H + ROW_GAP;
  }
  const audioZoneY = y;
  y += ZONE_H;
  return { rows, videoZoneY, dividerY, audioZoneY, contentH: y };
}

type TimelinePanelProps = {
  height: number;
  project: Project;
  palette: Palette;
  playhead: number;
  playing: boolean;
  selection: string[];
  tool: EditorTool;
  followPlayhead: boolean;
  thumbnails: boolean;
  snapping: boolean;
  sticky: boolean;
  skimming: boolean;
  audioScrub: boolean;
  timeStyle: TimeStyle;
  meters: MeterSnapshot | null;
  pps: number;
  scrollX: number;
  onSetPps: (pps: number) => void;
  onSetScrollX: (x: number) => void;
  onZoomToFit: () => void;
  onSetTool: (t: EditorTool) => void;
  onToggleFollowPlayhead: () => void;
  onToggleThumbnails: () => void;
  onToggleSnapping: () => void;
  onToggleSticky: () => void;
  onToggleSkimming: () => void;
  onToggleAudioScrub: () => void;
  onSelect: (ids: string[]) => void;
  onSeek: (t: number, audible?: boolean) => void;
  onSplitAtPlayhead: () => void;
  onSplitClip: (clipId: string, timeSec: number) => void;
  onDeleteSelection: (ripple?: boolean) => void;
  onDetachAudio: () => void;
  onDuplicate: () => void;
  onFreezeFrame: () => void;
  onReverse: () => void;
  onAddDissolve: () => void;
  onCloseAllGaps: () => void;
  onAddTrack: (kind: "video" | "audio") => void;
  onDeleteTrack: (trackId: string) => void;
  onAddMarker: (t: number) => void;
  onClearInOut: () => void;
  onDropPayload: (payload: DragPayload, start: number, trackId?: string) => void;
  onLiveProject: (p: Project) => void;
  onCommitProject: () => void;
  onMutateProject: (p: Project) => void;
};

type DragOp =
  | { kind: "scrub" }
  | {
      kind: "move";
      clipIds: string[];
      anchorClipId: string;
      startMouseX: number;
      startMouseY: number;
      origClips: Map<string, { start: number; trackID: string }>;
      projectSnap: Project;
    }
  | {
      kind: "trimHead" | "trimTail";
      clipIds: string[];
      anchorClipId: string;
      startMouseX: number;
      origClips: Map<string, { start: number; duration: number; sourceStart: number }>;
      rightNeighbors: Map<string, number>;
      projectSnap: Project;
    }
  | {
      kind: "fadeIn" | "fadeOut";
      clipId: string;
      startMouseX: number;
      origFade: number;
      clipDuration: number;
      projectSnap: Project;
    }
  | {
      kind: "marquee";
      x0: number;
      y0: number;
      x1: number;
      y1: number;
    };

export function TimelinePanel(props: TimelinePanelProps) {
  const {
    height,
    project,
    palette,
    playhead,
    playing,
    selection,
    tool,
    followPlayhead,
    thumbnails,
    snapping,
    sticky,
    skimming,
    audioScrub,
    timeStyle,
    meters,
    pps,
    scrollX,
    onSetPps,
    onSetScrollX,
    onZoomToFit,
    onSetTool,
    onToggleFollowPlayhead,
    onToggleThumbnails,
    onToggleSnapping,
    onToggleSticky,
    onToggleSkimming,
    onToggleAudioScrub,
    onSelect,
    onSeek,
    onSplitAtPlayhead,
    onSplitClip,
    onDeleteSelection,
    onDetachAudio,
    onDuplicate,
    onFreezeFrame,
    onReverse,
    onAddDissolve,
    onCloseAllGaps,
    onAddTrack,
    onDeleteTrack,
    onAddMarker,
    onClearInOut,
    onDropPayload,
    onLiveProject,
    onCommitProject,
    onMutateProject,
  } = props;

  const stageRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [canvasSize, setCanvasSize] = useState({ w: 900, h: 200 });
  const [scrollY, setScrollY] = useState(0);
  const [hoverTime, setHoverTime] = useState<number | null>(null);
  const [snapLine, setSnapLine] = useState<number | null>(null);
  const [dropGhost, setDropGhost] = useState<{ t: number; trackId?: string } | null>(null);
  const [assetLoadTick, setAssetLoadTick] = useState(0);
  const [renamingTrackId, setRenamingTrackId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState("");
  const [ctx, setCtx] = useState<{ x: number; y: number; clipId?: string; timeSec: number } | null>(
    null,
  );
  const dragRef = useRef<DragOp | null>(null);
  const followPausedRef = useRef(false);

  const layout = useMemo(() => buildTimelineRows(project), [project]);
  const hasNamedTrack = useMemo(
    () =>
      renamingTrackId !== null ||
      project.videoTracks.some((t) => Boolean(t.name)) ||
      project.audioTracks.some((t) => Boolean(t.name)),
    [project.videoTracks, project.audioTracks, renamingTrackId],
  );
  const headerWidth = hasNamedTrack ? 228 : 176;
  const totalDur = useMemo(() => Math.max(20, projectDuration(project) + 8), [project]);

  // Reset temporary manual-scroll pause whenever playback starts or Follow is turned on
  useEffect(() => {
    if (playing && followPlayhead) {
      followPausedRef.current = false;
    }
  }, [playing, followPlayhead]);

  // Smoothly scroll timeline tracks to keep playhead centered once past the midline
  useEffect(() => {
    if (!playing || !followPlayhead || followPausedRef.current) return;
    const absX = playhead * pps;
    const halfW = canvasSize.w * 0.5;
    const maxScroll = Math.max(0, totalDur * pps - canvasSize.w);
    const target = absX > halfW ? Math.min(maxScroll, absX - halfW) : 0;
    if (Math.abs(target - scrollX) >= 0.5) {
      onSetScrollX(target);
    }
  }, [playing, followPlayhead, playhead, pps, canvasSize.w, totalDur, scrollX, onSetScrollX]);

  // Preload thumbnails & waveforms for clips currently on the timeline.
  // Always attaches to deduplicated promises so React 19 StrictMode double-mounts never miss redraws.
  useEffect(() => {
    let alive = true;
    let alreadyCachedAny = false;
    for (const c of project.clips) {
      if (!c.assetID) continue;
      if (c.kind === "audio") {
        const cached = getCachedWaveform(c.assetID, Boolean(c.reversed));
        if (cached === undefined) {
          getMediaWaveformCached(c.assetID, Boolean(c.reversed)).then(() => {
            if (alive) setAssetLoadTick((n) => n + 1);
          });
        } else if (cached !== null) {
          alreadyCachedAny = true;
        }
      } else if (c.kind === "video" || c.kind === "image") {
        if (!getCachedThumbImage(c.assetID)) {
          getMediaThumbnailUrl(c.assetID).then(() => {
            if (alive) setAssetLoadTick((n) => n + 1);
          });
        } else {
          alreadyCachedAny = true;
        }
      }
    }
    if (alreadyCachedAny) {
      setAssetLoadTick((n) => n + 1);
    }
    return () => {
      alive = false;
    };
  }, [project.clips]);

  // Measure canvas stage
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const ro = new ResizeObserver((entries) => {
      const r = entries[0]?.contentRect;
      if (r && r.width > 0 && r.height > 0) {
        setCanvasSize({ w: Math.floor(r.width), h: Math.floor(r.height) });
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    const close = () => setCtx(null);
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, []);

  const timeToX = useCallback((t: number) => t * pps - scrollX, [pps, scrollX]);
  const xToTime = useCallback((x: number) => Math.max(0, (x + scrollX) / pps), [pps, scrollX]);

  const linkedIds = useCallback(
    (seedIds: string[]): string[] => {
      const set = new Set(seedIds);
      const links = new Set<string>();
      for (const c of project.clips) {
        if (set.has(c.id) && c.linkID) links.add(c.linkID);
      }
      if (links.size > 0) {
        for (const c of project.clips) {
          if (c.linkID && links.has(c.linkID)) set.add(c.id);
        }
      }
      return Array.from(set);
    },
    [project.clips],
  );

  const rowAtY = useCallback(
    (localY: number): RowLayout | null => {
      const cy = localY - RULER_H + scrollY;
      for (const r of layout.rows) {
        if (cy >= r.y && cy <= r.y + r.h) return r;
      }
      return null;
    },
    [layout.rows, scrollY],
  );

  const clipRect = useCallback(
    (c: Clip): { x: number; y: number; w: number; h: number } | null => {
      const row = layout.rows.find((r) => r.track.id === c.trackID);
      if (!row) return null;
      const x = timeToX(c.start);
      const w = Math.max(4, c.duration * pps);
      const y = RULER_H + row.y - scrollY + 2;
      const h = row.h - 4;
      return { x, y, w, h };
    },
    [layout.rows, timeToX, pps, scrollY],
  );

  const hitClip = useCallback(
    (mx: number, my: number): { clip: Clip; part: "body" | "head" | "tail" | "fadeIn" | "fadeOut" } | null => {
      for (let i = project.clips.length - 1; i >= 0; i--) {
        const c = project.clips[i];
        const r = clipRect(c);
        if (!r) continue;
        if (mx < r.x - 4 || mx > r.x + r.w + 4 || my < r.y || my > r.y + r.h) continue;
        // Fade handles near top corners
        const fadeInX = r.x + Math.min(r.w * 0.45, c.fadeIn * pps);
        const fadeOutX = r.x + r.w - Math.min(r.w * 0.45, c.fadeOut * pps);
        if (my <= r.y + 14) {
          if (Math.abs(mx - fadeInX) <= 7 && r.w > 26) return { clip: c, part: "fadeIn" };
          if (Math.abs(mx - fadeOutX) <= 7 && r.w > 26) return { clip: c, part: "fadeOut" };
        }
        if (mx <= r.x + 7 && r.w > 14) return { clip: c, part: "head" };
        if (mx >= r.x + r.w - 7 && r.w > 14) return { clip: c, part: "tail" };
        return { clip: c, part: "body" };
      }
      return null;
    },
    [project.clips, clipRect, pps],
  );

  // Snap helper
  const snapTime = useCallback(
    (t: number, ignoreIds: Set<string>): { t: number; snapped: number | null } => {
      if (!snapping) return { t: Math.max(0, t), snapped: null };
      const thresholdSec = 8 / pps;
      const targets: number[] = [0, playhead];
      if (project.inPoint !== undefined) targets.push(project.inPoint);
      if (project.outPoint !== undefined) targets.push(project.outPoint);
      for (const m of project.markers ?? []) targets.push(m.time);
      for (const c of project.clips) {
        if (ignoreIds.has(c.id)) continue;
        targets.push(c.start, c.start + c.duration);
      }
      let best = t;
      let bestDist = thresholdSec;
      let snapped: number | null = null;
      for (const cand of targets) {
        const d = Math.abs(cand - t);
        if (d < bestDist) {
          bestDist = d;
          best = cand;
          snapped = cand;
        }
      }
      return { t: Math.max(0, best), snapped };
    },
    [snapping, pps, playhead, project],
  );

  // Draw the high-DPI Timeline Canvas
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const { w, h } = canvasSize;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
      canvas.width = Math.round(w * dpr);
      canvas.height = Math.round(h * dpr);
    }
    const ctx2d = canvas.getContext("2d");
    if (!ctx2d) return;
    ctx2d.save();
    ctx2d.scale(dpr, dpr);

    // 1. Background
    ctx2d.fillStyle = palette.bg;
    ctx2d.fillRect(0, 0, w, h);

    // 2. Track lanes (clipped below ruler)
    ctx2d.save();
    ctx2d.beginPath();
    ctx2d.rect(0, RULER_H, w, h - RULER_H);
    ctx2d.clip();

    layout.rows.forEach((row, idx) => {
      const ry = RULER_H + row.y - scrollY;
      ctx2d.fillStyle = idx % 2 === 0 ? palette.lane : palette.laneAlt;
      ctx2d.fillRect(0, ry, w, row.h);
      ctx2d.fillStyle = `rgba(${palette.inkRgb}, 0.04)`;
      ctx2d.fillRect(0, ry + row.h, w, 1);
      if (row.track.locked) {
        ctx2d.fillStyle = `rgba(${palette.inkRgb}, 0.025)`;
        ctx2d.fillRect(0, ry, w, row.h);
      }
    });

    // Video / Audio divider band
    const divY = RULER_H + layout.dividerY - scrollY;
    ctx2d.fillStyle = `rgba(${palette.inkRgb}, 0.055)`;
    ctx2d.fillRect(0, divY + Math.floor(DIVIDER_H / 2), w, 1);

    // Empty timeline hint
    if (project.clips.length === 0) {
      ctx2d.fillStyle = palette.hint;
      ctx2d.font = '500 12px "Segoe UI", sans-serif';
      ctx2d.textAlign = "center";
      ctx2d.fillText("Drag clips from Media or double-click to build your edit", w * 0.5, RULER_H + 64);
      ctx2d.textAlign = "left";
    }

    // 3. Clips
    const selSet = new Set(selection);
    for (const c of project.clips) {
      const r = clipRect(c);
      if (!r || r.x + r.w < -10 || r.x > w + 10) continue;
      const isSelected = selSet.has(c.id);

      // Rounded rect path
      const rad = 5;
      ctx2d.save();
      ctx2d.beginPath();
      ctx2d.roundRect(r.x, r.y, r.w, r.h, rad);
      ctx2d.clip();

      // Base fill
      if (!thumbnails) {
        ctx2d.fillStyle = CLIP_FLAT_COLORS[c.kind];
      } else if (c.kind === "audio") {
        ctx2d.fillStyle = palette.audio;
      } else if (c.kind === "text") {
        ctx2d.fillStyle = palette.textClip;
      } else if (c.kind === "solid") {
        ctx2d.fillStyle = `rgb(${Math.round(c.color.r * 255)}, ${Math.round(c.color.g * 255)}, ${Math.round(c.color.b * 255)})`;
      } else {
        ctx2d.fillStyle = palette.video;
      }
      ctx2d.fillRect(r.x, r.y, r.w, r.h);

      // Filmstrip thumbnails for video/image clips when Strip is ON
      if (thumbnails && (c.kind === "video" || c.kind === "image") && c.assetID) {
        const img = getCachedThumbImage(c.assetID);
        if (img && img.complete && img.naturalWidth > 0) {
          const tileW = Math.max(44, (r.h * img.naturalWidth) / Math.max(1, img.naturalHeight));
          const startTile = Math.max(0, Math.floor((-r.x) / tileW));
          const endTile = Math.min(Math.ceil(r.w / tileW), Math.ceil((w - r.x) / tileW) + 1);
          for (let ti = startTile; ti < endTile; ti++) {
            ctx2d.drawImage(img, r.x + ti * tileW, r.y, tileW, r.h);
          }
          // Subtle top dark scrim for crisp title legibility
          const grad = ctx2d.createLinearGradient(0, r.y, 0, r.y + 22);
          grad.addColorStop(0, "rgba(0,0,0,0.68)");
          grad.addColorStop(1, "rgba(0,0,0,0)");
          ctx2d.fillStyle = grad;
          ctx2d.fillRect(r.x, r.y, r.w, 22);
        }
      }

      // Audio waveform polygon (matching screenshot.webp's crisp bottom-anchored waveform!)
      if (c.kind === "audio" && c.assetID) {
        const wf = getCachedWaveform(c.assetID, Boolean(c.reversed));
        if (wf && wf.peaks.length > 0) {
          const gainLin = Math.pow(10, (c.gainDB || 0) / 20);
          const stepPx = 2;
          const xStart = Math.max(r.x, 0);
          const xEnd = Math.min(r.x + r.w, w);
          const peakRate = wf.peaksPerSecond || 100;
          const speed = Math.max(0.05, c.speed || 1);
          const pts: [number, number][] = [];
          for (let px = xStart; px <= xEnd; px += stepPx) {
            const t0 = c.sourceStart + ((px - r.x) / pps) * speed;
            const t1 = c.sourceStart + ((px + stepPx - r.x) / pps) * speed;
            const idx0 = Math.max(0, Math.floor(t0 * peakRate));
            const idx1 = Math.min(wf.peaks.length - 1, Math.max(idx0, Math.floor(t1 * peakRate)));
            let rawPeak = 0;
            for (let i = idx0; i <= idx1; i++) {
              if (wf.peaks[i] > rawPeak) rawPeak = wf.peaks[i];
            }
            const peak = Math.min(1, rawPeak * gainLin);
            const barH = Math.max(1, peak * (r.h - 16));
            pts.push([px, r.y + r.h - barH]);
          }
          if (pts.length > 0) {
            ctx2d.fillStyle = "rgba(217, 217, 214, 0.42)";
            ctx2d.beginPath();
            ctx2d.moveTo(xStart, r.y + r.h);
            for (const [px, py] of pts) ctx2d.lineTo(px, py);
            ctx2d.lineTo(xEnd, r.y + r.h);
            ctx2d.closePath();
            ctx2d.fill();

            ctx2d.strokeStyle = "rgba(235, 235, 232, 0.72)";
            ctx2d.lineWidth = 1;
            ctx2d.beginPath();
            pts.forEach(([px, py], i) => {
              if (i === 0) ctx2d.moveTo(px, py);
              else ctx2d.lineTo(px, py);
            });
            ctx2d.stroke();
          }
        }
      }

      // Transition-in diagonal hatch (matching screenshot.webp!)
      if (c.transitionIn && c.transitionIn.duration > 0) {
        const tw = Math.min(r.w, c.transitionIn.duration * pps);
        ctx2d.save();
        ctx2d.fillStyle = "rgba(0,0,0,0.42)";
        ctx2d.fillRect(r.x, r.y, tw, r.h);
        ctx2d.strokeStyle = "rgba(255,255,255,0.45)";
        ctx2d.lineWidth = 1;
        for (let hx = -r.h; hx < tw + r.h; hx += 6) {
          ctx2d.beginPath();
          ctx2d.moveTo(r.x + hx, r.y + r.h);
          ctx2d.lineTo(r.x + hx + r.h, r.y);
          ctx2d.stroke();
        }
        ctx2d.restore();
      }

      // Fade-in / Fade-out curves & handle dots
      if (c.fadeIn > 0.01) {
        const fw = Math.min(r.w * 0.5, c.fadeIn * pps);
        ctx2d.strokeStyle = "rgba(255,255,255,0.82)";
        ctx2d.lineWidth = 1.25;
        ctx2d.beginPath();
        ctx2d.moveTo(r.x, r.y + r.h);
        ctx2d.quadraticCurveTo(r.x + fw * 0.35, r.y + r.h * 0.25, r.x + fw, r.y + 4);
        ctx2d.stroke();
        ctx2d.fillStyle = "#FFFFFF";
        ctx2d.beginPath();
        ctx2d.arc(r.x + fw, r.y + 5, 3, 0, Math.PI * 2);
        ctx2d.fill();
      }
      if (c.fadeOut > 0.01) {
        const fw = Math.min(r.w * 0.5, c.fadeOut * pps);
        ctx2d.strokeStyle = "rgba(255,255,255,0.82)";
        ctx2d.lineWidth = 1.25;
        ctx2d.beginPath();
        ctx2d.moveTo(r.x + r.w - fw, r.y + 4);
        ctx2d.quadraticCurveTo(r.x + r.w - fw * 0.35, r.y + r.h * 0.25, r.x + r.w, r.y + r.h);
        ctx2d.stroke();
        ctx2d.fillStyle = "#FFFFFF";
        ctx2d.beginPath();
        ctx2d.arc(r.x + r.w - fw, r.y + 5, 3, 0, Math.PI * 2);
        ctx2d.fill();
      }

      // Clip title & compact badges (color-wheel dot without "Graded" text per upstream 198c9a8)
      if (r.w > 22) {
        const name = clipDisplayName(project, c);
        const extras: string[] = [];
        if (c.kind === "audio" && Math.abs(c.gainDB) > 0.05) {
          extras.push(`${c.gainDB > 0 ? "+" : ""}${c.gainDB.toFixed(1)} dB`);
        }
        if (c.eq?.on && (c.eq.cutRumble || Math.abs(c.eq.bass) > 0.05 || Math.abs(c.eq.mid) > 0.05 || Math.abs(c.eq.treble) > 0.05)) {
          extras.push("EQ");
        }
        if (c.reversed) extras.push("Rev");
        if (c.freeze) extras.push("Freeze");
        if (Math.abs((c.speed || 1) - 1) > 0.02) extras.push(`${c.speed.toFixed(1)}×`);
        const label = extras.length > 0 ? `${name} · ${extras.join(" · ")}` : name;

        const hasGrade = Boolean(
          (c.grade && !c.grade.off) ||
            (c.hueSaturation && c.hueSaturation.on) ||
            (c.levels && c.levels.on),
        );
        let textX = r.x + 7;
        if (hasGrade && r.w > 30) {
          const cx = r.x + 11;
          const cy = r.y + 9.5;
          const segs = ["#FF4D4D", "#FFD24D", "#4CE07A", "#4DA6FF", "#C36BFF"];
          const step = (Math.PI * 2) / segs.length;
          for (let si = 0; si < segs.length; si++) {
            ctx2d.beginPath();
            ctx2d.moveTo(cx, cy);
            ctx2d.arc(cx, cy, 4.2, si * step, (si + 1) * step);
            ctx2d.closePath();
            ctx2d.fillStyle = segs[si];
            ctx2d.fill();
          }
          textX = r.x + 19;
        }

        ctx2d.font = '500 10.5px "Segoe UI", sans-serif';
        ctx2d.fillStyle = "rgba(255,255,255,0.92)";
        ctx2d.fillText(label, textX, r.y + 13, Math.max(8, r.x + r.w - textX - 6));
      }

      ctx2d.restore();

      // Clip border
      ctx2d.beginPath();
      ctx2d.roundRect(r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1, rad);
      ctx2d.strokeStyle = isSelected ? palette.selection : palette.clipStroke;
      ctx2d.lineWidth = isSelected ? 2 : 1;
      ctx2d.stroke();
    }

    // Drop ghost from Library
    if (dropGhost) {
      const gx = timeToX(dropGhost.t);
      const row = dropGhost.trackId
        ? layout.rows.find((r) => r.track.id === dropGhost.trackId)
        : layout.rows[layout.rows.length - 1];
      if (row) {
        const gy = RULER_H + row.y - scrollY + 2;
        ctx2d.fillStyle = "rgba(255, 74, 28, 0.22)";
        ctx2d.strokeStyle = palette.accent;
        ctx2d.lineWidth = 1.5;
        ctx2d.fillRect(gx, gy, Math.max(40, 4 * pps), row.h - 4);
        ctx2d.strokeRect(gx, gy, Math.max(40, 4 * pps), row.h - 4);
      }
    }

    // Marquee selection box
    if (dragRef.current?.kind === "marquee") {
      const m = dragRef.current;
      const mx = Math.min(m.x0, m.x1);
      const my = Math.min(m.y0, m.y1);
      const mw = Math.abs(m.x1 - m.x0);
      const mh = Math.abs(m.y1 - m.y0);
      ctx2d.fillStyle = "rgba(255,255,255,0.08)";
      ctx2d.strokeStyle = "rgba(255,255,255,0.5)";
      ctx2d.lineWidth = 1;
      ctx2d.fillRect(mx, my, mw, mh);
      ctx2d.strokeRect(mx, my, mw, mh);
    }

    // Snap guide line
    if (snapLine !== null) {
      const sx = Math.round(timeToX(snapLine)) + 0.5;
      ctx2d.strokeStyle = "#F2C14E";
      ctx2d.lineWidth = 1;
      ctx2d.beginPath();
      ctx2d.moveTo(sx, RULER_H);
      ctx2d.lineTo(sx, h);
      ctx2d.stroke();
    }

    ctx2d.restore(); // end track clip

    // 4. Time Ruler
    ctx2d.fillStyle = palette.panel;
    ctx2d.fillRect(0, 0, w, RULER_H);
    ctx2d.fillStyle = `rgba(${palette.inkRgb}, ${palette.strokeAlpha})`;
    ctx2d.fillRect(0, RULER_H - 1, w, 1);

    // In/Out shaded band in ruler
    if (project.inPoint !== undefined || project.outPoint !== undefined) {
      const ix = timeToX(project.inPoint ?? 0);
      const ox = timeToX(project.outPoint ?? projectDuration(project));
      if (ox > ix) {
        ctx2d.fillStyle = "rgba(242, 193, 78, 0.22)";
        ctx2d.fillRect(ix, 0, ox - ix, RULER_H);
        ctx2d.fillStyle = "#F2C14E";
        ctx2d.fillRect(ix, 0, 2, RULER_H);
        ctx2d.fillRect(ox - 2, 0, 2, RULER_H);
      }
    }

    // Adaptive ruler ticks
    const targetTickPx = 76;
    const rawStep = targetTickPx / pps;
    const niceSteps = [0.1, 0.25, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300];
    const majorStep = niceSteps.find((s) => s >= rawStep) ?? 300;
    const minorCount = majorStep >= 1 ? 5 : 4;
    const minorStep = majorStep / minorCount;

    const firstSec = Math.max(0, Math.floor(xToTime(0) / majorStep) * majorStep);
    const lastSec = xToTime(w) + majorStep;
    ctx2d.font = '500 10px "Cascadia Mono", Consolas, monospace';
    ctx2d.fillStyle = palette.textFaint;

    for (let t = firstSec; t <= lastSec; t += majorStep) {
      const tx = Math.round(timeToX(t)) + 0.5;
      ctx2d.strokeStyle = `rgba(${palette.inkRgb}, 0.2)`;
      ctx2d.lineWidth = 1;
      ctx2d.beginPath();
      ctx2d.moveTo(tx, RULER_H - 9);
      ctx2d.lineTo(tx, RULER_H);
      ctx2d.stroke();

      const mm = Math.floor(t / 60);
      const ss = Math.floor(t % 60);
      const lbl =
        majorStep < 1
          ? `${mm}:${String(ss).padStart(2, "0")}.${Math.round((t % 1) * 10)}`
          : `${mm}:${String(ss).padStart(2, "0")}`;
      ctx2d.fillText(lbl, tx + 4, 13);

      for (let m = 1; m < minorCount; m++) {
        const mx = Math.round(timeToX(t + m * minorStep)) + 0.5;
        ctx2d.strokeStyle = `rgba(${palette.inkRgb}, 0.09)`;
        ctx2d.beginPath();
        ctx2d.moveTo(mx, RULER_H - 5);
        ctx2d.lineTo(mx, RULER_H);
        ctx2d.stroke();
      }
    }

    // Markers
    for (const m of project.markers ?? []) {
      const mx = timeToX(m.time);
      if (mx < -10 || mx > w + 10) continue;
      ctx2d.fillStyle = MARKER_HEX[m.tint] ?? "#F2B33D";
      ctx2d.beginPath();
      ctx2d.moveTo(mx - 4, 3);
      ctx2d.lineTo(mx + 4, 3);
      ctx2d.lineTo(mx + 4, 10);
      ctx2d.lineTo(mx, 14);
      ctx2d.lineTo(mx - 4, 10);
      ctx2d.closePath();
      ctx2d.fill();
    }

    // Skim / Cut hover line
    if (hoverTime !== null && (skimming || tool === "cut")) {
      const hx = Math.round(timeToX(hoverTime)) + 0.5;
      ctx2d.strokeStyle =
        tool === "cut" ? palette.accent : `rgba(${palette.inkRgb}, 0.35)`;
      ctx2d.lineWidth = 1;
      ctx2d.setLineDash(tool === "cut" ? [3, 3] : []);
      ctx2d.beginPath();
      ctx2d.moveTo(hx, RULER_H);
      ctx2d.lineTo(hx, h);
      ctx2d.stroke();
      ctx2d.setLineDash([]);
    }

    // 5. Playhead needle & vertical line (#FF4A1C)
    const px = Math.round(timeToX(playhead)) + 0.5;
    if (px >= -10 && px <= w + 10) {
      ctx2d.fillStyle = palette.accent;
      ctx2d.beginPath();
      ctx2d.moveTo(px - 5.5, 0);
      ctx2d.lineTo(px + 5.5, 0);
      ctx2d.lineTo(px + 5.5, 8);
      ctx2d.lineTo(px, 14);
      ctx2d.lineTo(px - 5.5, 8);
      ctx2d.closePath();
      ctx2d.fill();

      ctx2d.strokeStyle = palette.accent;
      ctx2d.lineWidth = 1.5;
      ctx2d.beginPath();
      ctx2d.moveTo(px, 12);
      ctx2d.lineTo(px, h);
      ctx2d.stroke();
    }

    ctx2d.restore();
  }, [
    canvasSize,
    palette,
    layout,
    project,
    selection,
    playhead,
    pps,
    scrollX,
    scrollY,
    thumbnails,
    hoverTime,
    skimming,
    tool,
    snapLine,
    dropGhost,
    assetLoadTick,
    timeToX,
    xToTime,
    clipRect,
  ]);

  // Pointer interactions on the canvas
  const handleCanvasMouseDown = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (e.button !== 0) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    const t = xToTime(mx);

    // 1. Clicking ruler -> seek/scrub
    if (my <= RULER_H) {
      onSeek(t, audioScrub);
      dragRef.current = { kind: "scrub" };
      const onMove = (ev: MouseEvent) => {
        const nx = ev.clientX - rect.left;
        onSeek(xToTime(nx), audioScrub);
      };
      const onUp = () => {
        dragRef.current = null;
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
      return;
    }

    // 2. Hit test clips
    const hit = hitClip(mx, my);

    // Cut tool splits clicked clip right at cursor!
    if (tool === "cut" && hit) {
      onSplitClip(hit.clip.id, t);
      return;
    }

    if (hit) {
      const trackLocked =
        project.videoTracks.find((tr) => tr.id === hit.clip.trackID)?.locked ||
        project.audioTracks.find((tr) => tr.id === hit.clip.trackID)?.locked;

      // Selection update
      let nextSel: string[];
      if (e.shiftKey || e.ctrlKey || e.metaKey) {
        const group = linkedIds([hit.clip.id]);
        if (selection.includes(hit.clip.id)) {
          nextSel = selection.filter((id) => !group.includes(id));
        } else {
          nextSel = Array.from(new Set([...selection, ...group]));
        }
      } else if (selection.includes(hit.clip.id)) {
        nextSel = selection;
      } else {
        nextSel = linkedIds([hit.clip.id]);
      }
      onSelect(nextSel);

      if (trackLocked) return;

      // Fade handle drag
      if (hit.part === "fadeIn" || hit.part === "fadeOut") {
        const op: DragOp = {
          kind: hit.part,
          clipId: hit.clip.id,
          startMouseX: e.clientX,
          origFade: hit.part === "fadeIn" ? hit.clip.fadeIn : hit.clip.fadeOut,
          clipDuration: hit.clip.duration,
          projectSnap: project,
        };
        dragRef.current = op;
        const onMove = (ev: MouseEvent) => {
          const dt = (ev.clientX - op.startMouseX) / pps;
          const val = Math.max(
            0,
            Math.min(
              op.clipDuration * 0.5,
              op.kind === "fadeIn" ? op.origFade + dt : op.origFade - dt,
            ),
          );
          const next: Project = {
            ...op.projectSnap,
            clips: op.projectSnap.clips.map((c) =>
              c.id === op.clipId
                ? {
                    ...c,
                    fadeIn: op.kind === "fadeIn" ? val : c.fadeIn,
                    fadeOut: op.kind === "fadeOut" ? val : c.fadeOut,
                  }
                : c,
            ),
          };
          onLiveProject(next);
        };
        const onUp = () => {
          dragRef.current = null;
          window.removeEventListener("mousemove", onMove);
          window.removeEventListener("mouseup", onUp);
          onCommitProject();
        };
        window.addEventListener("mousemove", onMove);
        window.addEventListener("mouseup", onUp);
        return;
      }

      // Trim head / tail drag
      if (hit.part === "head" || hit.part === "tail") {
        const group = linkedIds([hit.clip.id]);
        const origClips = new Map<string, { start: number; duration: number; sourceStart: number }>();
        const rightNeighbors = new Map<string, number>();
        for (const c of project.clips) {
          if (group.includes(c.id)) {
            origClips.set(c.id, {
              start: c.start,
              duration: c.duration,
              sourceStart: c.sourceStart,
            });
          }
        }
        // Record clips starting right after trimmed clip on same track for Sticky mode
        if (sticky && hit.part === "tail") {
          for (const gid of group) {
            const gc = project.clips.find((x) => x.id === gid);
            if (!gc) continue;
            const gEnd = gc.start + gc.duration;
            for (const other of project.clips) {
              if (!group.includes(other.id) && other.trackID === gc.trackID && other.start >= gEnd - 0.02) {
                rightNeighbors.set(other.id, other.start);
              }
            }
          }
        }
        const op: DragOp = {
          kind: hit.part === "head" ? "trimHead" : "trimTail",
          clipIds: group,
          anchorClipId: hit.clip.id,
          startMouseX: e.clientX,
          origClips,
          rightNeighbors,
          projectSnap: project,
        };
        dragRef.current = op;
        const ignoreSet = new Set(group);
        const onMove = (ev: MouseEvent) => {
          const rawDt = (ev.clientX - op.startMouseX) / pps;
          const anchorOrig = op.origClips.get(op.anchorClipId)!;
          let dt = rawDt;
          if (op.kind === "trimHead") {
            const snapped = snapTime(anchorOrig.start + rawDt, ignoreSet);
            setSnapLine(snapped.snapped);
            dt = snapped.t - anchorOrig.start;
            dt = Math.min(dt, anchorOrig.duration - 0.1);
            dt = Math.max(dt, -anchorOrig.sourceStart);
            dt = Math.max(dt, -anchorOrig.start);
          } else {
            const snapped = snapTime(anchorOrig.start + anchorOrig.duration + rawDt, ignoreSet);
            setSnapLine(snapped.snapped);
            dt = snapped.t - (anchorOrig.start + anchorOrig.duration);
            dt = Math.max(dt, -(anchorOrig.duration - 0.1));
          }
          const next: Project = {
            ...op.projectSnap,
            clips: op.projectSnap.clips.map((c) => {
              const orig = op.origClips.get(c.id);
              if (orig) {
                if (op.kind === "trimHead") {
                  return {
                    ...c,
                    start: Math.max(0, orig.start + dt),
                    duration: Math.max(0.1, orig.duration - dt),
                    sourceStart: Math.max(0, orig.sourceStart + dt * (c.speed || 1)),
                  };
                }
                return { ...c, duration: Math.max(0.1, orig.duration + dt) };
              }
              const rStart = op.rightNeighbors.get(c.id);
              if (rStart !== undefined && op.kind === "trimTail") {
                return { ...c, start: Math.max(0, rStart + dt) };
              }
              return c;
            }),
          };
          onLiveProject(next);
        };
        const onUp = () => {
          dragRef.current = null;
          setSnapLine(null);
          window.removeEventListener("mousemove", onMove);
          window.removeEventListener("mouseup", onUp);
          onCommitProject();
        };
        window.addEventListener("mousemove", onMove);
        window.addEventListener("mouseup", onUp);
        return;
      }

      // Move clip(s) drag
      const moveIds = linkedIds(nextSel);
      const origClips = new Map<string, { start: number; trackID: string }>();
      for (const c of project.clips) {
        if (moveIds.includes(c.id)) {
          origClips.set(c.id, { start: c.start, trackID: c.trackID });
        }
      }
      const op: DragOp = {
        kind: "move",
        clipIds: moveIds,
        anchorClipId: hit.clip.id,
        startMouseX: e.clientX,
        startMouseY: e.clientY,
        origClips,
        projectSnap: project,
      };
      dragRef.current = op;
      const ignoreSet = new Set(moveIds);
      const anchorKind = hit.clip.kind === "audio" ? "audio" : "video";
      const onMove = (ev: MouseEvent) => {
        const rawDt = (ev.clientX - op.startMouseX) / pps;
        const anchorOrig = op.origClips.get(op.anchorClipId)!;
        const minOrigStart = Math.min(...Array.from(op.origClips.values()).map((o) => o.start));
        const candStart = Math.max(0, anchorOrig.start + rawDt);
        const sHead = snapTime(candStart, ignoreSet);
        const anchorDur =
          op.projectSnap.clips.find((c) => c.id === op.anchorClipId)?.duration ?? 0;
        const sTail = snapTime(candStart + anchorDur, ignoreSet);
        let dt = rawDt;
        if (sHead.snapped !== null) {
          dt = sHead.t - anchorOrig.start;
          setSnapLine(sHead.snapped);
        } else if (sTail.snapped !== null) {
          dt = sTail.t - (anchorOrig.start + anchorDur);
          setSnapLine(sTail.snapped);
        } else {
          setSnapLine(null);
        }
        dt = Math.max(dt, -minOrigStart);

        // Optional vertical track switch for single-kind drag
        const curY = ev.clientY - rect.top;
        const targetRow = rowAtY(curY);
        const targetTrackId =
          targetRow && targetRow.kind === anchorKind && !targetRow.track.locked
            ? targetRow.track.id
            : null;

        const next: Project = {
          ...op.projectSnap,
          clips: op.projectSnap.clips.map((c) => {
            const orig = op.origClips.get(c.id);
            if (!orig) return c;
            const sameKind = (c.kind === "audio" ? "audio" : "video") === anchorKind;
            return {
              ...c,
              start: Math.max(0, orig.start + dt),
              trackID:
                targetTrackId && sameKind && op.clipIds.length <= 2
                  ? targetTrackId
                  : orig.trackID,
            };
          }),
        };
        onLiveProject(next);
      };
      const onUp = () => {
        dragRef.current = null;
        setSnapLine(null);
        window.removeEventListener("mousemove", onMove);
        window.removeEventListener("mouseup", onUp);
        onCommitProject();
      };
      window.addEventListener("mousemove", onMove);
      window.addEventListener("mouseup", onUp);
      return;
    }

    // 3. Empty canvas click -> clear selection + marquee drag
    onSelect([]);
    const op: DragOp = { kind: "marquee", x0: mx, y0: my, x1: mx, y1: my };
    dragRef.current = op;
    const onMove = (ev: MouseEvent) => {
      op.x1 = ev.clientX - rect.left;
      op.y1 = ev.clientY - rect.top;
      const xMin = Math.min(op.x0, op.x1);
      const xMax = Math.max(op.x0, op.x1);
      const yMin = Math.min(op.y0, op.y1);
      const yMax = Math.max(op.y0, op.y1);
      const picked: string[] = [];
      for (const c of project.clips) {
        const r = clipRect(c);
        if (!r) continue;
        if (r.x + r.w >= xMin && r.x <= xMax && r.y + r.h >= yMin && r.y <= yMax) {
          picked.push(c.id);
        }
      }
      onSelect(linkedIds(picked));
      setAssetLoadTick((n) => n + 1);
    };
    const onUp = () => {
      dragRef.current = null;
      setAssetLoadTick((n) => n + 1);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const handleCanvasMouseMove = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (dragRef.current) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    const t = xToTime(mx);
    setHoverTime(t);
    if (skimming && my > RULER_H) {
      onSeek(t, audioScrub);
    }
    // Dynamic cursor for trim edges
    if (tool === "cut") {
      e.currentTarget.style.cursor = "crosshair";
    } else if (my <= RULER_H) {
      e.currentTarget.style.cursor = "ew-resize";
    } else {
      const hit = hitClip(mx, my);
      if (hit && (hit.part === "head" || hit.part === "tail")) {
        e.currentTarget.style.cursor = "col-resize";
      } else if (hit && (hit.part === "fadeIn" || hit.part === "fadeOut")) {
        e.currentTarget.style.cursor = "ew-resize";
      } else if (hit) {
        e.currentTarget.style.cursor = "grab";
      } else {
        e.currentTarget.style.cursor = "default";
      }
    }
  };

  const handleWheel = (e: React.WheelEvent) => {
    if (e.ctrlKey || e.metaKey) {
      e.preventDefault();
      const rect = canvasRef.current?.getBoundingClientRect();
      const anchorX = rect ? e.clientX - rect.left : canvasSize.w * 0.5;
      const anchorT = xToTime(anchorX);
      const factor = e.deltaY < 0 ? 1.18 : 1 / 1.18;
      const nextPps = Math.max(8, Math.min(400, pps * factor));
      onSetPps(nextPps);
      onSetScrollX(Math.max(0, anchorT * nextPps - anchorX));
    } else if (Math.abs(e.deltaX) > Math.abs(e.deltaY) || e.shiftKey) {
      if (playing) followPausedRef.current = true;
      const delta = Math.abs(e.deltaX) > 0 ? e.deltaX : e.deltaY;
      onSetScrollX(Math.max(0, scrollX + delta));
    } else {
      const maxSY = Math.max(0, layout.contentH - (canvasSize.h - RULER_H));
      setScrollY((y) => Math.max(0, Math.min(maxSY, y + e.deltaY)));
    }
  };

  // Drag-drop from Library onto timeline
  const handleDragOver = (e: React.DragEvent) => {
    if (!e.dataTransfer.types.includes("application/x-editmw-payload")) return;
    e.preventDefault();
    const rect = canvasRef.current?.getBoundingClientRect();
    if (!rect) return;
    const t = xToTime(e.clientX - rect.left);
    const row = rowAtY(e.clientY - rect.top);
    setDropGhost({ t, trackId: row?.track.id });
  };

  const handleDrop = (e: React.DragEvent) => {
    const raw = e.dataTransfer.getData("application/x-editmw-payload");
    setDropGhost(null);
    if (!raw) return;
    e.preventDefault();
    try {
      const payload = JSON.parse(raw) as DragPayload;
      const rect = canvasRef.current?.getBoundingClientRect();
      const t = rect ? xToTime(e.clientX - rect.left) : playhead;
      const row = rect ? rowAtY(e.clientY - rect.top) : null;
      onDropPayload(payload, t, row?.track.id);
    } catch {
      // ignore
    }
  };

  // Track header mutation helper
  const updateTrack = (trackId: string, patch: Partial<Track>, live = false) => {
    const mapTrack = (tr: Track) => (tr.id === trackId ? { ...tr, ...patch } : tr);
    const next: Project = {
      ...project,
      videoTracks: project.videoTracks.map(mapTrack),
      audioTracks: project.audioTracks.map(mapTrack),
    };
    if (live) onLiveProject(next);
    else onMutateProject(next);
  };

  const startTrackGainDrag = (e: React.MouseEvent, tr: Track) => {
    e.preventDefault();
    const startX = e.clientX;
    const initDb = tr.gainDB;
    const onMove = (ev: MouseEvent) => {
      const db = Math.max(-48, Math.min(18, Math.round((initDb + (ev.clientX - startX) * 0.25) * 10) / 10));
      updateTrack(tr.id, { gainDB: db }, true);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      onCommitProject();
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  // Horizontal scrollbar thumb math
  const contentW = Math.max(canvasSize.w, totalDur * pps);
  const thumbFrac = Math.min(1, canvasSize.w / Math.max(1, contentW));
  const thumbLeftFrac = Math.min(1 - thumbFrac, scrollX / Math.max(1, contentW));

  const startScrollbarDrag = (e: React.MouseEvent) => {
    e.preventDefault();
    if (playing) followPausedRef.current = true;
    const bar = e.currentTarget.parentElement!.getBoundingClientRect();
    const startX = e.clientX;
    const initScroll = scrollX;
    const onMove = (ev: MouseEvent) => {
      const dx = ev.clientX - startX;
      const next = initScroll + (dx / Math.max(1, bar.width)) * contentW;
      onSetScrollX(Math.max(0, Math.min(contentW - canvasSize.w, next)));
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const hasRange = project.inPoint !== undefined || project.outPoint !== undefined;

  return (
    <section className="timeline-panel" style={{ height }}>
      {/* Timeline Toolbar (44px) */}
      <div className="timeline-toolbar">
        <div className="tool-seg">
          <button
            className={`tool-key ${tool === "move" ? "active" : ""}`}
            onClick={() => onSetTool("move")}
            title="Select Tool (V or A)"
          >
            <CursorIcon size={13} />
          </button>
          <button
            className={`tool-key ${tool === "cut" ? "active" : ""}`}
            onClick={() => onSetTool("cut")}
            title="Cut Tool (C)"
          >
            <ScissorsIcon size={13} />
          </button>
        </div>

        <button
          className="text-action-btn"
          onClick={onSplitAtPlayhead}
          title="Split at Playhead (Ctrl+K)"
        >
          Split
        </button>
        <button
          className="text-action-btn"
          onClick={() => onDeleteSelection(false)}
          disabled={selection.length === 0}
          title="Delete (Del)"
        >
          Delete
        </button>

        {hasRange && (
          <div className="range-readout">
            <span
              style={{ cursor: "pointer" }}
              onClick={() => onSeek(project.inPoint ?? 0)}
              title="Go to In (I sets)"
            >
              <span style={{ color: "var(--text-faint)" }}>In </span>
              {formatTime(project.inPoint ?? 0, project.fps, timeStyle)}
            </span>
            <span
              style={{ cursor: "pointer" }}
              onClick={() => onSeek(project.outPoint ?? projectDuration(project))}
              title="Go to Out (O sets)"
            >
              <span style={{ color: "var(--text-faint)" }}>Out </span>
              {formatTime(project.outPoint ?? projectDuration(project), project.fps, timeStyle)}
            </span>
            <button
              className="icon-btn sm"
              style={{ width: 16, height: 16, fontSize: 10 }}
              onClick={onClearInOut}
              title="Clear In and Out (Shift+X)"
            >
              ✕
            </button>
          </div>
        )}

        <div style={{ flex: 1 }} />

        <button
          className={`toggle-chip ${followPlayhead ? "on" : ""}`}
          onClick={onToggleFollowPlayhead}
          title="Follow Playhead (keep timeline scrolling smoothly with playhead)"
        >
          Follow
        </button>
        <button
          className={`toggle-chip ${thumbnails ? "on" : ""}`}
          onClick={onToggleThumbnails}
          title="Filmstrip thumbnails (Off = flat colors by clip type)"
        >
          Strip
        </button>
        <button
          className={`toggle-chip ${snapping ? "on" : ""}`}
          onClick={onToggleSnapping}
          title="Snapping (S)"
        >
          Snap
        </button>
        <button
          className={`toggle-chip ${sticky ? "on" : ""}`}
          onClick={onToggleSticky}
          title="Sticky Edges (R)"
        >
          Sticky
        </button>
        <button
          className={`toggle-chip ${skimming ? "on" : ""}`}
          onClick={onToggleSkimming}
          title="Skimming (K)"
        >
          Skim
        </button>
        <button
          className={`toggle-chip ${audioScrub ? "on" : ""}`}
          onClick={onToggleAudioScrub}
          title="Audio Scrubbing (Shift+S)"
        >
          Audio
        </button>

        <button
          className="icon-btn sm"
          onClick={onZoomToFit}
          title="Zoom to Fit (Shift+Z)"
        >
          <FitHorizontalIcon size={14} />
        </button>
      </div>

      {/* Track Headers + Timeline Canvas */}
      <div className="timeline-body">
        <div className="track-headers" style={{ width: headerWidth }}>
          <div className="track-ruler-corner">
            <span>{project.fps} fps</span>
          </div>
          <div className="track-headers-list">
            <div style={{ transform: `translateY(${-scrollY}px)` }}>
              <button
                className="track-zone-btn"
                onClick={() => onAddTrack("video")}
                title="Add Video Track"
              >
                + Video
              </button>

              {layout.rows
                .filter((r) => r.kind === "video")
                .map((row) => (
                  <div
                    key={row.track.id}
                    className="track-header-row"
                    style={{ height: row.h + ROW_GAP }}
                  >
                    {renamingTrackId === row.track.id ? (
                      <input
                        className="field-input"
                        style={{ height: 22, padding: "0 5px", fontSize: 11 }}
                        value={renameDraft}
                        autoFocus
                        onChange={(e) => setRenameDraft(e.target.value)}
                        onBlur={() => {
                          updateTrack(row.track.id, {
                            name: renameDraft.trim() || undefined,
                          });
                          setRenamingTrackId(null);
                        }}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                          if (e.key === "Escape") setRenamingTrackId(null);
                        }}
                      />
                    ) : (
                      <span
                        className="track-tag"
                        onDoubleClick={() => {
                          setRenamingTrackId(row.track.id);
                          setRenameDraft(row.track.name ?? "");
                        }}
                        title="Double-click to rename track"
                      >
                        {row.label}
                        {row.track.name ? ` · ${row.track.name}` : ""}
                      </span>
                    )}
                    <button
                      className={`track-mini-btn ${row.track.hidden ? "on" : ""}`}
                      onClick={() => updateTrack(row.track.id, { hidden: !row.track.hidden })}
                      title={row.track.hidden ? "Show Track" : "Hide Track"}
                    >
                      <EyeIcon size={12} off={row.track.hidden} />
                    </button>
                    <button
                      className={`track-mini-btn ${row.track.locked ? "on" : ""}`}
                      onClick={() => updateTrack(row.track.id, { locked: !row.track.locked })}
                      title={row.track.locked ? "Unlock Track" : "Lock Track"}
                    >
                      <LockIcon size={11} locked={row.track.locked} />
                    </button>
                    {project.videoTracks.length > 1 && (
                      <button
                        className="track-mini-btn"
                        style={{ marginLeft: "auto", opacity: 0.45 }}
                        onClick={() => onDeleteTrack(row.track.id)}
                        title="Delete Track"
                      >
                        ×
                      </button>
                    )}
                  </div>
                ))}

              <div style={{ height: DIVIDER_H }} />

              {layout.rows
                .filter((r) => r.kind === "audio")
                .map((row) => {
                  const reading = meters?.tracks?.[row.track.id];
                  const pct = reading
                    ? Math.max(0, Math.min(100, ((reading.level + 60) / 60) * 100))
                    : 0;
                  return (
                    <div
                      key={row.track.id}
                      className="track-header-row"
                      style={{ height: row.h + ROW_GAP }}
                    >
                      <span
                        className="track-tag"
                        onDoubleClick={() => {
                          setRenamingTrackId(row.track.id);
                          setRenameDraft(row.track.name ?? "");
                        }}
                        title="Double-click to rename track"
                      >
                        {row.label}
                      </span>
                      <button
                        className={`track-mini-btn ${row.track.muted ? "on" : ""}`}
                        onClick={() => updateTrack(row.track.id, { muted: !row.track.muted })}
                        title="Mute Track"
                      >
                        M
                      </button>
                      <button
                        className={`track-mini-btn solo ${row.track.solo ? "on" : ""}`}
                        onClick={() => updateTrack(row.track.id, { solo: !row.track.solo })}
                        title="Solo Track"
                      >
                        S
                      </button>
                      <button
                        className={`track-mini-btn ${row.track.locked ? "on" : ""}`}
                        onClick={() => updateTrack(row.track.id, { locked: !row.track.locked })}
                        title="Lock Track"
                      >
                        <LockIcon size={11} locked={row.track.locked} />
                      </button>
                      <span
                        className="track-gain-pill"
                        onMouseDown={(e) => startTrackGainDrag(e, row.track)}
                        onDoubleClick={() => updateTrack(row.track.id, { gainDB: 0 })}
                        title="Drag horizontally to adjust track dB (double-click resets to 0.0)"
                      >
                        {row.track.gainDB.toFixed(1)}
                      </span>
                      <div
                        style={{
                          width: 3,
                          height: 24,
                          borderRadius: 2,
                          background: "var(--well)",
                          overflow: "hidden",
                          position: "relative",
                          flexShrink: 0,
                        }}
                      >
                        <div
                          style={{
                            position: "absolute",
                            left: 0,
                            right: 0,
                            bottom: 0,
                            height: `${pct}%`,
                            background: reading?.clipped ? "#FF4A1C" : "var(--meter-low)",
                          }}
                        />
                      </div>
                    </div>
                  );
                })}

              <button
                className="track-zone-btn"
                onClick={() => onAddTrack("audio")}
                title="Add Audio Track"
              >
                + Audio
              </button>
            </div>
          </div>
        </div>

        {/* Timeline Canvas + Horizontal Scrollbar */}
        <div className="timeline-canvas-wrap">
          <div
            className="timeline-canvas-stage"
            ref={stageRef}
            onWheel={handleWheel}
            onDragOver={handleDragOver}
            onDragLeave={() => setDropGhost(null)}
            onDrop={handleDrop}
          >
            <canvas
              ref={canvasRef}
              style={{ width: "100%", height: "100%", display: "block" }}
              onMouseDown={handleCanvasMouseDown}
              onMouseMove={handleCanvasMouseMove}
              onMouseLeave={() => setHoverTime(null)}
              onContextMenu={(e) => {
                e.preventDefault();
                const rect = e.currentTarget.getBoundingClientRect();
                const mx = e.clientX - rect.left;
                const my = e.clientY - rect.top;
                const hit = hitClip(mx, my);
                if (hit && !selection.includes(hit.clip.id)) {
                  onSelect(linkedIds([hit.clip.id]));
                }
                setCtx({
                  x: e.clientX,
                  y: e.clientY,
                  clipId: hit?.clip.id,
                  timeSec: xToTime(mx),
                });
              }}
            />
          </div>

          <div className="timeline-scrollbar">
            <div
              onMouseDown={startScrollbarDrag}
              style={{
                position: "absolute",
                top: 2,
                bottom: 2,
                left: `${thumbLeftFrac * 100}%`,
                width: `${Math.max(6, thumbFrac * 100)}%`,
                borderRadius: 99,
                background: `rgba(${palette.inkRgb}, 0.24)`,
                cursor: "grab",
              }}
            />
          </div>
        </div>
      </div>

      {/* Timeline Context Menu */}
      {ctx && (
        <div
          className="ctx-menu"
          style={{ left: ctx.x, top: ctx.y }}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <button
            className="ctx-item"
            onClick={() => {
              if (ctx.clipId) onSplitClip(ctx.clipId, ctx.timeSec);
              else onSplitAtPlayhead();
              setCtx(null);
            }}
          >
            <span>Split</span>
            <span className="ctx-kbd">Ctrl+K</span>
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              onAddDissolve();
              setCtx(null);
            }}
          >
            <span>Add Dissolve</span>
            <span className="ctx-kbd">Ctrl+D</span>
          </button>
          <button
            className="ctx-item"
            disabled={selection.length === 0}
            onClick={() => {
              onDetachAudio();
              setCtx(null);
            }}
          >
            <span>Detach Audio</span>
            <span className="ctx-kbd">Ctrl+Shift+L</span>
          </button>
          <button
            className="ctx-item"
            disabled={selection.length === 0}
            onClick={() => {
              onDuplicate();
              setCtx(null);
            }}
          >
            <span>Duplicate</span>
            <span className="ctx-kbd">Ctrl+Shift+D</span>
          </button>
          <button
            className="ctx-item"
            disabled={selection.length === 0}
            onClick={() => {
              onFreezeFrame();
              setCtx(null);
            }}
          >
            <span>Freeze Frame</span>
            <span className="ctx-kbd">Alt+F</span>
          </button>
          <button
            className="ctx-item"
            disabled={selection.length === 0}
            onClick={() => {
              onReverse();
              setCtx(null);
            }}
          >
            <span>Reverse</span>
            <span className="ctx-kbd">Alt+R</span>
          </button>
          <div className="ctx-sep" />
          <button
            className="ctx-item"
            onClick={() => {
              onAddMarker(ctx.timeSec);
              setCtx(null);
            }}
          >
            <span>Add Marker Here</span>
            <span className="ctx-kbd">M</span>
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              onCloseAllGaps();
              setCtx(null);
            }}
          >
            <span>Close All Gaps</span>
          </button>
          <div className="ctx-sep" />
          <button
            className="ctx-item danger"
            disabled={selection.length === 0}
            onClick={() => {
              onDeleteSelection(true);
              setCtx(null);
            }}
          >
            <span>Ripple Delete</span>
            <span className="ctx-kbd">Shift+Del</span>
          </button>
          <button
            className="ctx-item danger"
            disabled={selection.length === 0}
            onClick={() => {
              onDeleteSelection(false);
              setCtx(null);
            }}
          >
            <span>Delete</span>
            <span className="ctx-kbd">Del</span>
          </button>
        </div>
      )}
    </section>
  );
}
