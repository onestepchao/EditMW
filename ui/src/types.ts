// Exact TypeScript mirrors of editroom-core (compatible with macOS Editroom .room JSON).

export type Rgba = {
  r: number;
  g: number;
  b: number;
  a: number;
};

export type TrackKind = "video" | "audio";

export type Track = {
  id: string;
  kind: TrackKind;
  hidden: boolean;
  muted: boolean;
  gainDB: number;
  solo: boolean;
  locked: boolean;
  duckUnder?: string;
  duckDB: number;
  name?: string;
};

export type ClipKind = "video" | "audio" | "image" | "solid" | "text";

export type FadeCurve = "linear" | "easeIn" | "easeOut" | "smooth";

export type TransitionKind = "dissolve" | "dipToBlack" | "wipe";

export type Transition = {
  kind: TransitionKind;
  duration: number;
};

export type WheelPoint = {
  x: number;
  y: number;
};

export type ColorGrade = {
  look?: string;
  lookIntensity: number;
  exposure: number;
  contrast: number;
  saturation: number;
  temperature: number;
  tint: number;
  shadows: WheelPoint;
  midtones: WheelPoint;
  highlights: WheelPoint;
  shadowsLevel: number;
  midtonesLevel: number;
  highlightsLevel: number;
  off: boolean;
  lookIsLog?: boolean;
};

export type BlendMode =
  | "normal"
  | "darken"
  | "multiply"
  | "colorBurn"
  | "linearBurn"
  | "lighten"
  | "screen"
  | "colorDodge"
  | "add"
  | "overlay"
  | "softLight"
  | "hardLight"
  | "difference"
  | "exclusion"
  | "hue"
  | "saturation"
  | "color"
  | "luminosity";

export type ClipBlend = {
  on: boolean;
  mode: BlendMode;
  opacity: number;
};

export type FilmGrain = {
  on: boolean;
  amount: number;
  size: number;
  roughness: number;
  chroma?: number;
};

export type Equalizer = {
  on: boolean;
  cutRumble: boolean;
  bass: number;
  mid: number;
  treble: number;
};

export type CaptionAlign = "left" | "center" | "right";

export type CaptionStyle = {
  size: number;
  y: number;
  highlight: boolean;
  textColor: Rgba;
  highlightColor: Rgba;
  outline: boolean;
  outlineColor: Rgba;
  fontName?: string;
  bold?: boolean;
  tracking?: number;
  shadow?: TextShadow;
  align?: CaptionAlign;
  x?: number;
  reveal?: boolean;
};

export type CaptionTrack = {
  hidden: boolean;
  style: CaptionStyle;
};

export type ClipSection =
  | "grade"
  | "hueSaturation"
  | "levels"
  | "grain"
  | "mask"
  | "greenScreen"
  | "dropShadow"
  | "blend"
  | "voiceIsolation"
  | "equalizer"
  | "playback"
  | "transform"
  | "videoFade"
  | "audioFade"
  | "solid"
  | "text"
  | "outline"
  | "shadow"
  | "titlePosition";

export type InspectorClipboardStatus = {
  canPasteProperties: boolean;
  pasteableSection?: ClipSection | null;
  pasteableSectionLabel?: string | null;
};

export type ZoomMode = "in" | "inOut" | "out";

export type ZoomMove = {
  mode: ZoomMode;
  from?: number;
  p1: number;
  p2: number;
  p3: number;
  p4: number;
  smooth: boolean;
};

export type AxisMove = {
  mode: ZoomMode;
  from: number;
  p1: number;
  p2: number;
  p3: number;
  p4: number;
  smooth: boolean;
};

export type ClipTransform = {
  scale: number;
  x: number;
  y: number;
  zoom?: ZoomMove;
  xMove?: AxisMove;
  yMove?: AxisMove;
};

export type TextOutline = {
  on: boolean;
  color: Rgba;
  width: number;
};

export type TextShadow = {
  on: boolean;
  color: Rgba;
  opacity: number;
  blur: number;
  distance: number;
  angle?: number;
};

export type TextStyle = {
  string: string;
  fontName: string;
  bold: boolean;
  size: number;
  color: Rgba;
  x: number;
  y: number;
  outline?: TextOutline;
  shadow?: TextShadow;
  tracking?: number;
};

export type ClipMask = {
  on: boolean;
  x: number;
  y: number;
  width: number;
  height: number;
  rotation: number;
  feather: number;
  corners: number;
  keepOutside: boolean;
  shadow?: number;
};

export type HueRange =
  | "master"
  | "reds"
  | "yellows"
  | "greens"
  | "cyans"
  | "blues"
  | "magentas";

export type HueShift = {
  hue: number;
  saturation: number;
  lightness: number;
};

export type HueSaturation = {
  on: boolean;
  shifts: Partial<Record<HueRange, HueShift>>;
};

export type LevelsAdjust = {
  on: boolean;
  black: number;
  white: number;
  midtones?: number;
};

export type VoiceIsolation = {
  on: boolean;
  amount: number;
};

export type ChromaKey = {
  on: boolean;
  blue: boolean;
  threshold: number;
  feather: number;
};

export type Clip = {
  id: string;
  trackID: string;
  kind: ClipKind;
  assetID?: string;
  start: number;
  duration: number;
  sourceStart: number;
  speed: number;
  fadeIn: number;
  fadeOut: number;
  fadeInCurve?: FadeCurve;
  fadeOutCurve?: FadeCurve;
  gainDB: number;
  linkID?: string;
  color: Rgba;
  text: TextStyle;
  grade?: ColorGrade;
  transform?: ClipTransform;
  transitionIn?: Transition;
  freeze?: boolean;
  reversedFrom?: { assetID: string; sourceStart: number };
  reversed?: boolean;
  ramp?: unknown;
  captioned?: boolean;
  mask?: ClipMask;
  greenScreen?: ChromaKey;
  dropShadow?: TextShadow;
  hueSaturation?: HueSaturation;
  levels?: LevelsAdjust;
  grain?: FilmGrain;
  blend?: ClipBlend;
  voiceIsolation?: VoiceIsolation;
  eq?: Equalizer;
};

export type MediaKind = "video" | "audio" | "image";

export type MediaAsset = {
  id: string;
  path: string;
  relativePath?: string;
  playablePath?: string;
  name: string;
  kind: MediaKind;
  duration: number;
  width: number;
  height: number;
  fps: number;
  hasAudio: boolean;
  bookmark?: string;
};

export type MarkerTint = "white" | "yellow" | "green" | "blue" | "purple" | "red";

export type Marker = {
  id: string;
  time: number;
  name: string;
  tint: MarkerTint;
};

export type Project = {
  width: number;
  height: number;
  fps: number;
  hdr?: boolean;
  settingsLocked: boolean;
  videoTracks: Track[];
  audioTracks: Track[];
  clips: Clip[];
  assets: MediaAsset[];
  exportName?: string;
  exportDir?: string;
  markers?: Marker[];
  inPoint?: number;
  outPoint?: number;
  magicHistory?: { text: string; tab: string; date: number }[];
  captions?: CaptionTrack;
  captionFixes?: unknown;
  folders?: unknown[];
  hiddenMedia?: string[];
};

export type TabSummary = {
  slot: string;
  title: string;
  filePath?: string;
  isDirty: boolean;
  active: boolean;
  canUndo: boolean;
  canRedo: boolean;
  clipCount: number;
  assetCount: number;
  durationSec: number;
};

export type EditorSnapshot = {
  project: Project;
  tabs: TabSummary[];
  selection: string[];
  playhead: number;
};

export type AppInfo = {
  name: string;
  version: string;
  upstream: string;
  ffmpeg: string;
  project_extensions: string[];
  install_mode?: "portable" | "installed";
  data_dir?: string;
  install_dir?: string;
  p6_verify?: boolean;
  p7_verify?: boolean;
};

export type UpdateCheckResult = {
  status: "up_to_date" | "update_available" | "error";
  currentVersion: string;
  latestVersion?: string | null;
  releaseNotes?: string | null;
  downloadUrl?: string | null;
  portableUrl?: string | null;
  sha256?: string | null;
  publishedAt?: string | null;
  feedUrl: string;
  checkedAt: number;
  error?: string | null;
};

export type LicenseBundle = {
  mit: string;
  thirdParty: string;
  ffmpegLgpl: string;
};

export type PlaybackStatus = {
  playing: boolean;
  timeSec: number;
};

export type DragPayload =
  | { kind: "asset"; id: string }
  | { kind: "text" }
  | { kind: "solid" };

export type Waveform = {
  peaksPerSecond: number;
  peaks: number[];
  left?: number[];
  right?: number[];
};

export type MeterReading = {
  level: number;
  peak: number;
  clipped: boolean;
};

export type MeterSnapshot = {
  master: MeterReading;
  tracks: Record<string, MeterReading>;
};

export type EditorTool = "move" | "cut";

export type SourceHoverPreview = {
  asset: MediaAsset;
  fraction: number;
  imageUrl?: string;
};

export type LoudnessResult = {
  lufs: number;
  peakDb: number;
  truePeakDb: number;
};

export type ExportFormat = "mp4" | "wav" | "fcpxml";
export type ExportCodec = "h264" | "hevc";
export type ExportQuality = "high" | "web";
export type ExportShape = "original" | "16:9" | "9:16" | "1:1" | "4:5";

export type ExportSettings = {
  format: ExportFormat;
  height: number | null;
  codec: ExportCodec;
  quality: ExportQuality;
  includeAudio: boolean;
  loudness: number | null;
  shape: ExportShape;
  reframe: [number, number];
  rangeOnly: boolean;
};

export type ExportJobStatus = {
  id: string;
  status: "running" | "done" | "failed" | "cancelled";
  progress: number;
  outputPath: string;
  encoder?: string | null;
  loudness?: LoudnessResult | null;
  fileBytes?: number | null;
  error?: string | null;
};

export type McpClient = {
  id: string;
  name: string;
  lastSeenUnix: number;
};

export type McpServerStatus = {
  running: boolean;
  enabled: boolean;
  port?: number | null;
  endpoint?: string | null;
  clients: McpClient[];
  problem?: string | null;
};

export type AgentApp = "codex" | "antigravity" | "claudeDesktop" | "claudeCode";
export type AgentConnectState = "missing" | "ready" | "connected" | { failed: string };

export type AgentStatusItem = {
  app: AgentApp;
  title: string;
  state: AgentConnectState;
  detail: string;
  cliPath?: string | null;
  configPath?: string | null;
};

export type CodexModelOption = {
  id: string;
  name: string;
  efforts: string[];
  defaultEffort: string;
};

export type AgentCursorEvent = {
  seq: number;
  agent: string;
  color: string;
  tool: string;
  label: string;
  clipId?: string | null;
  timeSec?: number | null;
  track?: string | null;
  timestampUnix: number;
};

export type LiveSyncPayload = {
  projectRev: number;
  cursors: AgentCursorEvent[];
};

export type MagicTab = "codex" | "gemini" | "local" | "claude";

export type MagicNote = {
  agent: MagicTab;
  text: string;
  changed: boolean;
  detail: string;
};

export type MagicReplayStep = {
  agent: string;
  color: string;
  tool: string;
  label: string;
  clipId?: string | null;
  timeSec?: number | null;
  track?: string | null;
};

export type MagicStatus = {
  running: boolean;
  tab?: MagicTab | null;
  status?: string | null;
  note?: MagicNote | null;
  error?: string | null;
  toolCalls: number;
  elapsedSec: number;
  replaySteps: MagicReplayStep[];
};

export function defaultColorGrade(): ColorGrade {
  return {
    lookIntensity: 1.0,
    exposure: 0,
    contrast: 0,
    saturation: 0,
    temperature: 0,
    tint: 0,
    shadows: { x: 0, y: 0 },
    midtones: { x: 0, y: 0 },
    highlights: { x: 0, y: 0 },
    shadowsLevel: 0,
    midtonesLevel: 0,
    highlightsLevel: 0,
    off: false,
  };
}

export function defaultTransform(): ClipTransform {
  return { scale: 1.0, x: 0, y: 0 };
}

export function projectDuration(p: Project): number {
  let end = 0;
  for (const c of p.clips) {
    const e = c.start + c.duration;
    if (e > end) end = e;
  }
  return end;
}

export function clipDisplayName(p: Project, c: Clip): string {
  if (c.kind === "text") {
    const s = (c.text?.string || "Text").replace(/\s+/g, " ").trim();
    return s ? `Text: ${s.slice(0, 24)}` : "Text";
  }
  if (c.kind === "solid") return "Solid";
  const a = c.assetID ? p.assets.find((x) => x.id === c.assetID) : undefined;
  return a ? a.name : c.kind;
}

export function rgbaToHex(c: Rgba): string {
  const h = (v: number) =>
    Math.round(Math.max(0, Math.min(1, v)) * 255)
      .toString(16)
      .padStart(2, "0");
  return `#${h(c.r)}${h(c.g)}${h(c.b)}`;
}

export function hexToRgba(hex: string, a = 1): Rgba {
  const clean = hex.replace(/^#/, "");
  if (clean.length !== 6) return { r: 1, g: 1, b: 1, a };
  const n = parseInt(clean, 16);
  return {
    r: ((n >> 16) & 0xff) / 255,
    g: ((n >> 8) & 0xff) / 255,
    b: (n & 0xff) / 255,
    a,
  };
}

export const MARKER_HEX: Record<MarkerTint, string> = {
  white: "#EDEDEA",
  yellow: "#F2B33D",
  green: "#6CC08B",
  blue: "#5B9BF0",
  purple: "#B07CF0",
  red: "#F0503C",
};
