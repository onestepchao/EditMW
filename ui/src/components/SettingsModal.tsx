import { useEffect, useState } from "react";
import { api } from "../api";
import {
  formatCombo,
  getCombosFor,
  normalizeEventKey,
  SHORTCUT_GROUPS,
  SHORTCUTS,
  type ShortcutAction,
  type ShortcutOverrides,
} from "../shortcuts";
import {
  PALETTES,
  type AppTheme,
  type MediaLayout,
  type TimeStyle,
} from "../theme";
import type {
  AgentApp,
  AgentStatusItem,
  AppInfo,
  LicenseBundle,
  MagicTab,
  McpServerStatus,
  UpdateCheckResult,
} from "../types";
import { loadShownMagicTabs } from "./MagicPopover";
import { SettingsIcon, SparklesIcon } from "./Icons";

type SettingsTab = "general" | "shortcuts" | "magic" | "about";

type SettingsModalProps = {
  initialTab?: SettingsTab;
  theme: AppTheme;
  onSetTheme: (t: AppTheme) => void;
  mediaLayout: MediaLayout;
  onSetMediaLayout: (l: MediaLayout) => void;
  timeStyle: TimeStyle;
  onSetTimeStyle: (s: TimeStyle) => void;
  autosave: boolean;
  onSetAutosave: (v: boolean) => void;
  fcpxmlEnabled: boolean;
  onSetFcpxmlEnabled: (v: boolean) => void;
  magicEnabled: boolean;
  onSetMagicEnabled: (v: boolean) => void;
  shortcutOverrides: ShortcutOverrides;
  onUpdateShortcuts: (ov: ShortcutOverrides) => void;
  appInfo: AppInfo | null;
  onClose: () => void;
};

const THEME_OPTIONS: { id: AppTheme; label: string }[] = [
  { id: "auto", label: "Auto" },
  { id: "dark", label: "Dark" },
  { id: "grey", label: "Grey" },
  { id: "amber", label: "Amber" },
  { id: "light", label: "Light" },
];

export function SettingsModal({
  initialTab = "general",
  theme,
  onSetTheme,
  mediaLayout,
  onSetMediaLayout,
  timeStyle,
  onSetTimeStyle,
  autosave,
  onSetAutosave,
  fcpxmlEnabled,
  onSetFcpxmlEnabled,
  magicEnabled,
  onSetMagicEnabled,
  shortcutOverrides,
  onUpdateShortcuts,
  appInfo,
  onClose,
}: SettingsModalProps) {
  const [tab, setTab] = useState<SettingsTab>(initialTab);
  const [shortcutSearch, setShortcutSearch] = useState("");
  const [recording, setRecording] = useState<ShortcutAction | null>(null);
  const [mcpStatus, setMcpStatus] = useState<McpServerStatus | null>(null);
  const [agents, setAgents] = useState<AgentStatusItem[]>([]);
  const [shownMagic, setShownMagic] = useState<MagicTab[]>(() => loadShownMagicTabs());
  const [busyAgent, setBusyAgent] = useState<AgentApp | null>(null);
  const [agentError, setAgentError] = useState<string | null>(null);
  const [licenses, setLicenses] = useState<LicenseBundle | null>(null);
  const [licenseView, setLicenseView] = useState<"mit" | "thirdParty" | "ffmpegLgpl">("thirdParty");
  const [autoUpdate, setAutoUpdate] = useState<boolean>(() => {
    try {
      return localStorage.getItem("editmw.autoUpdate") !== "0";
    } catch {
      return true;
    }
  });
  const [updateChecking, setUpdateChecking] = useState(false);
  const [updateResult, setUpdateResult] = useState<UpdateCheckResult | null>(null);
  const [updateDownloading, setUpdateDownloading] = useState(false);
  const [updateDownloadMsg, setUpdateDownloadMsg] = useState<string | null>(null);

  useEffect(() => {
    if (tab !== "magic") return;
    let alive = true;
    api.mcpStatus().then((st) => alive && setMcpStatus(st)).catch(() => {});
    api.agentConnectStatus().then((list) => alive && setAgents(list)).catch(() => {});
    return () => {
      alive = false;
    };
  }, [tab]);

  useEffect(() => {
    if (tab !== "about" || licenses) return;
    let alive = true;
    api.getLicenses().then((bundle) => alive && setLicenses(bundle)).catch(() => {});
    return () => {
      alive = false;
    };
  }, [tab, licenses]);

  useEffect(() => {
    if (!recording) return;
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setRecording(null);
        return;
      }
      const combo = normalizeEventKey(e);
      if (!combo) return;
      onUpdateShortcuts({ ...shortcutOverrides, [recording]: [combo] });
      setRecording(null);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [recording, shortcutOverrides, onUpdateShortcuts]);

  return (
    <div className="modal-backdrop" onMouseDown={onClose}>
      <div
        className="modal-card"
        style={{ width: 620, height: 620, background: "var(--panel)" }}
        onMouseDown={(e) => e.stopPropagation()}
      >
        {/* Tab Bar */}
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            gap: 4,
            padding: "8px 14px",
            borderBottom: "1px solid var(--stroke)",
            flexShrink: 0,
            position: "relative",
          }}
        >
          {(
            [
              ["general", "General"],
              ["shortcuts", "Shortcuts"],
              ["magic", "Magic"],
              ["about", "About"],
            ] as [SettingsTab, string][]
          ).map(([id, label]) => (
            <button
              key={id}
              onClick={() => setTab(id)}
              style={{
                padding: "6px 14px",
                borderRadius: 8,
                border: "none",
                background:
                  tab === id ? "rgba(var(--ink-rgb), 0.11)" : "transparent",
                color: tab === id ? "var(--text)" : "var(--text-dim)",
                fontSize: 12.5,
                fontWeight: 550,
                cursor: "pointer",
                display: "inline-flex",
                alignItems: "center",
                gap: 6,
              }}
            >
              {id === "general" && <SettingsIcon size={13} />}
              {id === "magic" && <SparklesIcon size={13} />}
              <span>{label}</span>
            </button>
          ))}
          <button
            className="icon-btn sm"
            style={{ position: "absolute", right: 12 }}
            onClick={onClose}
            title="Close Settings (Esc)"
          >
            ✕
          </button>
        </div>

        {/* Tab Body */}
        <div style={{ flex: 1, overflowY: "auto", padding: "18px 24px" }}>
          {tab === "general" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 18 }}>
              <div style={{ fontSize: 19, fontWeight: 600 }}>General</div>

              {/* Theme Cards (exact 5-theme visual picker from SettingsView.swift) */}
              <div>
                <div className="section-caps" style={{ marginBottom: 8 }}>
                  THEME
                </div>
                <div style={{ display: "grid", gridTemplateColumns: "repeat(5, 1fr)", gap: 10 }}>
                  {THEME_OPTIONS.map((opt) => {
                    const p = opt.id === "auto" ? PALETTES.dark : PALETTES[opt.id];
                    const active = theme === opt.id;
                    return (
                      <button
                        key={opt.id}
                        onClick={() => onSetTheme(opt.id)}
                        style={{
                          border: "none",
                          background: "transparent",
                          cursor: "pointer",
                          display: "flex",
                          flexDirection: "column",
                          alignItems: "center",
                          gap: 6,
                        }}
                      >
                        <div
                          style={{
                            width: "100%",
                            height: 58,
                            borderRadius: 8,
                            overflow: "hidden",
                            background: p.bg,
                            border: active
                              ? "2px solid var(--accent)"
                              : "1px solid var(--stroke)",
                            display: "grid",
                            gridTemplateRows: "12px 1fr 16px",
                            position: "relative",
                          }}
                        >
                          {opt.id === "auto" ? (
                            <div
                              style={{
                                position: "absolute",
                                inset: 0,
                                background:
                                  "linear-gradient(135deg, #0A0A0A 50%, #F4F4F2 50%)",
                              }}
                            />
                          ) : (
                            <>
                              <div style={{ background: p.panel }} />
                              <div style={{ display: "grid", gridTemplateColumns: "1fr 2fr 1fr", gap: 1 }}>
                                <div style={{ background: p.panel }} />
                                <div style={{ background: "#000" }} />
                                <div style={{ background: p.panel }} />
                              </div>
                              <div style={{ background: p.lane, padding: 3, display: "flex", gap: 3 }}>
                                <div style={{ flex: 2, borderRadius: 2, background: p.video }} />
                                <div style={{ width: 2, background: p.accent }} />
                                <div style={{ flex: 1, borderRadius: 2, background: p.audio }} />
                              </div>
                            </>
                          )}
                        </div>
                        <span
                          style={{
                            fontSize: 11.5,
                            fontWeight: active ? 600 : 450,
                            color: active ? "var(--text)" : "var(--text-dim)",
                          }}
                        >
                          {opt.label}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </div>

              {/* View Options */}
              <SettingsCard title="VIEW">
                <SettingRow label="Media layout">
                  <Segmented
                    value={mediaLayout}
                    options={[
                      ["thumbnails", "Thumbnails"],
                      ["list", "List"],
                    ]}
                    onChange={(v) => onSetMediaLayout(v as MediaLayout)}
                  />
                </SettingRow>
                <div className="ctx-sep" style={{ margin: 0 }} />
                <SettingRow label="Show time as">
                  <Segmented
                    value={timeStyle}
                    options={[
                      ["timecode", "00:00:05:15"],
                      ["simple", "0:05.50"],
                    ]}
                    mono
                    onChange={(v) => onSetTimeStyle(v as TimeStyle)}
                  />
                </SettingRow>
              </SettingsCard>

              <SettingsCard title="SAVING & EXPORT">
                <SettingRow
                  label="Auto-save recovery"
                  detail="Snapshots unsaved changes to %APPDATA%\\EditMW\\Recovery."
                >
                  <input
                    type="checkbox"
                    checked={autosave}
                    onChange={(e) => onSetAutosave(e.target.checked)}
                  />
                </SettingRow>
                <div className="ctx-sep" style={{ margin: 0 }} />
                <SettingRow
                  label="FCPXML timeline export"
                  detail="Adds FCPXML (.fcpxml) to the Export format list."
                >
                  <input
                    type="checkbox"
                    checked={fcpxmlEnabled}
                    onChange={(e) => onSetFcpxmlEnabled(e.target.checked)}
                  />
                </SettingRow>
              </SettingsCard>
            </div>
          )}

          {tab === "shortcuts" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
                <span style={{ fontSize: 19, fontWeight: 600 }}>Shortcuts</span>
                <div style={{ flex: 1 }} />
                <input
                  className="field-input"
                  style={{ width: 180 }}
                  placeholder="Filter shortcuts…"
                  value={shortcutSearch}
                  onChange={(e) => setShortcutSearch(e.target.value)}
                />
                <button
                  className="pill-btn"
                  onClick={() => onUpdateShortcuts({})}
                  disabled={Object.keys(shortcutOverrides).length === 0}
                >
                  Reset All
                </button>
              </div>

              {SHORTCUT_GROUPS.map((group) => {
                const items = SHORTCUTS.filter(
                  (s) =>
                    s.group === group &&
                    (!shortcutSearch.trim() ||
                      s.title.toLowerCase().includes(shortcutSearch.trim().toLowerCase())),
                );
                if (items.length === 0) return null;
                return (
                  <SettingsCard key={group} title={group.toUpperCase()}>
                    {items.map((item) => {
                      const combos = getCombosFor(item.action, shortcutOverrides);
                      const isRec = recording === item.action;
                      const isCustom = shortcutOverrides[item.action] !== undefined;
                      return (
                        <div
                          key={item.action}
                          style={{
                            display: "flex",
                            alignItems: "center",
                            justifyContent: "space-between",
                            padding: "6px 12px",
                            borderBottom: "1px solid var(--stroke)",
                          }}
                        >
                          <span style={{ fontSize: 12 }}>{item.title}</span>
                          <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                            <button
                              className="pill-btn"
                              style={{
                                height: 24,
                                fontFamily: "var(--font-mono)",
                                fontSize: 11,
                                borderColor: isRec ? "var(--accent)" : undefined,
                                color: isRec ? "var(--accent)" : undefined,
                              }}
                              onClick={() => setRecording(isRec ? null : item.action)}
                            >
                              {isRec
                                ? "Press keys… (Esc)"
                                : combos.length > 0
                                  ? combos.map(formatCombo).join(" / ")
                                  : "Unbound"}
                            </button>
                            {isCustom && (
                              <button
                                className="text-action-btn"
                                style={{ fontSize: 10.5 }}
                                onClick={() => {
                                  const next = { ...shortcutOverrides };
                                  delete next[item.action];
                                  onUpdateShortcuts(next);
                                }}
                              >
                                Reset
                              </button>
                            )}
                          </div>
                        </div>
                      );
                    })}
                  </SettingsCard>
                );
              })}
            </div>
          )}

          {tab === "magic" && (
            <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
              <div style={{ fontSize: 19, fontWeight: 600 }}>Magic & AI Agents</div>
              <SettingsCard title="MAGIC & LOCAL MCP SERVER">
                <SettingRow
                  label="Show Magic button in toolbar"
                  detail="Uses local Codex CLI via MCP or EditMW offline Local Magic planner."
                >
                  <input
                    type="checkbox"
                    checked={magicEnabled}
                    onChange={(e) => onSetMagicEnabled(e.target.checked)}
                  />
                </SettingRow>
                <div className="ctx-sep" style={{ margin: 0 }} />
                <SettingRow
                  label="Allow external AI agents (MCP)"
                  detail={
                    mcpStatus?.endpoint
                      ? `Listening locally on ${mcpStatus.endpoint} (loopback only)`
                      : "Starts loopback HTTP MCP server on 127.0.0.1:47920/mcp"
                  }
                >
                  <input
                    type="checkbox"
                    checked={mcpStatus?.enabled ?? true}
                    onChange={(e) => {
                      api
                        .mcpSetEnabled(e.target.checked)
                        .then(setMcpStatus)
                        .catch((err) => setAgentError(String(err)));
                    }}
                  />
                </SettingRow>
                {mcpStatus && mcpStatus.clients.length > 0 && (
                  <>
                    <div className="ctx-sep" style={{ margin: 0 }} />
                    <div style={{ padding: "8px 14px", fontSize: 11.5, color: "var(--text-dim)" }}>
                      Active clients:{" "}
                      {mcpStatus.clients.map((c) => (
                        <span
                          key={c.id}
                          style={{
                            display: "inline-block",
                            padding: "1px 7px",
                            borderRadius: 99,
                            background: "rgba(16,163,127,0.18)",
                            color: "#4ADE80",
                            marginRight: 6,
                            fontSize: 11,
                          }}
                        >
                          {c.name}
                        </span>
                      ))}
                    </div>
                  </>
                )}
              </SettingsCard>

              <SettingsCard title="AI APPS & IN MAGIC (ONE-CLICK CONNECT)">
                {agents.map((item, idx) => {
                  const isConnected = item.state === "connected";
                  const isMissing = item.state === "missing";
                  const isBusy = busyAgent === item.app;
                  const magicTabForApp: MagicTab | null =
                    item.app === "codex"
                      ? "codex"
                      : item.app === "antigravity"
                        ? "gemini"
                        : item.app === "claudeCode"
                          ? "claude"
                          : null;
                  const inMagic = magicTabForApp ? shownMagic.includes(magicTabForApp) : false;
                  const toggleInMagic = (t: MagicTab, checked: boolean) => {
                    const next = checked
                      ? Array.from(new Set([...shownMagic, t]))
                      : shownMagic.filter((x) => x !== t);
                    if (next.length === 0) return;
                    setShownMagic(next);
                    try {
                      localStorage.setItem("editmw.magicShown", JSON.stringify(next));
                    } catch {
                      // ignore
                    }
                  };
                  return (
                    <div key={item.app}>
                      {idx > 0 && <div className="ctx-sep" style={{ margin: 0 }} />}
                      <SettingRow label={item.title} detail={item.detail}>
                        <div style={{ display: "flex", alignItems: "center", gap: 8, flexShrink: 0 }}>
                          <span
                            style={{
                              display: "inline-flex",
                              alignItems: "center",
                              gap: 4,
                              fontSize: 11,
                              color: isConnected
                                ? "#4ADE80"
                                : isMissing
                                  ? "var(--text-faint)"
                                  : "var(--text-dim)",
                            }}
                          >
                            <span>●</span>
                            {isConnected ? "Connected" : isMissing ? "Not installed" : "Ready"}
                          </span>
                          <button
                            className={`pill-btn ${!isConnected && (item.app === "codex" || item.app === "antigravity") ? "prominent" : ""}`}
                            style={{ height: 24, fontSize: 11 }}
                            disabled={
                              isBusy ||
                              (isMissing &&
                                !isConnected &&
                                item.app !== "codex" &&
                                item.app !== "antigravity")
                            }
                            onClick={async () => {
                              setBusyAgent(item.app);
                              setAgentError(null);
                              try {
                                const next = isConnected
                                  ? await api.agentDisconnect(item.app)
                                  : await api.agentConnect(item.app);
                                setAgents(next);
                              } catch (err) {
                                setAgentError(String(err));
                              } finally {
                                setBusyAgent(null);
                              }
                            }}
                          >
                            {isBusy ? "…" : isConnected ? "Disconnect" : "Connect"}
                          </button>
                          {magicTabForApp && (
                            <label
                              style={{
                                display: "inline-flex",
                                alignItems: "center",
                                gap: 4,
                                fontSize: 10.5,
                                color: "var(--text-dim)",
                                cursor: "pointer",
                              }}
                              title="Show in Magic picker"
                            >
                              <input
                                type="checkbox"
                                checked={inMagic}
                                onChange={(e) => toggleInMagic(magicTabForApp, e.target.checked)}
                              />
                              In Magic
                            </label>
                          )}
                        </div>
                      </SettingRow>
                    </div>
                  );
                })}
                <div className="ctx-sep" style={{ margin: 0 }} />
                <SettingRow
                  label="Local (Offline Rule Planner)"
                  detail="Built-in beat auto-cut & bilingual prompt editor; works without internet."
                >
                  <label
                    style={{
                      display: "inline-flex",
                      alignItems: "center",
                      gap: 4,
                      fontSize: 10.5,
                      color: "var(--text-dim)",
                      cursor: "pointer",
                    }}
                  >
                    <input
                      type="checkbox"
                      checked={shownMagic.includes("local")}
                      onChange={(e) => {
                        const next: MagicTab[] = e.target.checked
                          ? Array.from(new Set<MagicTab>([...shownMagic, "local"]))
                          : shownMagic.filter((x) => x !== "local");
                        if (next.length === 0) return;
                        setShownMagic(next);
                        try {
                          localStorage.setItem("editmw.magicShown", JSON.stringify(next));
                        } catch {
                          // ignore
                        }
                      }}
                    />
                    In Magic
                  </label>
                </SettingRow>
              </SettingsCard>

              {agentError && (
                <div style={{ fontSize: 11.5, color: "#F0503C", wordBreak: "break-word" }}>
                  {agentError}
                </div>
              )}

              <SettingsCard title="MCP CONNECTION DETAILS">
                <div style={{ padding: "10px 14px", fontSize: 11.5, color: "var(--text-dim)", lineHeight: 1.7 }}>
                  <div>
                    Streamable HTTP:{" "}
                    <code style={{ fontFamily: "var(--font-mono)", color: "var(--text)" }}>
                      {mcpStatus?.endpoint ?? "http://127.0.0.1:47920/mcp"}
                    </code>
                  </div>
                  <div>
                    Stdio Bridge:{" "}
                    <code style={{ fontFamily: "var(--font-mono)", color: "var(--text)" }}>
                      editmw.exe --mcp --from codex
                    </code>
                  </div>
                  <div>
                    Codex Config:{" "}
                    <code style={{ fontFamily: "var(--font-mono)", color: "var(--text)" }}>
                      %USERPROFILE%\.codex\config.toml
                    </code>{" "}
                    (section <code>[mcp_servers.editmw]</code>)
                  </div>
                </div>
              </SettingsCard>
            </div>
          )}

          {tab === "about" && (
            <div style={{ display: "flex", flexDirection: "column", alignItems: "center", gap: 14, paddingTop: 6 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 16, width: "100%" }}>
                <img
                  src="/logo.png"
                  alt="EditMW"
                  style={{ width: 64, height: 64, borderRadius: 14, flexShrink: 0 }}
                />
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                    <span style={{ fontSize: 19, fontWeight: 700 }}>EditMW</span>
                    <span
                      style={{
                        fontSize: 10.5,
                        fontWeight: 600,
                        padding: "2px 7px",
                        borderRadius: 99,
                        background: "rgba(var(--ink-rgb), 0.1)",
                        color: "var(--text)",
                        fontFamily: "var(--font-mono)",
                      }}
                    >
                      v{appInfo?.version ?? "0.1.0"}
                    </span>
                    <span
                      style={{
                        fontSize: 10.5,
                        fontWeight: 600,
                        padding: "2px 7px",
                        borderRadius: 99,
                        background:
                          appInfo?.install_mode === "portable"
                            ? "rgba(108, 192, 139, 0.18)"
                            : "rgba(91, 155, 240, 0.18)",
                        color: appInfo?.install_mode === "portable" ? "#6CC08B" : "#5B9BF0",
                      }}
                    >
                      {appInfo?.install_mode === "portable" ? "Portable" : "Installed"}
                    </span>
                  </div>
                  <div style={{ fontSize: 11.5, color: "var(--text-dim)", marginTop: 3 }}>
                    Windows x64 Native Video Editor · Tauri 2 + Rust + wgpu + FFmpeg LGPL
                  </div>
                </div>
              </div>

              <SettingsCard title="SOFTWARE UPDATES">
                <SettingRow
                  label="Automatic update checks"
                  detail="Checks GitHub Releases (latest.json) in the background on startup."
                >
                  <input
                    type="checkbox"
                    checked={autoUpdate}
                    onChange={(e) => {
                      const next = e.target.checked;
                      setAutoUpdate(next);
                      try {
                        localStorage.setItem("editmw.autoUpdate", next ? "1" : "0");
                      } catch {
                        // ignore
                      }
                    }}
                  />
                </SettingRow>
                <div className="ctx-sep" style={{ margin: 0 }} />
                <SettingRow
                  label={
                    updateResult?.status === "update_available"
                      ? `EditMW v${updateResult.latestVersion} is available`
                      : updateResult?.status === "up_to_date"
                        ? `You're up to date (v${updateResult.currentVersion})`
                        : updateResult?.status === "error"
                          ? "Update check unavailable"
                          : `Current version: v${appInfo?.version ?? "0.1.0"}`
                  }
                  detail={
                    updateResult?.status === "error"
                      ? updateResult.error ?? "Could not reach update feed."
                      : updateResult?.releaseNotes
                        ? updateResult.releaseNotes.slice(0, 140)
                        : "Supports NSIS (.exe) installer and Portable (.zip) releases."
                  }
                >
                  <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
                    {updateResult?.status === "update_available" && updateResult.downloadUrl && (
                      <button
                        className="pill-btn prominent"
                        style={{ height: 26, fontSize: 11 }}
                        disabled={updateDownloading}
                        onClick={async () => {
                          const targetUrl =
                            appInfo?.install_mode === "portable" && updateResult.portableUrl
                              ? updateResult.portableUrl
                              : updateResult.downloadUrl!;
                          setUpdateDownloading(true);
                          setUpdateDownloadMsg(null);
                          try {
                            const saved = await api.downloadUpdate(targetUrl, updateResult.sha256);
                            setUpdateDownloadMsg(`Downloaded: ${saved}`);
                          } catch (err) {
                            setUpdateDownloadMsg(`Download failed: ${String(err)}`);
                          } finally {
                            setUpdateDownloading(false);
                          }
                        }}
                      >
                        {updateDownloading ? "Downloading…" : "Install Update"}
                      </button>
                    )}
                    <button
                      className="pill-btn"
                      style={{ height: 26, fontSize: 11 }}
                      disabled={updateChecking}
                      onClick={async () => {
                        setUpdateChecking(true);
                        setUpdateDownloadMsg(null);
                        try {
                          const res = await api.checkUpdates();
                          setUpdateResult(res);
                        } finally {
                          setUpdateChecking(false);
                        }
                      }}
                    >
                      {updateChecking ? "Checking…" : "Check for Updates"}
                    </button>
                  </div>
                </SettingRow>
                {updateDownloadMsg && (
                  <div style={{ padding: "0 14px 10px", fontSize: 11, color: "var(--text-dim)" }}>
                    {updateDownloadMsg}
                  </div>
                )}
              </SettingsCard>

              <SettingsCard title="RUNTIME & COMPATIBILITY">
                <div style={{ padding: "10px 14px", fontSize: 11.5, color: "var(--text-dim)", lineHeight: 1.7 }}>
                  <div>
                    FFmpeg SDK:{" "}
                    <code style={{ fontFamily: "var(--font-mono)", color: "var(--text)" }}>
                      {appInfo?.ffmpeg ?? "9.1 LGPL (shared DLL)"}
                    </code>
                  </div>
                  <div>
                    Project Files: Bidirectional lossless <code>.room</code> &amp; <code>.cutplay</code>{" "}
                    (upstream Editroom v{appInfo?.upstream ?? "1.3.12"} compatible · single-instance shell open)
                  </div>
                  <div style={{ display: "flex", alignItems: "center", gap: 8, marginTop: 6 }}>
                    <button
                      className="pill-btn"
                      style={{ height: 24, fontSize: 11 }}
                      onClick={() => api.openAppFolder("data").catch(() => {})}
                    >
                      Open Data Folder
                    </button>
                    <button
                      className="pill-btn"
                      style={{ height: 24, fontSize: 11 }}
                      onClick={() => api.openAppFolder("install").catch(() => {})}
                    >
                      Open App Folder
                    </button>
                  </div>
                </div>
              </SettingsCard>

              <SettingsCard title="OPEN-SOURCE LICENSES & NOTICES (MIT / LGPL)">
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 4,
                    padding: "8px 10px",
                    borderBottom: "1px solid var(--stroke)",
                  }}
                >
                  {(
                    [
                      ["thirdParty", "Third-Party Notices"],
                      ["mit", "EditMW & Editroom (MIT)"],
                      ["ffmpegLgpl", "FFmpeg (LGPL v3)"],
                    ] as const
                  ).map(([id, label]) => (
                    <button
                      key={id}
                      onClick={() => setLicenseView(id)}
                      style={{
                        padding: "3px 9px",
                        borderRadius: 6,
                        border: "none",
                        background:
                          licenseView === id ? "rgba(var(--ink-rgb), 0.12)" : "transparent",
                        color: licenseView === id ? "var(--text)" : "var(--text-dim)",
                        fontSize: 11,
                        fontWeight: 550,
                        cursor: "pointer",
                      }}
                    >
                      {label}
                    </button>
                  ))}
                </div>
                <pre
                  style={{
                    margin: 0,
                    padding: "10px 12px",
                    maxHeight: 150,
                    overflowY: "auto",
                    fontSize: 10.5,
                    lineHeight: 1.55,
                    fontFamily: "var(--font-mono)",
                    color: "var(--text-dim)",
                    whiteSpace: "pre-wrap",
                    userSelect: "text",
                  }}
                >
                  {licenses
                    ? licenseView === "mit"
                      ? licenses.mit
                      : licenseView === "ffmpegLgpl"
                        ? licenses.ffmpegLgpl
                        : licenses.thirdParty
                    : "Loading licenses…"}
                </pre>
              </SettingsCard>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

function SettingsCard({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <div style={{ width: "100%" }}>
      <div className="section-caps" style={{ marginBottom: 7 }}>
        {title}
      </div>
      <div
        style={{
          background: "var(--bg)",
          border: "1px solid var(--stroke)",
          borderRadius: 10,
          overflow: "hidden",
        }}
      >
        {children}
      </div>
    </div>
  );
}

function SettingRow({
  label,
  detail,
  children,
}: {
  label: string;
  detail?: string;
  children: React.ReactNode;
}) {
  return (
    <div
      style={{
        display: "flex",
        alignItems: "center",
        justifyContent: "space-between",
        gap: 16,
        padding: "10px 14px",
      }}
    >
      <div>
        <div style={{ fontSize: 12.5, fontWeight: 500 }}>{label}</div>
        {detail && (
          <div style={{ fontSize: 11, color: "var(--text-faint)", marginTop: 2 }}>{detail}</div>
        )}
      </div>
      {children}
    </div>
  );
}

function Segmented({
  value,
  options,
  mono,
  onChange,
}: {
  value: string;
  options: [string, string][];
  mono?: boolean;
  onChange: (v: string) => void;
}) {
  return (
    <div
      style={{
        display: "inline-flex",
        padding: 2,
        borderRadius: 7,
        background: "var(--panel)",
        border: "1px solid var(--stroke)",
      }}
    >
      {options.map(([id, label]) => (
        <button
          key={id}
          onClick={() => onChange(id)}
          style={{
            padding: "4px 10px",
            borderRadius: 5,
            border: "none",
            background: value === id ? "var(--raised)" : "transparent",
            color: value === id ? "var(--text)" : "var(--text-dim)",
            fontSize: 11.5,
            fontFamily: mono ? "var(--font-mono)" : undefined,
            cursor: "pointer",
          }}
        >
          {label}
        </button>
      ))}
    </div>
  );
}
