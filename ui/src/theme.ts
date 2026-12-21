// Exact palette port of Editroom/UI/Theme.swift (Auto, Dark, Grey, Amber, Light).

export type AppTheme = "auto" | "dark" | "grey" | "amber" | "light";
export type ResolvedTheme = "dark" | "grey" | "amber" | "light";
export type TimeStyle = "timecode" | "simple";
export type MediaLayout = "thumbnails" | "list";

export interface Palette {
  bg: string;
  panel: string;
  lane: string;
  laneAlt: string;
  raised: string;
  field: string;
  inkRgb: string;
  strokeAlpha: number;
  hoverAlpha: number;
  text: string;
  textDim: string;
  textFaint: string;
  onText: string;
  accent: string;
  video: string;
  audio: string;
  textClip: string;
  clipStroke: string;
  offline: string;
  hint: string;
  well: string;
  control: string;
  button: string;
  buttonHover: string;
  transport: string;
  outline: string;
  meterLow: string;
  chip: string;
  sheet: string;
  sheetField: string;
  sheetFieldHover: string;
  sheetFieldStroke: string;
  sheetLabel: string;
  selection: string;
  isLight: boolean;
}

export const PALETTES: Record<ResolvedTheme, Palette> = {
  dark: {
    bg: "#0A0A0A",
    panel: "#111111",
    lane: "#0D0D0D",
    laneAlt: "#0A0A0A",
    raised: "#1A1A1A",
    field: "#181818",
    inkRgb: "255, 255, 255",
    strokeAlpha: 0.085,
    hoverAlpha: 0.07,
    text: "#F2F2F0",
    textDim: "#9A9A96",
    textFaint: "#5C5C59",
    onText: "#0A0A0A",
    accent: "#FF4A1C",
    video: "#1E1E1E",
    audio: "#151515",
    textClip: "#1B1B1B",
    clipStroke: "#2C2C2C",
    offline: "#5A1F1F",
    hint: "#3E3E3C",
    well: "#262626",
    control: "#3A3A3A",
    button: "#242424",
    buttonHover: "#2E2E2E",
    transport: "#161616",
    outline: "#2C2C2C",
    meterLow: "#D9D9D6",
    chip: "#C9C9C5",
    sheet: "#141414",
    sheetField: "#1E1E1E",
    sheetFieldHover: "#262626",
    sheetFieldStroke: "#2E2E2E",
    sheetLabel: "#A8A8A4",
    selection: "#FFFFFF",
    isLight: false,
  },
  grey: {
    bg: "#1C1C1C",
    panel: "#232323",
    lane: "#1F1F1F",
    laneAlt: "#1C1C1C",
    raised: "#2D2D2D",
    field: "#2A2A2A",
    inkRgb: "255, 255, 255",
    strokeAlpha: 0.09,
    hoverAlpha: 0.07,
    text: "#F2F2F0",
    textDim: "#A6A6A2",
    textFaint: "#6F6F6C",
    onText: "#1C1C1C",
    accent: "#FF4A1C",
    video: "#333333",
    audio: "#2A2A2A",
    textClip: "#303030",
    clipStroke: "#444444",
    offline: "#6A2A2A",
    hint: "#585856",
    well: "#383838",
    control: "#4C4C4C",
    button: "#363636",
    buttonHover: "#404040",
    transport: "#2A2A2A",
    outline: "#444444",
    meterLow: "#D9D9D6",
    chip: "#CFCFCB",
    sheet: "#262626",
    sheetField: "#303030",
    sheetFieldHover: "#383838",
    sheetFieldStroke: "#424242",
    sheetLabel: "#AEAEAA",
    selection: "#FFFFFF",
    isLight: false,
  },
  amber: {
    bg: "#100B06",
    panel: "#18120A",
    lane: "#130E08",
    laneAlt: "#100B06",
    raised: "#261C10",
    field: "#22190E",
    inkRgb: "255, 232, 204",
    strokeAlpha: 0.09,
    hoverAlpha: 0.075,
    text: "#F7E7CF",
    textDim: "#B39B7C",
    textFaint: "#76634C",
    onText: "#140E07",
    accent: "#FFA43A",
    video: "#2E2316",
    audio: "#21180D",
    textClip: "#2A1F13",
    clipStroke: "#45341F",
    offline: "#5E2414",
    hint: "#5A4830",
    well: "#352816",
    control: "#523F27",
    button: "#33261A",
    buttonHover: "#403021",
    transport: "#21190F",
    outline: "#3E3022",
    meterLow: "#E6D6BD",
    chip: "#D8C6AA",
    sheet: "#1A140C",
    sheetField: "#261D13",
    sheetFieldHover: "#30251A",
    sheetFieldStroke: "#3A2D1F",
    sheetLabel: "#B8A182",
    selection: "#FFFFFF",
    isLight: false,
  },
  light: {
    bg: "#E3E3E0",
    panel: "#F4F4F2",
    lane: "#EAEAE7",
    laneAlt: "#E3E3E0",
    raised: "#FFFFFF",
    field: "#FFFFFF",
    inkRgb: "0, 0, 0",
    strokeAlpha: 0.11,
    hoverAlpha: 0.055,
    text: "#1C1C1B",
    textDim: "#5F5F5B",
    textFaint: "#98988F",
    onText: "#FFFFFF",
    accent: "#F0451A",
    video: "#6A6A67",
    audio: "#73736F",
    textClip: "#6A6A67",
    clipStroke: "#5A5A57",
    offline: "#9A3A30",
    hint: "#9E9E99",
    well: "#D5D5D1",
    control: "#C6C6C1",
    button: "#E4E4E1",
    buttonHover: "#DADAD6",
    transport: "#E6E6E3",
    outline: "#C4C4BF",
    meterLow: "#8C8C87",
    chip: "#3A3A38",
    sheet: "#F4F4F2",
    sheetField: "#FFFFFF",
    sheetFieldHover: "#F8F8F6",
    sheetFieldStroke: "#D3D3CE",
    sheetLabel: "#5F5F5B",
    selection: "#1C1C1B",
    isLight: true,
  },
};

export const CLIP_FLAT_COLORS = {
  video: "#3A5A80",
  image: "#3A5A80",
  audio: "#2F6A47",
  text: "#664675",
  solid: "#7A6428",
} as const;

export function resolveTheme(theme: AppTheme): ResolvedTheme {
  if (theme !== "auto") return theme;
  const dark =
    typeof window !== "undefined" &&
    window.matchMedia?.("(prefers-color-scheme: dark)").matches;
  return dark ? "dark" : "light";
}

export function applyThemeToDocument(theme: AppTheme): Palette {
  const resolved = resolveTheme(theme);
  const p = PALETTES[resolved];
  const r = document.documentElement.style;
  r.setProperty("--bg", p.bg);
  r.setProperty("--panel", p.panel);
  r.setProperty("--lane", p.lane);
  r.setProperty("--lane-alt", p.laneAlt);
  r.setProperty("--raised", p.raised);
  r.setProperty("--field", p.field);
  r.setProperty("--ink-rgb", p.inkRgb);
  r.setProperty("--stroke", `rgba(${p.inkRgb}, ${p.strokeAlpha})`);
  r.setProperty("--hover", `rgba(${p.inkRgb}, ${p.hoverAlpha})`);
  r.setProperty("--text", p.text);
  r.setProperty("--text-dim", p.textDim);
  r.setProperty("--text-faint", p.textFaint);
  r.setProperty("--on-text", p.onText);
  r.setProperty("--accent", p.accent);
  r.setProperty("--video", p.video);
  r.setProperty("--audio", p.audio);
  r.setProperty("--text-clip", p.textClip);
  r.setProperty("--clip-stroke", p.clipStroke);
  r.setProperty("--offline", p.offline);
  r.setProperty("--hint", p.hint);
  r.setProperty("--well", p.well);
  r.setProperty("--control", p.control);
  r.setProperty("--button", p.button);
  r.setProperty("--button-hover", p.buttonHover);
  r.setProperty("--transport", p.transport);
  r.setProperty("--outline", p.outline);
  r.setProperty("--meter-low", p.meterLow);
  r.setProperty("--chip", p.chip);
  r.setProperty("--sheet", p.sheet);
  r.setProperty("--sheet-field", p.sheetField);
  r.setProperty("--sheet-field-hover", p.sheetFieldHover);
  r.setProperty("--sheet-field-stroke", p.sheetFieldStroke);
  r.setProperty("--sheet-label", p.sheetLabel);
  r.setProperty("--selection", p.selection);
  document.documentElement.dataset.theme = resolved;
  return p;
}

export function formatTime(sec: number, fps: number, style: TimeStyle): string {
  const s = Math.max(0, sec);
  if (style === "simple") {
    const mins = Math.floor(s / 60);
    const rem = s - mins * 60;
    const remStr = rem.toFixed(2).padStart(5, "0");
    return `${mins}:${remStr}`;
  }
  const rate = Math.max(1, Math.round(fps || 30));
  const totalFrames = Math.floor(s * rate + 1e-6);
  const f = totalFrames % rate;
  const totalSec = Math.floor(totalFrames / rate);
  const ss = totalSec % 60;
  const mm = Math.floor(totalSec / 60) % 60;
  const hh = Math.floor(totalSec / 3600);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(hh)}:${pad(mm)}:${pad(ss)}:${pad(f)}`;
}

export function formatShortDuration(sec: number): string {
  const s = Math.max(0, Math.round(sec));
  const m = Math.floor(s / 60);
  const r = s % 60;
  return `${m}:${String(r).padStart(2, "0")}`;
}
