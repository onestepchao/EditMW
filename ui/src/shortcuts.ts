export interface KeyCombo {
  key: string; // lowercase char or named key ("space", "delete", "backspace", "left", "right", "up", "down", "home", "end", "enter", "tab")
  ctrl?: boolean;
  shift?: boolean;
  alt?: boolean;
}

export type ShortcutGroup =
  | "File"
  | "Tabs"
  | "Edit"
  | "Playback"
  | "Tools"
  | "Clip"
  | "Mark"
  | "View";

export type ShortcutAction =
  | "new"
  | "open"
  | "save"
  | "saveAs"
  | "importMedia"
  | "export"
  | "closeTab"
  | "previousTab"
  | "nextTab"
  | "undo"
  | "redo"
  | "playPause"
  | "stepBack"
  | "stepForward"
  | "previousEdit"
  | "nextEdit"
  | "goToStart"
  | "goToEnd"
  | "loop"
  | "fullScreenViewer"
  | "selectTool"
  | "cutTool"
  | "split"
  | "addDissolve"
  | "detachAudio"
  | "duplicate"
  | "freezeFrame"
  | "reverse"
  | "copyProperties"
  | "pasteProperties"
  | "copyGrade"
  | "pasteGrade"
  | "delete"
  | "rippleDelete"
  | "rippleTrimStart"
  | "rippleTrimEnd"
  | "addText"
  | "addMarker"
  | "setIn"
  | "setOut"
  | "clearInOut"
  | "zoomIn"
  | "zoomOut"
  | "zoomToFit"
  | "snapping"
  | "sticky"
  | "skimming"
  | "audioScrubbing"
  | "settings";

export interface ShortcutMeta {
  action: ShortcutAction;
  title: string;
  group: ShortcutGroup;
  defaults: KeyCombo[];
}

export const SHORTCUT_GROUPS: ShortcutGroup[] = [
  "File",
  "Tabs",
  "Edit",
  "Playback",
  "Tools",
  "Clip",
  "Mark",
  "View",
];

export const SHORTCUTS: ShortcutMeta[] = [
  { action: "new", title: "New Project", group: "File", defaults: [{ key: "n", ctrl: true }, { key: "t", ctrl: true }] },
  { action: "open", title: "Open…", group: "File", defaults: [{ key: "o", ctrl: true }] },
  { action: "save", title: "Save", group: "File", defaults: [{ key: "s", ctrl: true }] },
  { action: "saveAs", title: "Save As…", group: "File", defaults: [{ key: "s", ctrl: true, shift: true }] },
  { action: "importMedia", title: "Import Media…", group: "File", defaults: [{ key: "i", ctrl: true }] },
  { action: "export", title: "Export…", group: "File", defaults: [{ key: "e", ctrl: true }] },
  { action: "settings", title: "Settings…", group: "File", defaults: [{ key: ",", ctrl: true }] },

  { action: "closeTab", title: "Close Tab", group: "Tabs", defaults: [{ key: "w", ctrl: true }] },
  { action: "previousTab", title: "Previous Tab", group: "Tabs", defaults: [{ key: "[", ctrl: true, shift: true }] },
  { action: "nextTab", title: "Next Tab", group: "Tabs", defaults: [{ key: "]", ctrl: true, shift: true }] },

  { action: "undo", title: "Undo", group: "Edit", defaults: [{ key: "z", ctrl: true }] },
  { action: "redo", title: "Redo", group: "Edit", defaults: [{ key: "z", ctrl: true, shift: true }, { key: "y", ctrl: true }] },

  { action: "playPause", title: "Play / Pause", group: "Playback", defaults: [{ key: "space" }] },
  { action: "stepBack", title: "Back One Frame", group: "Playback", defaults: [{ key: "left" }] },
  { action: "stepForward", title: "Forward One Frame", group: "Playback", defaults: [{ key: "right" }] },
  { action: "previousEdit", title: "Previous Edit", group: "Playback", defaults: [{ key: "up" }, { key: "left", shift: true }] },
  { action: "nextEdit", title: "Next Edit", group: "Playback", defaults: [{ key: "down" }, { key: "right", shift: true }] },
  { action: "goToStart", title: "Go to Start", group: "Playback", defaults: [{ key: "home" }] },
  { action: "goToEnd", title: "Go to End", group: "Playback", defaults: [{ key: "end" }] },
  { action: "loop", title: "Loop Playback", group: "Playback", defaults: [{ key: "l" }] },
  { action: "fullScreenViewer", title: "Full Screen Viewer", group: "Playback", defaults: [{ key: "f" }] },

  { action: "selectTool", title: "Select Tool", group: "Tools", defaults: [{ key: "v" }, { key: "a" }] },
  { action: "cutTool", title: "Cut Tool", group: "Tools", defaults: [{ key: "c" }] },

  { action: "split", title: "Split at Playhead", group: "Clip", defaults: [{ key: "k", ctrl: true }] },
  { action: "addDissolve", title: "Add Dissolve", group: "Clip", defaults: [{ key: "d", ctrl: true }] },
  { action: "detachAudio", title: "Detach Audio", group: "Clip", defaults: [{ key: "l", ctrl: true, shift: true }] },
  { action: "duplicate", title: "Duplicate", group: "Clip", defaults: [{ key: "d", ctrl: true, shift: true }] },
  { action: "freezeFrame", title: "Freeze Frame", group: "Clip", defaults: [{ key: "f", alt: true }] },
  { action: "reverse", title: "Reverse", group: "Clip", defaults: [{ key: "r", alt: true }] },
  { action: "copyProperties", title: "Copy Properties", group: "Clip", defaults: [{ key: "c", ctrl: true, alt: true }] },
  { action: "pasteProperties", title: "Paste Properties", group: "Clip", defaults: [{ key: "v", ctrl: true, alt: true }] },
  { action: "copyGrade", title: "Copy Grade", group: "Clip", defaults: [{ key: "c", ctrl: true, shift: true }] },
  { action: "pasteGrade", title: "Paste Grade", group: "Clip", defaults: [{ key: "v", ctrl: true, shift: true }] },
  { action: "delete", title: "Delete", group: "Clip", defaults: [{ key: "delete" }, { key: "backspace" }] },
  { action: "rippleDelete", title: "Ripple Delete", group: "Clip", defaults: [{ key: "delete", shift: true }, { key: "backspace", shift: true }] },
  { action: "rippleTrimStart", title: "Ripple Trim Start to Playhead", group: "Clip", defaults: [{ key: "q" }] },
  { action: "rippleTrimEnd", title: "Ripple Trim End to Playhead", group: "Clip", defaults: [{ key: "w" }] },
  { action: "addText", title: "Add Text", group: "Clip", defaults: [{ key: "t", alt: true }] },

  { action: "addMarker", title: "Add Marker", group: "Mark", defaults: [{ key: "m" }] },
  { action: "setIn", title: "Set In", group: "Mark", defaults: [{ key: "i" }] },
  { action: "setOut", title: "Set Out", group: "Mark", defaults: [{ key: "o" }] },
  { action: "clearInOut", title: "Clear In and Out", group: "Mark", defaults: [{ key: "x", shift: true }] },

  { action: "zoomIn", title: "Zoom In", group: "View", defaults: [{ key: "=", ctrl: true }, { key: "=" }, { key: "+", shift: true }] },
  { action: "zoomOut", title: "Zoom Out", group: "View", defaults: [{ key: "-", ctrl: true }, { key: "-" }] },
  { action: "zoomToFit", title: "Zoom to Fit", group: "View", defaults: [{ key: "0", ctrl: true }, { key: "z", shift: true }, { key: "\\" }] },
  { action: "snapping", title: "Snapping", group: "View", defaults: [{ key: "s" }] },
  { action: "sticky", title: "Sticky Edges", group: "View", defaults: [{ key: "r" }] },
  { action: "skimming", title: "Skimming", group: "View", defaults: [{ key: "k" }] },
  { action: "audioScrubbing", title: "Audio Scrubbing", group: "View", defaults: [{ key: "s", shift: true }] },
];

const STORAGE_KEY = "editmw.shortcuts.v1";

export type ShortcutOverrides = Partial<Record<ShortcutAction, KeyCombo[]>>;

export function loadShortcutOverrides(): ShortcutOverrides {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return {};
    return JSON.parse(raw) as ShortcutOverrides;
  } catch {
    return {};
  }
}

export function saveShortcutOverrides(ov: ShortcutOverrides): void {
  try {
    if (Object.keys(ov).length === 0) {
      localStorage.removeItem(STORAGE_KEY);
    } else {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(ov));
    }
  } catch {
    // ignore
  }
}

export function normalizeEventKey(e: KeyboardEvent): KeyCombo | null {
  if (["Control", "Shift", "Alt", "Meta", "Escape"].includes(e.key)) return null;
  let key: string;
  switch (e.key) {
    case " ":
      key = "space";
      break;
    case "Delete":
      key = "delete";
      break;
    case "Backspace":
      key = "backspace";
      break;
    case "ArrowLeft":
      key = "left";
      break;
    case "ArrowRight":
      key = "right";
      break;
    case "ArrowUp":
      key = "up";
      break;
    case "ArrowDown":
      key = "down";
      break;
    case "Home":
      key = "home";
      break;
    case "End":
      key = "end";
      break;
    case "Enter":
      key = "enter";
      break;
    case "Tab":
      key = "tab";
      break;
    default:
      key = e.key.toLowerCase();
      break;
  }
  return {
    key,
    ctrl: e.ctrlKey || e.metaKey || undefined,
    shift: e.shiftKey || undefined,
    alt: e.altKey || undefined,
  };
}

export function combosEqual(a: KeyCombo, b: KeyCombo): boolean {
  return (
    a.key === b.key &&
    Boolean(a.ctrl) === Boolean(b.ctrl) &&
    Boolean(a.shift) === Boolean(b.shift) &&
    Boolean(a.alt) === Boolean(b.alt)
  );
}

export function formatCombo(c: KeyCombo): string {
  const parts: string[] = [];
  if (c.ctrl) parts.push("Ctrl");
  if (c.alt) parts.push("Alt");
  if (c.shift) parts.push("Shift");
  const keyNames: Record<string, string> = {
    space: "Space",
    delete: "Del",
    backspace: "Bksp",
    left: "←",
    right: "→",
    up: "↑",
    down: "↓",
    home: "Home",
    end: "End",
    enter: "Enter",
    tab: "Tab",
  };
  parts.push(keyNames[c.key] ?? c.key.toUpperCase());
  return parts.join("+");
}

export function getCombosFor(action: ShortcutAction, overrides: ShortcutOverrides): KeyCombo[] {
  if (overrides[action] !== undefined) return overrides[action]!;
  return SHORTCUTS.find((s) => s.action === action)?.defaults ?? [];
}

export function matchShortcut(
  combo: KeyCombo,
  overrides: ShortcutOverrides,
): ShortcutAction | null {
  for (const meta of SHORTCUTS) {
    const list = overrides[meta.action] ?? meta.defaults;
    if (list.some((c) => combosEqual(c, combo))) {
      return meta.action;
    }
  }
  return null;
}
