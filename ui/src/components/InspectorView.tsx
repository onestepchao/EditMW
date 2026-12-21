import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import {
  clipDisplayName,
  defaultColorGrade,
  defaultTransform,
  hexToRgba,
  projectDuration,
  rgbaToHex,
  type BlendMode,
  type CaptionAlign,
  type Clip,
  type ClipSection,
  type ColorGrade,
  type Equalizer,
  type FadeCurve,
  type HueRange,
  type Project,
  type WheelPoint,
} from "../types";
import { EyeIcon, FilmIcon, MoreIcon, PlusIcon, SolidIcon, TextFrameIcon, WaveformIcon } from "./Icons";

const BLEND_GROUPS: { label: string; modes: { id: BlendMode; label: string }[] }[] = [
  { label: "Normal", modes: [{ id: "normal", label: "Normal" }] },
  {
    label: "Darken",
    modes: [
      { id: "darken", label: "Darken" },
      { id: "multiply", label: "Multiply" },
      { id: "colorBurn", label: "Color Burn" },
      { id: "linearBurn", label: "Linear Burn" },
    ],
  },
  {
    label: "Lighten",
    modes: [
      { id: "lighten", label: "Lighten" },
      { id: "screen", label: "Screen" },
      { id: "colorDodge", label: "Color Dodge" },
      { id: "add", label: "Add" },
    ],
  },
  {
    label: "Contrast",
    modes: [
      { id: "overlay", label: "Overlay" },
      { id: "softLight", label: "Soft Light" },
      { id: "hardLight", label: "Hard Light" },
    ],
  },
  {
    label: "Compare",
    modes: [
      { id: "difference", label: "Difference" },
      { id: "exclusion", label: "Exclusion" },
    ],
  },
  {
    label: "Color",
    modes: [
      { id: "hue", label: "Hue" },
      { id: "saturation", label: "Saturation" },
      { id: "color", label: "Color" },
      { id: "luminosity", label: "Luminosity" },
    ],
  },
];

const EQ_PRESETS: { id: string; label: string; eq: Equalizer }[] = [
  { id: "clearer_voice", label: "Clearer Voice", eq: { on: true, cutRumble: true, bass: -2, mid: 1.5, treble: 2.5 } },
  { id: "background_music", label: "Background Music", eq: { on: true, cutRumble: false, bass: 1, mid: -4, treble: 1.5 } },
  { id: "fuller", label: "Fuller", eq: { on: true, cutRumble: false, bass: 3, mid: -1, treble: -3 } },
  { id: "crisper", label: "Crisper", eq: { on: true, cutRumble: false, bass: -1, mid: 1, treble: 4 } },
  { id: "phone_call", label: "Phone Call", eq: { on: true, cutRumble: true, bass: -12, mid: 4, treble: -12 } },
];

const SEQUENCE_PRESETS: [string, number, number][] = [
  ["4K  3840 × 2160", 3840, 2160],
  ["1440p  2560 × 1440", 2560, 1440],
  ["1080p  1920 × 1080", 1920, 1080],
  ["720p  1280 × 720", 1280, 720],
  ["Vertical  1080 × 1920", 1080, 1920],
  ["Vertical 4K  2160 × 3840", 2160, 3840],
  ["Square  1080 × 1080", 1080, 1080],
];

const FRAME_RATES = [23.976, 24, 25, 29.97, 30, 50, 59.94, 60, 120];
const FADE_CURVES: { id: FadeCurve; label: string }[] = [
  { id: "linear", label: "Linear" },
  { id: "easeIn", label: "Exp" },
  { id: "easeOut", label: "Log" },
  { id: "smooth", label: "S-Curve" },
];
const HUE_RANGES: HueRange[] = [
  "master",
  "reds",
  "yellows",
  "greens",
  "cyans",
  "blues",
  "magentas",
];

type InspectorViewProps = {
  project: Project;
  selection: string[];
  onLiveProject: (p: Project) => void;
  onCommitProject: () => void;
  onMutateProject: (p: Project) => void;
  onRequestRender: () => void;
  onFreezeFrame: () => void;
  onReverse: (asGroup?: boolean) => void;
  onDetachAudio: () => void;
  onCopyProperties: () => void;
  onPasteProperties: () => void;
  onCopyGrade: () => void;
  onPasteGrade: () => void;
  onCopySection: (section: ClipSection, clipId: string) => void;
  onPasteSection: () => void;
  hasCopiedProps: boolean;
  hasCopiedGrade: boolean;
  pasteableSectionLabel?: string | null;
};

function EffectSectionHead({
  title,
  on,
  onToggleOn,
  onRemove,
  onCopy,
}: {
  title: string;
  on?: boolean;
  onToggleOn?: () => void;
  onRemove: () => void;
  onCopy?: () => void;
}) {
  const [hovered, setHovered] = useState(false);
  return (
    <div
      className="insp-section-head"
      onMouseEnter={() => setHovered(true)}
      onMouseLeave={() => setHovered(false)}
    >
      <span className="insp-section-title">{title}</span>
      {onToggleOn && (
        <button
          className="icon-btn sm"
          style={{ width: 20, height: 20 }}
          onClick={onToggleOn}
          title={on ? `Bypass ${title}` : `Enable ${title}`}
        >
          <EyeIcon size={12} off={!on} />
        </button>
      )}
      <div style={{ flex: 1 }} />
      {onCopy && hovered && (
        <button
          className="text-action-btn"
          style={{ height: 20, fontSize: 10 }}
          onClick={onCopy}
          title={`Copy ${title} settings`}
        >
          Copy
        </button>
      )}
      <button
        className="icon-btn sm"
        style={{
          width: 20,
          height: 20,
          opacity: hovered ? 0.9 : 0.28,
          transition: "opacity 120ms ease",
        }}
        onClick={onRemove}
        title={`Remove ${title}`}
      >
        ×
      </button>
    </div>
  );
}

function ColorWheel({
  label,
  point,
  onChange,
  onCommit,
}: {
  label: string;
  point: WheelPoint;
  onChange: (pt: WheelPoint) => void;
  onCommit: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const size = 76;
  const r = size / 2;

  const updateFromClient = (clientX: number, clientY: number) => {
    const rect = ref.current?.getBoundingClientRect();
    if (!rect) return;
    let x = (clientX - (rect.left + r)) / (r - 6);
    let y = (clientY - (rect.top + r)) / (r - 6);
    const len = Math.hypot(x, y);
    if (len > 1) {
      x /= len;
      y /= len;
    }
    onChange({ x: Math.round(x * 1000) / 1000, y: Math.round(y * 1000) / 1000 });
  };

  const onMouseDown = (e: React.MouseEvent) => {
    e.preventDefault();
    updateFromClient(e.clientX, e.clientY);
    const onMove = (ev: MouseEvent) => updateFromClient(ev.clientX, ev.clientY);
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      onCommit();
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const px = r + point.x * (r - 8);
  const py = r + point.y * (r - 8);

  return (
    <div className="color-wheel-wrap">
      <div
        ref={ref}
        onMouseDown={onMouseDown}
        onDoubleClick={() => {
          onChange({ x: 0, y: 0 });
          onCommit();
        }}
        title={`${label} wheel (drag to tint, double-click to reset)`}
        style={{
          width: size,
          height: size,
          borderRadius: "50%",
          position: "relative",
          cursor: "crosshair",
          background:
            "radial-gradient(circle, rgba(28,28,30,0.92) 55%, transparent 100%), conic-gradient(from 90deg, #ff4040, #ffff40, #40ff40, #40ffff, #4040ff, #ff40ff, #ff4040)",
          boxShadow: "inset 0 0 0 1px rgba(255,255,255,0.14)",
        }}
      >
        {/* Crosshair */}
        <div
          style={{
            position: "absolute",
            left: r,
            top: 8,
            bottom: 8,
            width: 1,
            background: "rgba(255,255,255,0.12)",
            pointerEvents: "none",
          }}
        />
        <div
          style={{
            position: "absolute",
            top: r,
            left: 8,
            right: 8,
            height: 1,
            background: "rgba(255,255,255,0.12)",
            pointerEvents: "none",
          }}
        />
        {/* Puck */}
        <div
          style={{
            position: "absolute",
            left: px - 4.5,
            top: py - 4.5,
            width: 9,
            height: 9,
            borderRadius: "50%",
            background: "#fff",
            border: "1.5px solid #111",
            boxShadow: "0 1px 4px rgba(0,0,0,0.6)",
            pointerEvents: "none",
          }}
        />
      </div>
      <span className="color-wheel-label">{label}</span>
    </div>
  );
}

function ParamSlider({
  label,
  value,
  min,
  max,
  step = 0.01,
  format,
  onChange,
  onCommit,
  onReset,
}: {
  label: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  format: (v: number) => string;
  onChange: (v: number) => void;
  onCommit: () => void;
  onReset?: () => void;
}) {
  return (
    <div className="param-row">
      <span
        className="param-label"
        onDoubleClick={onReset}
        title={onReset ? "Double-click to reset" : undefined}
      >
        {label}
      </span>
      <input
        className="slider-input"
        type="range"
        min={min}
        max={max}
        step={step}
        value={value}
        onChange={(e) => onChange(Number(e.target.value))}
        onMouseUp={onCommit}
        onKeyUp={onCommit}
      />
      <span className="param-val" onDoubleClick={onReset}>
        {format(value)}
      </span>
    </div>
  );
}

export function InspectorView({
  project,
  selection,
  onLiveProject,
  onCommitProject,
  onMutateProject,
  onRequestRender,
  onFreezeFrame,
  onReverse,
  onDetachAudio,
  onCopyProperties,
  onPasteProperties,
  onCopyGrade,
  onPasteGrade,
  onCopySection,
  onPasteSection,
  hasCopiedProps,
  hasCopiedGrade,
  pasteableSectionLabel,
}: InspectorViewProps) {
  const [addMenuOpen, setAddMenuOpen] = useState(false);
  const [moreMenuOpen, setMoreMenuOpen] = useState(false);
  const [blendMenuOpen, setBlendMenuOpen] = useState(false);
  const [hueRange, setHueRange] = useState<HueRange>("master");
  const [builtInLooks, setBuiltInLooks] = useState<string[]>([
    "Warm film",
    "Golden hour",
    "Film print",
    "Teal and orange",
    "Pastel",
    "Bleach bypass",
    "Mono",
    "Cool night",
  ]);

  useEffect(() => {
    let alive = true;
    api
      .builtInLooks()
      .then((looks) => {
        if (alive && looks && looks.length > 0) setBuiltInLooks(looks);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  const selectedClips = useMemo(
    () => project.clips.filter((c) => selection.includes(c.id)),
    [project.clips, selection],
  );
  const visualClips = useMemo(
    () => selectedClips.filter((c) => c.kind !== "audio"),
    [selectedClips],
  );
  const audioClips = useMemo(
    () => selectedClips.filter((c) => c.kind === "audio"),
    [selectedClips],
  );
  const primary = visualClips[0] ?? audioClips[0] ?? null;

  // Preserve caret position while typing title text (`32f05b7`)
  const [textDraft, setTextDraft] = useState(primary?.kind === "text" ? primary.text.string : "");
  const lastTextClipId = useRef<string | null>(primary?.kind === "text" ? primary.id : null);
  useEffect(() => {
    if (primary?.kind === "text") {
      if (lastTextClipId.current !== primary.id) {
        lastTextClipId.current = primary.id;
        setTextDraft(primary.text.string);
      }
    } else {
      lastTextClipId.current = null;
    }
  }, [primary?.id, primary?.kind, primary?.text.string]);

  const clipGroupsCount = useMemo(
    () => new Set(selectedClips.map((c) => c.linkID ?? c.id)).size,
    [selectedClips],
  );

  const updateClips = (
    targetIds: string[],
    fn: (c: Clip) => Clip,
    live = false,
  ) => {
    const idSet = new Set(targetIds);
    const next: Project = {
      ...project,
      clips: project.clips.map((c) => (idSet.has(c.id) ? fn(c) : c)),
    };
    if (live) onLiveProject(next);
    else onMutateProject(next);
  };

  const visualIds = visualClips.map((c) => c.id);
  const audioIds = audioClips.map((c) => c.id);
  const transformableVisual = visualClips.filter((c) => c.kind !== "text");
  const transformableIds = transformableVisual.map((c) => c.id);

  // Header title
  const headerTitle = useMemo(() => {
    if (selectedClips.length === 0) return "Sequence";
    const groups = new Set(selectedClips.map((c) => c.linkID ?? c.id));
    if (groups.size === 1) {
      return primary ? clipDisplayName(project, primary) : "Clip";
    }
    return `${groups.size} clips`;
  }, [selectedClips, primary, project]);

  const grade: ColorGrade = primary?.grade ?? defaultColorGrade();
  const tf = primary?.transform ?? defaultTransform();
  const primaryAudio = audioClips[0] ?? null;

  const updateGrade = (patch: Partial<ColorGrade>, live = true) => {
    updateClips(
      transformableIds,
      (c) => ({ ...c, grade: { ...(c.grade ?? defaultColorGrade()), ...patch } }),
      live,
    );
  };

  return (
    <aside className="inspector-panel">
      {/* Header */}
      <div className="panel-header" style={{ position: "relative" }}>
        <span style={{ color: "var(--text-dim)", display: "inline-flex" }}>
          {!primary ? (
            <FilmIcon size={14} />
          ) : primary.kind === "audio" ? (
            <WaveformIcon size={14} />
          ) : primary.kind === "text" ? (
            <TextFrameIcon size={14} />
          ) : primary.kind === "solid" ? (
            <SolidIcon size={14} />
          ) : (
            <FilmIcon size={14} />
          )}
        </span>
        <span
          style={{
            fontSize: 13,
            fontWeight: 600,
            overflow: "hidden",
            textOverflow: "ellipsis",
            whiteSpace: "nowrap",
          }}
        >
          {headerTitle}
        </span>
        <div style={{ flex: 1 }} />

        {(transformableIds.length > 0 || audioIds.length > 0) && (
          <div style={{ position: "relative" }}>
            <button
              className="icon-btn sm"
              onClick={() => {
                setAddMenuOpen((v) => !v);
                setMoreMenuOpen(false);
              }}
              title="Add Effect"
            >
              <PlusIcon size={13} />
            </button>
            {addMenuOpen && (
              <div className="ctx-menu" style={{ position: "absolute", right: 0, top: 28 }}>
                {transformableIds.length > 0 && (
                  <>
                    <button
                      className="ctx-item"
                      onClick={() => {
                        updateClips(transformableIds, (c) => ({
                          ...c,
                          blend: c.blend ?? { on: true, mode: "screen", opacity: 100 },
                        }));
                        setAddMenuOpen(false);
                      }}
                    >
                      <span>Blend</span>
                    </button>
                    <button
                      className="ctx-item"
                      onClick={() => {
                        updateClips(transformableIds, (c) => ({
                          ...c,
                          grain: c.grain ?? { on: true, amount: 45, size: 30, roughness: 10, chroma: 10 },
                        }));
                        setAddMenuOpen(false);
                      }}
                    >
                      <span>Grain</span>
                    </button>
                    <div className="ctx-sep" />
                    <button
                      className="ctx-item"
                      onClick={() => {
                        updateClips(transformableIds, (c) => ({
                          ...c,
                          mask: c.mask ?? {
                            on: true,
                            x: 0.5,
                            y: 0.5,
                            width: 0.6,
                            height: 0.6,
                            rotation: 0,
                            feather: 0,
                            corners: 0,
                            keepOutside: false,
                          },
                        }));
                        setAddMenuOpen(false);
                      }}
                    >
                      <span>Mask</span>
                    </button>
                    <button
                      className="ctx-item"
                      onClick={() => {
                        updateClips(transformableIds, (c) => ({
                          ...c,
                          greenScreen: c.greenScreen ?? {
                            on: true,
                            blue: false,
                            threshold: 40,
                            feather: 10,
                          },
                        }));
                        setAddMenuOpen(false);
                      }}
                    >
                      <span>Chroma Key</span>
                    </button>
                    <button
                      className="ctx-item"
                      onClick={() => {
                        updateClips(transformableIds, (c) => ({
                          ...c,
                          dropShadow: c.dropShadow ?? {
                            on: true,
                            color: { r: 0, g: 0, b: 0, a: 1 },
                            opacity: 0.6,
                            blur: 14,
                            distance: 5,
                          },
                        }));
                        setAddMenuOpen(false);
                      }}
                    >
                      <span>Drop Shadow</span>
                    </button>
                    <button
                      className="ctx-item"
                      onClick={() => {
                        updateClips(transformableIds, (c) => ({
                          ...c,
                          hueSaturation: c.hueSaturation ?? { on: true, shifts: {} },
                        }));
                        setAddMenuOpen(false);
                      }}
                    >
                      <span>Hue / Saturation</span>
                    </button>
                    <button
                      className="ctx-item"
                      onClick={() => {
                        updateClips(transformableIds, (c) => ({
                          ...c,
                          levels: c.levels ?? { on: true, black: 0, white: 255 },
                        }));
                        setAddMenuOpen(false);
                      }}
                    >
                      <span>Levels</span>
                    </button>
                  </>
                )}
                {audioIds.length > 0 && (
                  <>
                    <button
                      className="ctx-item"
                      onClick={() => {
                        updateClips(audioIds, (c) => ({
                          ...c,
                          eq: c.eq ?? { on: true, cutRumble: false, bass: 0, mid: 0, treble: 0 },
                        }));
                        setAddMenuOpen(false);
                      }}
                    >
                      <span>Equalizer</span>
                    </button>
                    <button
                      className="ctx-item"
                      onClick={() => {
                        updateClips(audioIds, (c) => ({
                          ...c,
                          voiceIsolation: c.voiceIsolation ?? { on: true, amount: 100 },
                        }));
                        setAddMenuOpen(false);
                      }}
                    >
                      <span>Voice Isolation</span>
                    </button>
                  </>
                )}
              </div>
            )}
          </div>
        )}

        {selectedClips.length > 0 && (
          <div style={{ position: "relative" }}>
            <button
              className="icon-btn sm"
              onClick={() => {
                setMoreMenuOpen((v) => !v);
                setAddMenuOpen(false);
              }}
              title="Clip Properties"
            >
              <MoreIcon size={14} />
            </button>
            {moreMenuOpen && (
              <div className="ctx-menu" style={{ position: "absolute", right: 0, top: 28 }}>
                <button
                  className="ctx-item"
                  onClick={() => {
                    onCopyProperties();
                    setMoreMenuOpen(false);
                  }}
                >
                  <span>Copy Properties</span>
                  <span className="ctx-kbd">Ctrl+Alt+C</span>
                </button>
                <button
                  className="ctx-item"
                  disabled={!hasCopiedProps}
                  onClick={() => {
                    onPasteProperties();
                    setMoreMenuOpen(false);
                  }}
                >
                  <span>Paste Properties</span>
                  <span className="ctx-kbd">Ctrl+Alt+V</span>
                </button>
                <div className="ctx-sep" />
                <button
                  className="ctx-item"
                  onClick={() => {
                    onCopyGrade();
                    setMoreMenuOpen(false);
                  }}
                >
                  <span>Copy Grade</span>
                  <span className="ctx-kbd">Ctrl+Shift+C</span>
                </button>
                <button
                  className="ctx-item"
                  disabled={!hasCopiedGrade}
                  onClick={() => {
                    onPasteGrade();
                    setMoreMenuOpen(false);
                  }}
                >
                  <span>Paste Grade</span>
                  <span className="ctx-kbd">Ctrl+Shift+V</span>
                </button>
                {pasteableSectionLabel && (
                  <button
                    className="ctx-item"
                    onClick={() => {
                      onPasteSection();
                      setMoreMenuOpen(false);
                    }}
                  >
                    <span>Paste {pasteableSectionLabel}</span>
                  </button>
                )}
                <div className="ctx-sep" />
                <button
                  className="ctx-item danger"
                  onClick={() => {
                    updateClips(
                      selectedClips.map((c) => c.id),
                      (c) => ({
                        ...c,
                        fadeIn: 0,
                        fadeOut: 0,
                        gainDB: 0,
                        grade: undefined,
                        transform: undefined,
                        mask: undefined,
                        greenScreen: undefined,
                        dropShadow: undefined,
                        hueSaturation: undefined,
                        levels: undefined,
                        grain: undefined,
                        blend: undefined,
                        voiceIsolation: undefined,
                        eq: undefined,
                      }),
                    );
                    setMoreMenuOpen(false);
                  }}
                >
                  <span>Reset All Properties</span>
                </button>
              </div>
            )}
          </div>
        )}
      </div>

      {/* Scrollable Body */}
      <div className="inspector-scroll">
        {selectedClips.length === 0 ? (
          /* SEQUENCE INSPECTOR */
          <>
            <div className="insp-section">
              <span className="insp-section-title">FRAME</span>
              <select
                className="field-select"
                value={`${project.width}x${project.height}`}
                onChange={(e) => {
                  const [w, h] = e.target.value.split("x").map(Number);
                  if (w > 0 && h > 0) {
                    onMutateProject({ ...project, width: w, height: h, settingsLocked: true });
                  }
                }}
              >
                {SEQUENCE_PRESETS.map(([lbl, w, h]) => (
                  <option key={lbl} value={`${w}x${h}`}>
                    {lbl}
                  </option>
                ))}
                {!SEQUENCE_PRESETS.some(([, w, h]) => w === project.width && h === project.height) && (
                  <option value={`${project.width}x${project.height}`}>
                    Custom {project.width} × {project.height}
                  </option>
                )}
              </select>
              <div style={{ display: "grid", gridTemplateColumns: "1fr auto 1fr", gap: 6, alignItems: "center" }}>
                <input
                  className="field-input"
                  type="number"
                  min={160}
                  max={7680}
                  value={project.width}
                  onChange={(e) =>
                    onMutateProject({
                      ...project,
                      width: Math.max(160, Number(e.target.value) || 1920),
                      settingsLocked: true,
                    })
                  }
                />
                <span style={{ color: "var(--text-faint)" }}>×</span>
                <input
                  className="field-input"
                  type="number"
                  min={160}
                  max={7680}
                  value={project.height}
                  onChange={(e) =>
                    onMutateProject({
                      ...project,
                      height: Math.max(160, Number(e.target.value) || 1080),
                      settingsLocked: true,
                    })
                  }
                />
              </div>
            </div>

            <div className="insp-section">
              <span className="insp-section-title">FRAME RATE</span>
              <select
                className="field-select"
                value={project.fps}
                onChange={(e) =>
                  onMutateProject({
                    ...project,
                    fps: Number(e.target.value) || 30,
                    settingsLocked: true,
                  })
                }
              >
                {FRAME_RATES.map((r) => (
                  <option key={r} value={r}>
                    {r} fps
                  </option>
                ))}
              </select>
            </div>

            <div className="insp-section">
              <span className="insp-section-title">COLOR</span>
              <select
                className="field-select"
                value={project.hdr ? "hdr" : "sdr"}
                onChange={(e) =>
                  onMutateProject({
                    ...project,
                    hdr: e.target.value === "hdr" ? true : undefined,
                  })
                }
              >
                <option value="sdr">SDR · Rec.709</option>
                <option value="hdr">HDR · Rec.2020 (HLG)</option>
              </select>
            </div>

            <div className="insp-section">
              <span className="insp-section-title">SUMMARY</span>
              <div style={{ fontSize: 11.5, color: "var(--text-dim)", lineHeight: 1.7 }}>
                <div>Duration: {projectDuration(project).toFixed(2)}s</div>
                <div>
                  Tracks: {project.videoTracks.length} Video · {project.audioTracks.length} Audio
                </div>
                <div>
                  Items: {project.clips.length} Clips · {project.assets.length} Media
                </div>
              </div>
            </div>

            {project.captions && (
              <div className="insp-section">
                <span className="insp-section-title">CAPTIONS STYLE</span>
                <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                  <span style={{ fontSize: 11, color: "var(--text-dim)", width: 48 }}>Align</span>
                  {(["left", "center", "right"] as CaptionAlign[]).map((al) => (
                    <button
                      key={al}
                      className={`pill-btn ${(project.captions!.style.align ?? "center") === al ? "prominent" : ""}`}
                      style={{ height: 22, fontSize: 10.5, padding: "0 8px", textTransform: "capitalize" }}
                      onClick={() =>
                        onMutateProject({
                          ...project,
                          captions: {
                            ...project.captions!,
                            style: { ...project.captions!.style, align: al },
                          },
                        })
                      }
                    >
                      {al}
                    </button>
                  ))}
                </div>
                <ParamSlider
                  label="Size"
                  value={project.captions.style.size}
                  min={28}
                  max={400}
                  step={1}
                  format={(v) => `${Math.round(v)}`}
                  onChange={(v) =>
                    onLiveProject({
                      ...project,
                      captions: { ...project.captions!, style: { ...project.captions!.style, size: v } },
                    })
                  }
                  onCommit={onCommitProject}
                />
                <ParamSlider
                  label="Tracking"
                  value={project.captions.style.tracking ?? 0}
                  min={-50}
                  max={100}
                  step={1}
                  format={(v) => `${Math.round(v)}%`}
                  onChange={(v) =>
                    onLiveProject({
                      ...project,
                      captions: { ...project.captions!, style: { ...project.captions!.style, tracking: v === 0 ? undefined : v } },
                    })
                  }
                  onCommit={onCommitProject}
                />
                <ParamSlider
                  label="X"
                  value={(project.captions.style.x ?? 0.5) * 100}
                  min={0}
                  max={100}
                  step={0.5}
                  format={(v) => `${v.toFixed(1)}%`}
                  onChange={(v) =>
                    onLiveProject({
                      ...project,
                      captions: { ...project.captions!, style: { ...project.captions!.style, x: v / 100 } },
                    })
                  }
                  onCommit={onCommitProject}
                />
                <ParamSlider
                  label="Y"
                  value={project.captions.style.y * 100}
                  min={5}
                  max={95}
                  step={0.5}
                  format={(v) => `${v.toFixed(1)}%`}
                  onChange={(v) =>
                    onLiveProject({
                      ...project,
                      captions: { ...project.captions!, style: { ...project.captions!.style, y: v / 100 } },
                    })
                  }
                  onCommit={onCommitProject}
                />
                <label style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 11.5, color: "var(--text-dim)" }}>
                  <input
                    type="checkbox"
                    checked={Boolean(project.captions.style.reveal)}
                    onChange={(e) =>
                      onMutateProject({
                        ...project,
                        captions: {
                          ...project.captions!,
                          style: { ...project.captions!.style, reveal: e.target.checked || undefined },
                        },
                      })
                    }
                  />
                  Words (as said)
                </label>
              </div>
            )}
          </>
        ) : (
          /* CLIP INSPECTOR */
          <>
            {/* TEXT CLIP CONTROLS (cursor-stable editing `32f05b7`) */}
            {primary?.kind === "text" && (
              <div className="insp-section">
                <span className="insp-section-title">TEXT</span>
                <textarea
                  className="field-textarea"
                  rows={3}
                  value={textDraft}
                  onChange={(e) => {
                    const val = e.target.value;
                    setTextDraft(val);
                    updateClips(
                      [primary.id],
                      (c) => ({ ...c, text: { ...c.text, string: val } }),
                      true,
                    );
                  }}
                  onBlur={onCommitProject}
                />
                <ParamSlider
                  label="Size"
                  value={primary.text.size}
                  min={20}
                  max={280}
                  step={1}
                  format={(v) => `${Math.round(v)}`}
                  onChange={(v) =>
                    updateClips(
                      [primary.id],
                      (c) => ({ ...c, text: { ...c.text, size: v } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
                <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <span className="param-label" style={{ width: 76 }}>
                    Color
                  </span>
                  <input
                    type="color"
                    value={rgbaToHex(primary.text.color)}
                    onChange={(e) =>
                      updateClips(
                        [primary.id],
                        (c) => ({ ...c, text: { ...c.text, color: hexToRgba(e.target.value) } }),
                        true,
                      )
                    }
                    onBlur={onCommitProject}
                  />
                  <label style={{ display: "inline-flex", alignItems: "center", gap: 5, marginLeft: "auto", fontSize: 11.5, color: "var(--text-dim)" }}>
                    <input
                      type="checkbox"
                      checked={primary.text.bold}
                      onChange={(e) =>
                        updateClips([primary.id], (c) => ({
                          ...c,
                          text: { ...c.text, bold: e.target.checked },
                        }))
                      }
                    />
                    Bold
                  </label>
                </div>
              </div>
            )}

            {/* SOLID COLOR */}
            {primary?.kind === "solid" && (
              <div className="insp-section">
                <span className="insp-section-title">SOLID COLOR</span>
                <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <input
                    type="color"
                    value={rgbaToHex(primary.color)}
                    onChange={(e) =>
                      updateClips(
                        [primary.id],
                        (c) => ({ ...c, color: hexToRgba(e.target.value) }),
                        true,
                      )
                    }
                    onBlur={onCommitProject}
                  />
                  {["#111111", "#FFFFFF", "#FF4A1C", "#139443", "#2A60C8"].map((hex) => (
                    <button
                      key={hex}
                      onClick={() =>
                        updateClips([primary.id], (c) => ({ ...c, color: hexToRgba(hex) }))
                      }
                      style={{
                        width: 20,
                        height: 20,
                        borderRadius: 5,
                        background: hex,
                        border: "1px solid var(--stroke)",
                        cursor: "pointer",
                      }}
                    />
                  ))}
                </div>
              </div>
            )}

            {/* VIDEO FADE */}
            {visualClips.length > 0 && (
              <div className="insp-section">
                <span className="insp-section-title">VIDEO FADE</span>
                <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                  <div style={{ flex: 1 }}>
                    <ParamSlider
                      label="Fade In"
                      value={visualClips[0].fadeIn}
                      min={0}
                      max={Math.max(0.1, visualClips[0].duration * 0.5)}
                      step={0.05}
                      format={(v) => `${v.toFixed(2)}s`}
                      onChange={(v) =>
                        updateClips(visualIds, (c) => ({ ...c, fadeIn: v }), true)
                      }
                      onCommit={onCommitProject}
                      onReset={() => updateClips(visualIds, (c) => ({ ...c, fadeIn: 0 }))}
                    />
                  </div>
                  <select
                    className="field-select"
                    style={{ width: 64, height: 22, fontSize: 10.5, padding: "0 4px" }}
                    value={visualClips[0].fadeInCurve ?? "linear"}
                    onChange={(e) =>
                      updateClips(visualIds, (c) => ({
                        ...c,
                        fadeInCurve: e.target.value as FadeCurve,
                      }))
                    }
                  >
                    {FADE_CURVES.map((fc) => (
                      <option key={fc.id} value={fc.id}>
                        {fc.label}
                      </option>
                    ))}
                  </select>
                </div>
                <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                  <div style={{ flex: 1 }}>
                    <ParamSlider
                      label="Fade Out"
                      value={visualClips[0].fadeOut}
                      min={0}
                      max={Math.max(0.1, visualClips[0].duration * 0.5)}
                      step={0.05}
                      format={(v) => `${v.toFixed(2)}s`}
                      onChange={(v) =>
                        updateClips(visualIds, (c) => ({ ...c, fadeOut: v }), true)
                      }
                      onCommit={onCommitProject}
                      onReset={() => updateClips(visualIds, (c) => ({ ...c, fadeOut: 0 }))}
                    />
                  </div>
                  <select
                    className="field-select"
                    style={{ width: 64, height: 22, fontSize: 10.5, padding: "0 4px" }}
                    value={visualClips[0].fadeOutCurve ?? "linear"}
                    onChange={(e) =>
                      updateClips(visualIds, (c) => ({
                        ...c,
                        fadeOutCurve: e.target.value as FadeCurve,
                      }))
                    }
                  >
                    {FADE_CURVES.map((fc) => (
                      <option key={fc.id} value={fc.id}>
                        {fc.label}
                      </option>
                    ))}
                  </select>
                </div>
              </div>
            )}

            {/* AUDIO FADE & GAIN */}
            {primaryAudio && (
              <div className="insp-section">
                <span className="insp-section-title">AUDIO</span>
                <ParamSlider
                  label="Gain"
                  value={primaryAudio.gainDB}
                  min={-48}
                  max={18}
                  step={0.5}
                  format={(v) => `${v > 0 ? "+" : ""}${v.toFixed(1)} dB`}
                  onChange={(v) => updateClips(audioIds, (c) => ({ ...c, gainDB: v }), true)}
                  onCommit={onCommitProject}
                  onReset={() => updateClips(audioIds, (c) => ({ ...c, gainDB: 0 }))}
                />
                <ParamSlider
                  label="Fade In"
                  value={primaryAudio.fadeIn}
                  min={0}
                  max={Math.max(0.1, primaryAudio.duration * 0.5)}
                  step={0.05}
                  format={(v) => `${v.toFixed(2)}s`}
                  onChange={(v) => updateClips(audioIds, (c) => ({ ...c, fadeIn: v }), true)}
                  onCommit={onCommitProject}
                  onReset={() => updateClips(audioIds, (c) => ({ ...c, fadeIn: 0 }))}
                />
                <ParamSlider
                  label="Fade Out"
                  value={primaryAudio.fadeOut}
                  min={0}
                  max={Math.max(0.1, primaryAudio.duration * 0.5)}
                  step={0.05}
                  format={(v) => `${v.toFixed(2)}s`}
                  onChange={(v) => updateClips(audioIds, (c) => ({ ...c, fadeOut: v }), true)}
                  onCommit={onCommitProject}
                  onReset={() => updateClips(audioIds, (c) => ({ ...c, fadeOut: 0 }))}
                />
                {primaryAudio.linkID && (
                  <button className="pill-btn" style={{ alignSelf: "flex-start" }} onClick={onDetachAudio}>
                    Detach Audio
                  </button>
                )}
              </div>
            )}

            {/* COLOR GRADE (3 Wheels + 5 Sliders, matching screenshot.webp!) */}
            {transformableIds.length > 0 && (
              <div className="insp-section">
                <div className="insp-section-head">
                  <span className="insp-section-title">GRADE</span>
                  <button
                    className="icon-btn sm"
                    style={{ width: 20, height: 20 }}
                    onClick={() => updateGrade({ off: !grade.off }, false)}
                    title={grade.off ? "Enable Grade" : "Bypass Grade"}
                  >
                    <EyeIcon size={12} off={grade.off} />
                  </button>
                  <div style={{ flex: 1 }} />
                  {primary?.grade && (
                    <button
                      className="text-action-btn"
                      style={{ height: 20, fontSize: 10.5 }}
                      onClick={() => updateClips(transformableIds, (c) => ({ ...c, grade: undefined }))}
                    >
                      Reset
                    </button>
                  )}
                </div>

                {/* Built-in Look & .cube 3D LUT picker */}
                <div
                  style={{
                    display: "flex",
                    flexDirection: "column",
                    gap: 6,
                    marginBottom: 8,
                    opacity: grade.off ? 0.4 : 1,
                  }}
                >
                  <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                    <span style={{ fontSize: 11, color: "var(--text-dim)", width: 42, flexShrink: 0 }}>
                      Look
                    </span>
                    <select
                      className="field-select"
                      style={{ flex: 1, height: 24, fontSize: 11 }}
                      value={grade.look ?? ""}
                      onChange={(e) => {
                        const v = e.target.value;
                        updateGrade({ look: v ? v : undefined }, false);
                      }}
                    >
                      <option value="">None</option>
                      {builtInLooks.map((lk) => (
                        <option key={lk} value={lk}>
                          {lk}
                        </option>
                      ))}
                      {grade.look && !builtInLooks.includes(grade.look) && (
                        <option value={grade.look}>
                          LUT: {grade.look.split(/[\\/]/).pop() || grade.look}
                        </option>
                      )}
                    </select>
                    <button
                      className="pill-btn"
                      style={{ height: 24, padding: "0 8px", fontSize: 10.5, flexShrink: 0 }}
                      title="Load custom .cube 3D LUT file"
                      onClick={async () => {
                        const path = await api.pickLut();
                        if (path) {
                          updateGrade({ look: path, lookIntensity: grade.lookIntensity || 1.0 }, false);
                        }
                      }}
                    >
                      .cube…
                    </button>
                  </div>
                  {grade.look && (
                    <ParamSlider
                      label="Strength"
                      value={Math.round((grade.lookIntensity ?? 1) * 100)}
                      min={0}
                      max={100}
                      step={1}
                      format={(v) => `${Math.round(v)}%`}
                      onChange={(v) => updateGrade({ lookIntensity: v / 100 }, true)}
                      onCommit={onCommitProject}
                      onReset={() => updateGrade({ lookIntensity: 1.0 }, false)}
                    />
                  )}
                  {grade.look && !builtInLooks.includes(grade.look) && (
                    <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", fontSize: 11 }}>
                      <span style={{ color: "var(--text-dim)" }}>Look expects</span>
                      <div style={{ display: "inline-flex", gap: 4 }}>
                        <button
                          className={`pill-btn ${!grade.lookIsLog ? "prominent" : ""}`}
                          style={{ height: 22, padding: "0 8px", fontSize: 10.5 }}
                          onClick={() => updateGrade({ lookIsLog: undefined }, false)}
                        >
                          Rec.709
                        </button>
                        <button
                          className={`pill-btn ${grade.lookIsLog ? "prominent" : ""}`}
                          style={{ height: 22, padding: "0 8px", fontSize: 10.5 }}
                          onClick={() => updateGrade({ lookIsLog: true }, false)}
                        >
                          Log
                        </button>
                      </div>
                    </div>
                  )}
                </div>

                <div
                  className="color-wheels-row"
                  style={{ opacity: grade.off ? 0.4 : 1 }}
                >
                  <ColorWheel
                    label="Shadows"
                    point={grade.shadows}
                    onChange={(pt) => updateGrade({ shadows: pt }, true)}
                    onCommit={onCommitProject}
                  />
                  <ColorWheel
                    label="Midtones"
                    point={grade.midtones}
                    onChange={(pt) => updateGrade({ midtones: pt }, true)}
                    onCommit={onCommitProject}
                  />
                  <ColorWheel
                    label="Highlights"
                    point={grade.highlights}
                    onChange={(pt) => updateGrade({ highlights: pt }, true)}
                    onCommit={onCommitProject}
                  />
                </div>

                <div style={{ display: "flex", flexDirection: "column", gap: 7, opacity: grade.off ? 0.4 : 1 }}>
                  <ParamSlider
                    label="Exposure"
                    value={grade.exposure}
                    min={-2}
                    max={2}
                    step={0.05}
                    format={(v) => `${v >= 0 ? "+" : ""}${v.toFixed(2)}`}
                    onChange={(v) => updateGrade({ exposure: v }, true)}
                    onCommit={onCommitProject}
                    onReset={() => updateGrade({ exposure: 0 }, false)}
                  />
                  <ParamSlider
                    label="Contrast"
                    value={grade.contrast}
                    min={-50}
                    max={50}
                    step={1}
                    format={(v) => `${Math.round(v)}`}
                    onChange={(v) => updateGrade({ contrast: v }, true)}
                    onCommit={onCommitProject}
                    onReset={() => updateGrade({ contrast: 0 }, false)}
                  />
                  <ParamSlider
                    label="Saturate"
                    value={grade.saturation}
                    min={-100}
                    max={100}
                    step={1}
                    format={(v) => `${Math.round(v)}`}
                    onChange={(v) => updateGrade({ saturation: v }, true)}
                    onCommit={onCommitProject}
                    onReset={() => updateGrade({ saturation: 0 }, false)}
                  />
                  <ParamSlider
                    label="Temp"
                    value={grade.temperature}
                    min={-50}
                    max={50}
                    step={1}
                    format={(v) => `${Math.round(v)}`}
                    onChange={(v) => updateGrade({ temperature: v }, true)}
                    onCommit={onCommitProject}
                    onReset={() => updateGrade({ temperature: 0 }, false)}
                  />
                  <ParamSlider
                    label="Tint"
                    value={grade.tint}
                    min={-50}
                    max={50}
                    step={1}
                    format={(v) => `${Math.round(v)}`}
                    onChange={(v) => updateGrade({ tint: v }, true)}
                    onCommit={onCommitProject}
                    onReset={() => updateGrade({ tint: 0 }, false)}
                  />
                </div>
              </div>
            )}

            {/* TRANSFORM */}
            {transformableIds.length > 0 && (
              <div className="insp-section">
                <div className="insp-section-head">
                  <span className="insp-section-title">TRANSFORM</span>
                  <div style={{ flex: 1 }} />
                  {primary?.transform && (
                    <button
                      className="text-action-btn"
                      style={{ height: 20, fontSize: 10.5 }}
                      onClick={() =>
                        updateClips(transformableIds, (c) => ({ ...c, transform: undefined }))
                      }
                    >
                      Reset
                    </button>
                  )}
                </div>
                <ParamSlider
                  label="Scale"
                  value={tf.scale * 100}
                  min={10}
                  max={400}
                  step={1}
                  format={(v) => `${Math.round(v)}%`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({
                        ...c,
                        transform: { ...(c.transform ?? defaultTransform()), scale: v / 100 },
                      }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                  onReset={() =>
                    updateClips(transformableIds, (c) => ({
                      ...c,
                      transform: { ...(c.transform ?? defaultTransform()), scale: 1 },
                    }))
                  }
                />
                <ParamSlider
                  label="Position X"
                  value={tf.x * 100}
                  min={-100}
                  max={100}
                  step={0.5}
                  format={(v) => `${v.toFixed(1)}%`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({
                        ...c,
                        transform: { ...(c.transform ?? defaultTransform()), x: v / 100 },
                      }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                  onReset={() =>
                    updateClips(transformableIds, (c) => ({
                      ...c,
                      transform: { ...(c.transform ?? defaultTransform()), x: 0 },
                    }))
                  }
                />
                <ParamSlider
                  label="Position Y"
                  value={tf.y * 100}
                  min={-100}
                  max={100}
                  step={0.5}
                  format={(v) => `${v.toFixed(1)}%`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({
                        ...c,
                        transform: { ...(c.transform ?? defaultTransform()), y: v / 100 },
                      }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                  onReset={() =>
                    updateClips(transformableIds, (c) => ({
                      ...c,
                      transform: { ...(c.transform ?? defaultTransform()), y: 0 },
                    }))
                  }
                />
              </div>
            )}

            {/* SPEED & TIME */}
            {primary && (primary.kind === "video" || primary.kind === "audio") && (
              <div className="insp-section">
                <span className="insp-section-title">SPEED</span>
                <ParamSlider
                  label="Rate"
                  value={primary.speed}
                  min={0.25}
                  max={4}
                  step={0.05}
                  format={(v) => `${v.toFixed(2)}×`}
                  onChange={(v) => {
                    const ids = selectedClips.map((c) => c.id);
                    updateClips(
                      ids,
                      (c) => {
                        const srcLen = c.duration * (c.speed || 1);
                        return { ...c, speed: v, duration: Math.max(0.1, srcLen / v) };
                      },
                      true,
                    );
                  }}
                  onCommit={onCommitProject}
                  onReset={() => {
                    const ids = selectedClips.map((c) => c.id);
                    updateClips(ids, (c) => {
                      const srcLen = c.duration * (c.speed || 1);
                      return { ...c, speed: 1, duration: Math.max(0.1, srcLen) };
                    });
                  }}
                />
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                  <button
                    className={`pill-btn ${primary.reversed ? "prominent" : ""}`}
                    onClick={() => onReverse(false)}
                  >
                    {primary.reversed ? "Reversed" : "Reverse"}
                  </button>
                  {clipGroupsCount > 1 && (
                    <button className="pill-btn" onClick={() => onReverse(true)}>
                      Reverse as Group
                    </button>
                  )}
                  {primary.kind === "video" && !primary.freeze && (
                    <button className="pill-btn" onClick={onFreezeFrame}>
                      Freeze Frame
                    </button>
                  )}
                </div>
              </div>
            )}

            {/* OPTIONAL EFFECT: BLEND (18 modes + live hover preview `6451a9d`) */}
            {primary?.blend && (
              <div className="insp-section">
                <EffectSectionHead
                  title="BLEND"
                  on={primary.blend.on}
                  onToggleOn={() =>
                    updateClips(transformableIds, (c) => ({
                      ...c,
                      blend: { ...c.blend!, on: !c.blend!.on },
                    }))
                  }
                  onCopy={() => onCopySection("blend", primary.id)}
                  onRemove={() =>
                    updateClips(transformableIds, (c) => ({ ...c, blend: undefined }))
                  }
                />
                <div style={{ position: "relative", opacity: primary.blend.on ? 1 : 0.4 }}>
                  <button
                    className="field-select"
                    style={{
                      width: "100%",
                      textAlign: "left",
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      cursor: "pointer",
                    }}
                    onClick={() => setBlendMenuOpen((v) => !v)}
                  >
                    <span>
                      {BLEND_GROUPS.flatMap((g) => g.modes).find(
                        (m) => m.id === primary.blend!.mode,
                      )?.label ?? primary.blend.mode}
                    </span>
                    <span style={{ fontSize: 10, color: "var(--text-faint)" }}>▾</span>
                  </button>
                  {blendMenuOpen && (
                    <div
                      className="ctx-menu"
                      style={{
                        position: "absolute",
                        left: 0,
                        right: 0,
                        top: 28,
                        maxHeight: 260,
                        overflowY: "auto",
                        zIndex: 70,
                      }}
                      onMouseLeave={() => {
                        api.setBlendPreview(null, null).then(onRequestRender).catch(() => {});
                      }}
                    >
                      {BLEND_GROUPS.map((grp, gi) => (
                        <div key={grp.label}>
                          {gi > 0 && <div className="ctx-sep" />}
                          {grp.modes.map((m) => (
                            <button
                              key={m.id}
                              className="ctx-item"
                              onMouseEnter={() => {
                                api
                                  .setBlendPreview(primary.id, m.id)
                                  .then(onRequestRender)
                                  .catch(() => {});
                              }}
                              onClick={() => {
                                api.setBlendPreview(null, null).catch(() => {});
                                updateClips(transformableIds, (c) => ({
                                  ...c,
                                  blend: { ...c.blend!, mode: m.id, on: true },
                                }));
                                setBlendMenuOpen(false);
                              }}
                            >
                              <span>{m.label}</span>
                              {primary.blend!.mode === m.id && (
                                <span style={{ color: "var(--accent)" }}>✓</span>
                              )}
                            </button>
                          ))}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
                <div style={{ opacity: primary.blend.on ? 1 : 0.4 }}>
                  <ParamSlider
                    label="Opacity"
                    value={primary.blend.opacity}
                    min={0}
                    max={100}
                    step={1}
                    format={(v) => `${Math.round(v)}%`}
                    onChange={(v) =>
                      updateClips(
                        transformableIds,
                        (c) => ({ ...c, blend: { ...c.blend!, opacity: v } }),
                        true,
                      )
                    }
                    onCommit={onCommitProject}
                    onReset={() =>
                      updateClips(transformableIds, (c) => ({
                        ...c,
                        blend: { ...c.blend!, opacity: 100 },
                      }))
                    }
                  />
                </div>
              </div>
            )}

            {/* OPTIONAL EFFECT: FILM GRAIN (`3a7ad13`, `5fe41d8`, `05798fe`) */}
            {primary?.grain && (
              <div className="insp-section">
                <EffectSectionHead
                  title="GRAIN"
                  on={primary.grain.on}
                  onToggleOn={() =>
                    updateClips(transformableIds, (c) => ({
                      ...c,
                      grain: { ...c.grain!, on: !c.grain!.on },
                    }))
                  }
                  onCopy={() => onCopySection("grain", primary.id)}
                  onRemove={() =>
                    updateClips(transformableIds, (c) => ({ ...c, grain: undefined }))
                  }
                />
                <div style={{ display: "flex", flexDirection: "column", gap: 6, opacity: primary.grain.on ? 1 : 0.4 }}>
                  <ParamSlider
                    label="Amount"
                    value={primary.grain.amount}
                    min={0}
                    max={100}
                    step={1}
                    format={(v) => `${Math.round(v)}`}
                    onChange={(v) =>
                      updateClips(
                        transformableIds,
                        (c) => ({ ...c, grain: { ...c.grain!, amount: v } }),
                        true,
                      )
                    }
                    onCommit={onCommitProject}
                    onReset={() =>
                      updateClips(transformableIds, (c) => ({
                        ...c,
                        grain: { ...c.grain!, amount: 45 },
                      }))
                    }
                  />
                  <ParamSlider
                    label="Size"
                    value={primary.grain.size}
                    min={0}
                    max={100}
                    step={1}
                    format={(v) => `${Math.round(v)}`}
                    onChange={(v) =>
                      updateClips(
                        transformableIds,
                        (c) => ({ ...c, grain: { ...c.grain!, size: v } }),
                        true,
                      )
                    }
                    onCommit={onCommitProject}
                    onReset={() =>
                      updateClips(transformableIds, (c) => ({
                        ...c,
                        grain: { ...c.grain!, size: 30 },
                      }))
                    }
                  />
                  <ParamSlider
                    label="Roughness"
                    value={primary.grain.roughness}
                    min={0}
                    max={100}
                    step={1}
                    format={(v) => `${Math.round(v)}`}
                    onChange={(v) =>
                      updateClips(
                        transformableIds,
                        (c) => ({ ...c, grain: { ...c.grain!, roughness: v } }),
                        true,
                      )
                    }
                    onCommit={onCommitProject}
                    onReset={() =>
                      updateClips(transformableIds, (c) => ({
                        ...c,
                        grain: { ...c.grain!, roughness: 10 },
                      }))
                    }
                  />
                  <ParamSlider
                    label="Chroma"
                    value={primary.grain.chroma ?? 10}
                    min={0}
                    max={100}
                    step={1}
                    format={(v) => `${Math.round(v)}`}
                    onChange={(v) =>
                      updateClips(
                        transformableIds,
                        (c) => ({ ...c, grain: { ...c.grain!, chroma: v } }),
                        true,
                      )
                    }
                    onCommit={onCommitProject}
                    onReset={() =>
                      updateClips(transformableIds, (c) => ({
                        ...c,
                        grain: { ...c.grain!, chroma: 10 },
                      }))
                    }
                  />
                </div>
              </div>
            )}

            {/* OPTIONAL EFFECT: MASK */}
            {primary?.mask && (
              <div className="insp-section">
                <EffectSectionHead
                  title="MASK"
                  on={primary.mask.on}
                  onToggleOn={() =>
                    updateClips(transformableIds, (c) => ({
                      ...c,
                      mask: { ...c.mask!, on: !c.mask!.on },
                    }))
                  }
                  onCopy={() => onCopySection("mask", primary.id)}
                  onRemove={() => updateClips(transformableIds, (c) => ({ ...c, mask: undefined }))}
                />
                <ParamSlider
                  label="Width"
                  value={primary.mask.width * 100}
                  min={5}
                  max={100}
                  step={1}
                  format={(v) => `${Math.round(v)}%`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({ ...c, mask: { ...c.mask!, width: v / 100 } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
                <ParamSlider
                  label="Height"
                  value={primary.mask.height * 100}
                  min={5}
                  max={100}
                  step={1}
                  format={(v) => `${Math.round(v)}%`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({ ...c, mask: { ...c.mask!, height: v / 100 } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
                <ParamSlider
                  label="Corners"
                  value={primary.mask.corners}
                  min={0}
                  max={100}
                  step={1}
                  format={(v) => `${Math.round(v)}%`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({ ...c, mask: { ...c.mask!, corners: v } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
                <ParamSlider
                  label="Feather"
                  value={primary.mask.feather}
                  min={0}
                  max={100}
                  step={1}
                  format={(v) => `${Math.round(v)}%`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({ ...c, mask: { ...c.mask!, feather: v } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
              </div>
            )}

            {/* OPTIONAL EFFECT: CHROMA KEY */}
            {primary?.greenScreen && (
              <div className="insp-section">
                <EffectSectionHead
                  title="CHROMA KEY"
                  on={primary.greenScreen.on}
                  onToggleOn={() =>
                    updateClips(transformableIds, (c) => ({
                      ...c,
                      greenScreen: { ...c.greenScreen!, on: !c.greenScreen!.on },
                    }))
                  }
                  onCopy={() => onCopySection("greenScreen", primary.id)}
                  onRemove={() =>
                    updateClips(transformableIds, (c) => ({ ...c, greenScreen: undefined }))
                  }
                />
                <ParamSlider
                  label="Threshold"
                  value={primary.greenScreen.threshold}
                  min={0}
                  max={100}
                  step={1}
                  format={(v) => `${Math.round(v)}`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({ ...c, greenScreen: { ...c.greenScreen!, threshold: v } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
                <ParamSlider
                  label="Feather"
                  value={primary.greenScreen.feather}
                  min={0}
                  max={50}
                  step={1}
                  format={(v) => `${Math.round(v)}`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({ ...c, greenScreen: { ...c.greenScreen!, feather: v } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
              </div>
            )}

            {/* OPTIONAL EFFECT: DROP SHADOW */}
            {primary?.dropShadow && (
              <div className="insp-section">
                <EffectSectionHead
                  title="DROP SHADOW"
                  on={primary.dropShadow.on}
                  onToggleOn={() =>
                    updateClips(transformableIds, (c) => ({
                      ...c,
                      dropShadow: { ...c.dropShadow!, on: !c.dropShadow!.on },
                    }))
                  }
                  onCopy={() => onCopySection("dropShadow", primary.id)}
                  onRemove={() =>
                    updateClips(transformableIds, (c) => ({ ...c, dropShadow: undefined }))
                  }
                />
                <ParamSlider
                  label="Opacity"
                  value={primary.dropShadow.opacity * 100}
                  min={0}
                  max={100}
                  step={1}
                  format={(v) => `${Math.round(v)}%`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({ ...c, dropShadow: { ...c.dropShadow!, opacity: v / 100 } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
                <ParamSlider
                  label="Blur"
                  value={primary.dropShadow.blur}
                  min={0}
                  max={60}
                  step={1}
                  format={(v) => `${Math.round(v)}`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({ ...c, dropShadow: { ...c.dropShadow!, blur: v } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
              </div>
            )}

            {/* OPTIONAL EFFECT: HUE / SATURATION */}
            {primary?.hueSaturation && (
              <div className="insp-section">
                <EffectSectionHead
                  title="HUE / SATURATION"
                  on={primary.hueSaturation.on}
                  onToggleOn={() =>
                    updateClips(transformableIds, (c) => ({
                      ...c,
                      hueSaturation: { ...c.hueSaturation!, on: !c.hueSaturation!.on },
                    }))
                  }
                  onCopy={() => onCopySection("hueSaturation", primary.id)}
                  onRemove={() =>
                    updateClips(transformableIds, (c) => ({ ...c, hueSaturation: undefined }))
                  }
                />
                <select
                  className="field-select"
                  value={hueRange}
                  onChange={(e) => setHueRange(e.target.value as HueRange)}
                >
                  {HUE_RANGES.map((r) => (
                    <option key={r} value={r}>
                      {r[0].toUpperCase() + r.slice(1)}
                    </option>
                  ))}
                </select>
                {(() => {
                  const sh = primary.hueSaturation!.shifts[hueRange] ?? {
                    hue: 0,
                    saturation: 0,
                    lightness: 0,
                  };
                  const setShift = (patch: Partial<typeof sh>) =>
                    updateClips(
                      transformableIds,
                      (c) => ({
                        ...c,
                        hueSaturation: {
                          ...c.hueSaturation!,
                          shifts: {
                            ...c.hueSaturation!.shifts,
                            [hueRange]: { ...sh, ...patch },
                          },
                        },
                      }),
                      true,
                    );
                  return (
                    <>
                      <ParamSlider
                        label="Hue"
                        value={sh.hue}
                        min={-180}
                        max={180}
                        step={1}
                        format={(v) => `${Math.round(v)}°`}
                        onChange={(v) => setShift({ hue: v })}
                        onCommit={onCommitProject}
                      />
                      <ParamSlider
                        label="Saturation"
                        value={sh.saturation}
                        min={-100}
                        max={100}
                        step={1}
                        format={(v) => `${Math.round(v)}`}
                        onChange={(v) => setShift({ saturation: v })}
                        onCommit={onCommitProject}
                      />
                      <ParamSlider
                        label="Lightness"
                        value={sh.lightness}
                        min={-100}
                        max={100}
                        step={1}
                        format={(v) => `${Math.round(v)}`}
                        onChange={(v) => setShift({ lightness: v })}
                        onCommit={onCommitProject}
                      />
                    </>
                  );
                })()}
              </div>
            )}

            {/* OPTIONAL EFFECT: LEVELS */}
            {primary?.levels && (
              <div className="insp-section">
                <EffectSectionHead
                  title="LEVELS"
                  on={primary.levels.on}
                  onToggleOn={() =>
                    updateClips(transformableIds, (c) => ({
                      ...c,
                      levels: { ...c.levels!, on: !c.levels!.on },
                    }))
                  }
                  onCopy={() => onCopySection("levels", primary.id)}
                  onRemove={() =>
                    updateClips(transformableIds, (c) => ({ ...c, levels: undefined }))
                  }
                />
                <ParamSlider
                  label="Black"
                  value={primary.levels.black}
                  min={0}
                  max={250}
                  step={1}
                  format={(v) => `${Math.round(v)}`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({ ...c, levels: { ...c.levels!, black: v } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
                <ParamSlider
                  label="White"
                  value={primary.levels.white}
                  min={5}
                  max={255}
                  step={1}
                  format={(v) => `${Math.round(v)}`}
                  onChange={(v) =>
                    updateClips(
                      transformableIds,
                      (c) => ({ ...c, levels: { ...c.levels!, white: v } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
              </div>
            )}

            {/* OPTIONAL EFFECT: EQUALIZER (`adde390`, `096c29c`) */}
            {primaryAudio?.eq && (
              <div className="insp-section">
                <EffectSectionHead
                  title="EQUALIZER"
                  on={primaryAudio.eq.on}
                  onToggleOn={() =>
                    updateClips(audioIds, (c) => ({
                      ...c,
                      eq: { ...c.eq!, on: !c.eq!.on },
                    }))
                  }
                  onCopy={() => onCopySection("equalizer", primaryAudio.id)}
                  onRemove={() => updateClips(audioIds, (c) => ({ ...c, eq: undefined }))}
                />
                <div style={{ display: "flex", flexDirection: "column", gap: 6, opacity: primaryAudio.eq.on ? 1 : 0.4 }}>
                  <div style={{ display: "flex", flexWrap: "wrap", gap: 4 }}>
                    {EQ_PRESETS.map((pr) => {
                      const active =
                        primaryAudio.eq!.cutRumble === pr.eq.cutRumble &&
                        Math.abs(primaryAudio.eq!.bass - pr.eq.bass) < 0.05 &&
                        Math.abs(primaryAudio.eq!.mid - pr.eq.mid) < 0.05 &&
                        Math.abs(primaryAudio.eq!.treble - pr.eq.treble) < 0.05;
                      return (
                        <button
                          key={pr.id}
                          className={`pill-btn ${active ? "prominent" : ""}`}
                          style={{ height: 22, padding: "0 7px", fontSize: 10.5 }}
                          onClick={() =>
                            updateClips(audioIds, (c) => ({ ...c, eq: { ...pr.eq } }))
                          }
                        >
                          {pr.label}
                        </button>
                      );
                    })}
                  </div>
                  <label style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 11.5, color: "var(--text-dim)" }}>
                    <input
                      type="checkbox"
                      checked={primaryAudio.eq.cutRumble}
                      onChange={(e) =>
                        updateClips(audioIds, (c) => ({
                          ...c,
                          eq: { ...c.eq!, cutRumble: e.target.checked },
                        }))
                      }
                    />
                    Low cut (80 Hz rumble)
                  </label>
                  <ParamSlider
                    label="Bass"
                    value={primaryAudio.eq.bass}
                    min={-12}
                    max={12}
                    step={0.5}
                    format={(v) => `${v > 0 ? "+" : ""}${v.toFixed(1)} dB`}
                    onChange={(v) =>
                      updateClips(audioIds, (c) => ({ ...c, eq: { ...c.eq!, bass: v } }), true)
                    }
                    onCommit={onCommitProject}
                    onReset={() =>
                      updateClips(audioIds, (c) => ({ ...c, eq: { ...c.eq!, bass: 0 } }))
                    }
                  />
                  <ParamSlider
                    label="Mid"
                    value={primaryAudio.eq.mid}
                    min={-12}
                    max={12}
                    step={0.5}
                    format={(v) => `${v > 0 ? "+" : ""}${v.toFixed(1)} dB`}
                    onChange={(v) =>
                      updateClips(audioIds, (c) => ({ ...c, eq: { ...c.eq!, mid: v } }), true)
                    }
                    onCommit={onCommitProject}
                    onReset={() =>
                      updateClips(audioIds, (c) => ({ ...c, eq: { ...c.eq!, mid: 0 } }))
                    }
                  />
                  <ParamSlider
                    label="Treble"
                    value={primaryAudio.eq.treble}
                    min={-12}
                    max={12}
                    step={0.5}
                    format={(v) => `${v > 0 ? "+" : ""}${v.toFixed(1)} dB`}
                    onChange={(v) =>
                      updateClips(audioIds, (c) => ({ ...c, eq: { ...c.eq!, treble: v } }), true)
                    }
                    onCommit={onCommitProject}
                    onReset={() =>
                      updateClips(audioIds, (c) => ({ ...c, eq: { ...c.eq!, treble: 0 } }))
                    }
                  />
                </div>
              </div>
            )}

            {/* OPTIONAL EFFECT: VOICE ISOLATION */}
            {primaryAudio?.voiceIsolation && (
              <div className="insp-section">
                <EffectSectionHead
                  title="VOICE ISOLATION"
                  on={primaryAudio.voiceIsolation.on}
                  onToggleOn={() =>
                    updateClips(audioIds, (c) => ({
                      ...c,
                      voiceIsolation: { ...c.voiceIsolation!, on: !c.voiceIsolation!.on },
                    }))
                  }
                  onCopy={() => onCopySection("voiceIsolation", primaryAudio.id)}
                  onRemove={() =>
                    updateClips(audioIds, (c) => ({ ...c, voiceIsolation: undefined }))
                  }
                />
                <ParamSlider
                  label="Amount"
                  value={primaryAudio.voiceIsolation.amount}
                  min={0}
                  max={100}
                  step={1}
                  format={(v) => `${Math.round(v)}%`}
                  onChange={(v) =>
                    updateClips(
                      audioIds,
                      (c) => ({ ...c, voiceIsolation: { ...c.voiceIsolation!, amount: v } }),
                      true,
                    )
                  }
                  onCommit={onCommitProject}
                />
              </div>
            )}
          </>
        )}
      </div>
    </aside>
  );
}
