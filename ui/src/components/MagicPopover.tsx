import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import type {
  AgentStatusItem,
  CodexModelOption,
  MagicStatus,
  MagicTab,
} from "../types";
import { SparklesIcon } from "./Icons";

type MagicPopoverProps = {
  magicStatus: MagicStatus;
  onMagicStatusChange: (st: MagicStatus) => void;
  onUndo: () => void;
  onOpenAgentSettings: () => void;
  onClose: () => void;
  onToast: (msg: string) => void;
};

const QUICK_PROMPTS = [
  "Auto-cut best moments",
  "Warm film look",
  "Vertical 9:16",
  "Fast 10s edit",
  "Mono black & white",
];

const GEMINI_MODELS = [
  { id: "gemini-3-pro", name: "Gemini 3 Pro", efforts: ["low", "medium", "high"] },
  { id: "gemini-3-flash", name: "Gemini 3 Flash", efforts: ["low", "medium", "high"] },
];

const CLAUDE_MODELS = [
  { id: "claude-opus-5-6", name: "Claude Opus 5.6", efforts: ["low", "medium", "high", "xhigh", "max"] },
  { id: "claude-opus-5-5", name: "Claude Opus 5.5", efforts: ["low", "medium", "high", "xhigh", "max"] },
  { id: "claude-sonnet-5-5", name: "Claude Sonnet 5.5", efforts: ["low", "medium", "high", "xhigh", "max"] },
  { id: "claude-haiku-5-5", name: "Claude Haiku 5.5", efforts: ["low", "medium", "high", "xhigh", "max"] },
];

const ALL_TABS: { id: MagicTab; label: string; color: string }[] = [
  { id: "codex", label: "Codex", color: "#10A37F" },
  { id: "gemini", label: "Gemini", color: "#4285F4" },
  { id: "claude", label: "Claude", color: "#D97757" },
  { id: "local", label: "Local", color: "#8B5CF6" },
];

export function loadShownMagicTabs(): MagicTab[] {
  try {
    const raw = localStorage.getItem("editmw.magicShown");
    if (raw) {
      const parsed = JSON.parse(raw) as MagicTab[];
      const valid = ALL_TABS.map((t) => t.id).filter((id) => parsed.includes(id));
      if (valid.length > 0) return valid;
    }
  } catch {
    // ignore
  }
  return ["codex", "gemini", "local"];
}

export function MagicPopover({
  magicStatus,
  onMagicStatusChange,
  onUndo,
  onOpenAgentSettings,
  onClose,
  onToast,
}: MagicPopoverProps) {
  const shownTabs = useMemo(() => loadShownMagicTabs(), []);
  const [tab, setTab] = useState<MagicTab>(() => {
    try {
      const saved = localStorage.getItem("editmw.magicTab") as MagicTab | null;
      if (saved && shownTabs.includes(saved)) return saved;
    } catch {
      // ignore
    }
    return shownTabs[0] ?? "codex";
  });
  const [prompt, setPrompt] = useState("");
  const [codexModels, setCodexModels] = useState<CodexModelOption[]>([]);
  const [selectedModel, setSelectedModel] = useState<Record<MagicTab, string>>({
    codex: "",
    gemini: GEMINI_MODELS[0].id,
    claude: CLAUDE_MODELS[0].id,
    local: "",
  });
  const [selectedEffort, setSelectedEffort] = useState("medium");
  const [agents, setAgents] = useState<AgentStatusItem[]>([]);
  const [connecting, setConnecting] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    try {
      localStorage.setItem("editmw.magicTab", tab);
    } catch {
      // ignore
    }
  }, [tab]);

  useEffect(() => {
    let alive = true;
    api
      .getCodexModels()
      .then((list) => {
        if (!alive || list.length === 0) return;
        setCodexModels(list);
        setSelectedModel((prev) => ({ ...prev, codex: prev.codex || list[0].id }));
        setSelectedEffort((prev) => prev || list[0].defaultEffort || "medium");
      })
      .catch(() => {});
    api
      .agentConnectStatus()
      .then((list) => {
        if (alive) setAgents(list);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);

  const codexAgent = agents.find((a) => a.app === "codex");
  const agyAgent = agents.find((a) => a.app === "antigravity");
  const claudeAgent = agents.find((a) => a.app === "claudeCode");

  const modelsFor = (t: MagicTab): { id: string; name: string; efforts: string[] }[] => {
    if (t === "codex") return codexModels;
    if (t === "gemini") return GEMINI_MODELS;
    if (t === "claude") return CLAUDE_MODELS;
    return [];
  };

  const activeModels = modelsFor(tab);
  const activeModelId = selectedModel[tab] || activeModels[0]?.id || "";
  const activeModelObj = activeModels.find((m) => m.id === activeModelId) ?? activeModels[0];
  const activeMeta = ALL_TABS.find((t) => t.id === tab) ?? ALL_TABS[0];

  const handleRun = async () => {
    try {
      const st = await api.magicStart(
        tab,
        prompt,
        tab === "local" ? null : activeModelId || null,
        tab === "local" ? null : selectedEffort || null,
      );
      onMagicStatusChange(st);
      setPrompt("");
    } catch (err) {
      onToast(String(err));
    }
  };

  const handleStop = async () => {
    const st = await api.magicStop();
    onMagicStatusChange(st);
  };

  const handleConnect = async (which: "codex" | "antigravity") => {
    setConnecting(true);
    try {
      const next = await api.agentConnect(which);
      setAgents(next);
      onToast(
        which === "codex"
          ? "Connected EditMW to Codex CLI (~/.codex/config.toml)"
          : "Connected EditMW to Antigravity (mcp_config.json)",
      );
    } catch (err) {
      onToast(`Connect failed: ${String(err)}`);
    } finally {
      setConnecting(false);
    }
  };

  const insertToken = (tok: string) => {
    setPrompt((p) => (p.trim() ? `${p.trim()} ${tok} ` : `${tok} `));
  };

  const chipLabel =
    tab === "local"
      ? "Local"
      : activeModelObj?.name
        ? `${activeMeta.label} · ${activeModelObj.name.replace(" (Codex default)", "")}`
        : activeMeta.label;

  return (
    <div
      ref={rootRef}
      style={{
        position: "fixed",
        top: 46,
        right: 112,
        width: 404,
        background: "var(--panel)",
        border: "1px solid var(--stroke)",
        borderRadius: 12,
        boxShadow: "0 16px 40px rgba(0,0,0,0.48)",
        zIndex: 80,
        padding: 14,
        display: "flex",
        flexDirection: "column",
        gap: 10,
      }}
      onMouseDown={(e) => e.stopPropagation()}
    >
      {/* Prompt Input (top, matching upstream 21cafdf single-chip Magic popover) */}
      <div style={{ display: "flex", alignItems: "flex-start", gap: 6 }}>
        <textarea
          value={prompt}
          disabled={magicStatus.running}
          onChange={(e) => setPrompt(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              if (!magicStatus.running) handleRun();
            }
          }}
          placeholder={
            tab === "local"
              ? "Describe your edit (offline: e.g. 10s fast Warm film vertical)…"
              : `Ask ${activeMeta.label} to cut, trim, grade, add captions or polish…`
          }
          rows={3}
          style={{
            flex: 1,
            resize: "none",
            background: "var(--bg)",
            color: "var(--text)",
            border: "1px solid var(--stroke)",
            borderRadius: 8,
            padding: "9px 12px",
            fontSize: 12.5,
            lineHeight: 1.45,
            outline: "none",
            fontFamily: "inherit",
          }}
        />
        <button className="icon-btn sm" onClick={onClose} title="Close">
          ✕
        </button>
      </div>

      {/* Inline status banner when selected AI isn't connected yet */}
      {tab === "codex" && codexAgent?.state !== "connected" && (
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 8,
            padding: "6px 9px",
            borderRadius: 8,
            background: "var(--bg)",
            border: "1px solid var(--stroke)",
            fontSize: 11,
          }}
        >
          <span style={{ color: "var(--text-dim)" }}>
            <span style={{ color: "#10A37F", fontWeight: 600 }}>●</span>{" "}
            {codexAgent?.state === "ready"
              ? "Codex CLI detected — connect MCP to start"
              : "Codex CLI not detected on PATH"}
          </span>
          <button
            className="pill-btn"
            style={{ height: 22, padding: "0 8px", fontSize: 10.5 }}
            disabled={connecting}
            onClick={() => handleConnect("codex")}
          >
            {connecting ? "Connecting…" : "Connect"}
          </button>
        </div>
      )}

      {tab === "gemini" && agyAgent?.state !== "connected" && (
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 8,
            padding: "6px 9px",
            borderRadius: 8,
            background: "var(--bg)",
            border: "1px solid var(--stroke)",
            fontSize: 11,
          }}
        >
          <span style={{ color: "var(--text-dim)" }}>
            <span style={{ color: "#4285F4", fontWeight: 600 }}>●</span>{" "}
            {agyAgent?.state === "ready"
              ? "Antigravity detected — connect MCP to use Gemini"
              : "Install Antigravity (`agy`) or connect in Settings › Magic"}
          </span>
          <button
            className="pill-btn"
            style={{ height: 22, padding: "0 8px", fontSize: 10.5 }}
            disabled={connecting}
            onClick={() => handleConnect("antigravity")}
          >
            {connecting ? "Connecting…" : "Connect"}
          </button>
        </div>
      )}

      {tab === "claude" && claudeAgent?.state !== "connected" && (
        <div
          style={{
            padding: "6px 9px",
            borderRadius: 8,
            background: "var(--bg)",
            border: "1px solid var(--stroke)",
            fontSize: 11,
            color: "var(--text-dim)",
          }}
        >
          Optional: connect Claude Code CLI in Settings › Magic.
        </div>
      )}

      {/* @ Mention chips & Quick presets */}
      <div style={{ display: "flex", flexWrap: "wrap", gap: 5 }}>
        {["@playhead", "@selected", "@in-out"].map((tok) => (
          <button
            key={tok}
            className="text-action-btn"
            style={{
              height: 20,
              padding: "0 6px",
              fontSize: 10.5,
              fontFamily: "var(--font-mono)",
              background: "rgba(var(--ink-rgb), 0.06)",
              borderRadius: 5,
            }}
            onClick={() => insertToken(tok)}
          >
            {tok}
          </button>
        ))}
        {QUICK_PROMPTS.slice(0, 3).map((q) => (
          <button
            key={q}
            className="text-action-btn"
            style={{
              height: 20,
              padding: "0 6px",
              fontSize: 10.5,
              background: "rgba(var(--ink-rgb), 0.04)",
              borderRadius: 5,
            }}
            onClick={() => setPrompt(q)}
          >
            {q}
          </button>
        ))}
      </div>

      {/* Bottom row: Single AI + Model chip (21cafdf) + Effort + Run */}
      <div style={{ display: "flex", alignItems: "center", gap: 6, position: "relative" }}>
        <div style={{ position: "relative", flex: 1, minWidth: 0 }}>
          <button
            className="pill-btn"
            disabled={magicStatus.running}
            onClick={() => setPickerOpen((v) => !v)}
            style={{
              width: "100%",
              height: 28,
              justifyContent: "space-between",
              padding: "0 9px",
              fontSize: 11.5,
            }}
            title="Choose AI provider & model"
          >
            <span
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: 6,
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }}
            >
              <span
                style={{
                  width: 7,
                  height: 7,
                  borderRadius: 99,
                  background: activeMeta.color,
                  flexShrink: 0,
                }}
              />
              <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{chipLabel}</span>
            </span>
            <span style={{ fontSize: 9, color: "var(--text-faint)", marginLeft: 4 }}>▾</span>
          </button>

          {pickerOpen && (
            <div
              className="ctx-menu"
              style={{
                position: "absolute",
                left: 0,
                bottom: 32,
                width: 260,
                maxHeight: 320,
                overflowY: "auto",
                zIndex: 95,
              }}
            >
              {shownTabs.map((tid) => {
                const meta = ALL_TABS.find((t) => t.id === tid)!;
                const list = modelsFor(tid);
                return (
                  <div key={tid}>
                    <button
                      className="ctx-item"
                      onClick={() => {
                        setTab(tid);
                        if (list.length === 0) setPickerOpen(false);
                      }}
                      style={{ fontWeight: tab === tid ? 650 : 500 }}
                    >
                      <span style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                        <span
                          style={{
                            width: 7,
                            height: 7,
                            borderRadius: 99,
                            background: meta.color,
                          }}
                        />
                        {meta.label}
                      </span>
                      {tab === tid && <span style={{ color: "var(--accent)" }}>✓</span>}
                    </button>
                    {list.length > 0 && (
                      <div style={{ paddingLeft: 14 }}>
                        {list.slice(0, 6).map((m) => (
                          <button
                            key={m.id}
                            className="ctx-item"
                            style={{ fontSize: 11, color: "var(--text-dim)" }}
                            onClick={() => {
                              setTab(tid);
                              setSelectedModel((prev) => ({ ...prev, [tid]: m.id }));
                              setPickerOpen(false);
                            }}
                          >
                            <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                              {m.name.replace(" (Codex default)", "")}
                            </span>
                            {tab === tid && activeModelId === m.id && (
                              <span style={{ color: "var(--accent)" }}>✓</span>
                            )}
                          </button>
                        ))}
                      </div>
                    )}
                  </div>
                );
              })}
              <div className="ctx-sep" />
              <button
                className="ctx-item"
                onClick={() => {
                  setPickerOpen(false);
                  onClose();
                  onOpenAgentSettings();
                }}
              >
                <span>Add Model / Configure Agents…</span>
              </button>
            </div>
          )}
        </div>

        {tab !== "local" && activeModelObj && activeModelObj.efforts.length > 0 && (
          <select
            className="field-select"
            style={{ width: 76, height: 28, fontSize: 11 }}
            value={selectedEffort}
            disabled={magicStatus.running}
            onChange={(e) => setSelectedEffort(e.target.value)}
            title="Reasoning effort"
          >
            {activeModelObj.efforts.map((ef) => (
              <option key={ef} value={ef}>
                {ef}
              </option>
            ))}
          </select>
        )}

        {magicStatus.running ? (
          <button className="pill-btn" style={{ height: 28 }} onClick={handleStop}>
            Stop
          </button>
        ) : (
          <button className="pill-btn prominent" style={{ height: 28 }} onClick={handleRun}>
            <SparklesIcon size={12} />
            <span>{prompt.trim() ? "Edit" : "Auto-Cut"}</span>
          </button>
        )}
      </div>

      {/* Live running progress */}
      {magicStatus.running && (
        <div
          style={{
            padding: "8px 10px",
            borderRadius: 8,
            background: "rgba(16, 163, 127, 0.12)",
            border: "1px solid rgba(16, 163, 127, 0.3)",
            fontSize: 11.5,
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
          }}
        >
          <span>{magicStatus.status || "Working…"}</span>
          <span style={{ color: "var(--text-dim)", fontVariantNumeric: "tabular-nums" }}>
            {magicStatus.toolCalls > 0 ? `${magicStatus.toolCalls} calls · ` : ""}
            {magicStatus.elapsedSec.toFixed(0)}s
          </span>
        </div>
      )}

      {/* Completion Note */}
      {!magicStatus.running && magicStatus.note && (
        <div
          style={{
            padding: "9px 10px",
            borderRadius: 8,
            background: "var(--bg)",
            border: "1px solid var(--stroke)",
            display: "flex",
            flexDirection: "column",
            gap: 6,
          }}
        >
          <div style={{ fontSize: 12, color: "var(--text)", lineHeight: 1.45 }}>
            {magicStatus.note.text}
          </div>
          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              fontSize: 10.5,
              color: "var(--text-faint)",
            }}
          >
            <span>{magicStatus.note.detail}</span>
            <div style={{ display: "flex", gap: 6 }}>
              {magicStatus.note.changed && (
                <button
                  className="text-action-btn"
                  style={{ fontSize: 10.5, color: "var(--accent)" }}
                  onClick={() => {
                    onUndo();
                    api.magicClearNote().then(onMagicStatusChange).catch(() => {});
                  }}
                >
                  Undo
                </button>
              )}
              <button
                className="text-action-btn"
                style={{ fontSize: 10.5 }}
                onClick={() => api.magicClearNote().then(onMagicStatusChange).catch(() => {})}
              >
                Dismiss
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Error Banner */}
      {!magicStatus.running && magicStatus.error && (
        <div
          style={{
            padding: "8px 10px",
            borderRadius: 8,
            background: "rgba(240, 80, 60, 0.12)",
            border: "1px solid rgba(240, 80, 60, 0.35)",
            color: "#F07060",
            fontSize: 11.5,
            lineHeight: 1.4,
            wordBreak: "break-word",
          }}
        >
          {magicStatus.error}
        </div>
      )}
    </div>
  );
}
