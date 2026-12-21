import { useEffect, useRef, useState } from "react";
import type { MagicStatus, TabSummary } from "../types";
import {
  CloseIcon,
  PlusIcon,
  RedoIcon,
  SettingsIcon,
  SparklesIcon,
  UndoIcon,
} from "./Icons";

type TopBarProps = {
  tabs: TabSummary[];
  onSelectTab: (index: number) => void;
  onMoveTab: (fromIndex: number, toIndex: number) => void;
  onNewTab: () => void;
  onCloseTab: (index: number) => void;
  onCloseOtherTabs: (index: number) => void;
  onOpenProject: () => void;
  onSaveProject: (saveAs?: boolean) => void;
  onImportMedia: () => void;
  onImportSamples: () => void;
  onUndo: () => void;
  onRedo: () => void;
  onOpenMagic: () => void;
  onOpenExport: () => void;
  onOpenSettings: () => void;
  magicEnabled: boolean;
  magicStatus: MagicStatus;
  magicOpen: boolean;
};

export function TopBar({
  tabs,
  onSelectTab,
  onMoveTab,
  onNewTab,
  onCloseTab,
  onCloseOtherTabs,
  onOpenProject,
  onSaveProject,
  onImportMedia,
  onImportSamples,
  onUndo,
  onRedo,
  onOpenMagic,
  onOpenExport,
  onOpenSettings,
  magicEnabled,
  magicStatus,
  magicOpen,
}: TopBarProps) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [tabCtx, setTabCtx] = useState<{ x: number; y: number; idx: number } | null>(null);
  const [dragTabIdx, setDragTabIdx] = useState<number | null>(null);
  const [dropTabIdx, setDropTabIdx] = useState<number | null>(null);
  const menuRef = useRef<HTMLDivElement>(null);

  const activeTab = tabs.find((t) => t.active) ?? tabs[0];

  useEffect(() => {
    const close = (e: MouseEvent) => {
      if (menuRef.current && !menuRef.current.contains(e.target as Node)) {
        setMenuOpen(false);
      }
      setTabCtx(null);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, []);

  return (
    <header className="topbar">
      {/* Brand + File Menu */}
      <div ref={menuRef} style={{ position: "relative" }}>
        <div
          className="brand-chip"
          onClick={() => setMenuOpen((v) => !v)}
          title="EditMW Menu (File / Project)"
        >
          <img src="/logo.png" alt="EditMW" />
          <span className="brand-name">EditMW</span>
        </div>
        {menuOpen && (
          <div className="ctx-menu" style={{ top: 38, left: 0, position: "absolute" }}>
            <button
              className="ctx-item"
              onClick={() => {
                setMenuOpen(false);
                onNewTab();
              }}
            >
              <span>New Project Tab</span>
              <span className="ctx-kbd">Ctrl+N</span>
            </button>
            <button
              className="ctx-item"
              onClick={() => {
                setMenuOpen(false);
                onOpenProject();
              }}
            >
              <span>Open .room Project…</span>
              <span className="ctx-kbd">Ctrl+O</span>
            </button>
            <button
              className="ctx-item"
              onClick={() => {
                setMenuOpen(false);
                onSaveProject(false);
              }}
            >
              <span>Save</span>
              <span className="ctx-kbd">Ctrl+S</span>
            </button>
            <button
              className="ctx-item"
              onClick={() => {
                setMenuOpen(false);
                onSaveProject(true);
              }}
            >
              <span>Save As…</span>
              <span className="ctx-kbd">Ctrl+Shift+S</span>
            </button>
            <div className="ctx-sep" />
            <button
              className="ctx-item"
              onClick={() => {
                setMenuOpen(false);
                onImportMedia();
              }}
            >
              <span>Import Media…</span>
              <span className="ctx-kbd">Ctrl+I</span>
            </button>
            <button
              className="ctx-item"
              onClick={() => {
                setMenuOpen(false);
                onImportSamples();
              }}
            >
              <span>Load Built-in Test Clips</span>
            </button>
            <div className="ctx-sep" />
            <button
              className="ctx-item"
              onClick={() => {
                setMenuOpen(false);
                onOpenExport();
              }}
            >
              <span>Export…</span>
              <span className="ctx-kbd">Ctrl+E</span>
            </button>
            <button
              className="ctx-item"
              onClick={() => {
                setMenuOpen(false);
                onOpenSettings();
              }}
            >
              <span>Settings…</span>
              <span className="ctx-kbd">Ctrl+,</span>
            </button>
          </div>
        )}
      </div>

      {/* Undo / Redo quick icons */}
      <div style={{ display: "flex", alignItems: "center", gap: 2 }}>
        <button
          className="icon-btn sm"
          onClick={onUndo}
          disabled={!activeTab?.canUndo}
          title="Undo (Ctrl+Z)"
        >
          <UndoIcon />
        </button>
        <button
          className="icon-btn sm"
          onClick={onRedo}
          disabled={!activeTab?.canRedo}
          title="Redo (Ctrl+Shift+Z)"
        >
          <RedoIcon />
        </button>
      </div>

      {/* Tab Strip (exact TabStrip.swift behavior + drag-to-reorder from 520e326) */}
      <div className="tab-strip">
        {tabs.map((tab, idx) => {
          const single = tabs.length === 1;
          const isBlank =
            !tab.filePath && tab.clipCount === 0 && tab.assetCount === 0 && !tab.isDirty;
          const closable = !single || !isBlank;
          return (
            <div
              key={tab.slot}
              className={`tab-item ${tab.active ? "active" : ""} ${single ? "single" : ""}`}
              draggable={tabs.length > 1}
              onDragStart={(e) => {
                setDragTabIdx(idx);
                e.dataTransfer.effectAllowed = "move";
                e.dataTransfer.setData("text/plain", String(idx));
              }}
              onDragOver={(e) => {
                if (dragTabIdx !== null && dragTabIdx !== idx) {
                  e.preventDefault();
                  setDropTabIdx(idx);
                }
              }}
              onDragLeave={() => {
                if (dropTabIdx === idx) setDropTabIdx(null);
              }}
              onDrop={(e) => {
                e.preventDefault();
                if (dragTabIdx !== null && dragTabIdx !== idx) {
                  onMoveTab(dragTabIdx, idx);
                }
                setDragTabIdx(null);
                setDropTabIdx(null);
              }}
              onDragEnd={() => {
                setDragTabIdx(null);
                setDropTabIdx(null);
              }}
              style={{
                boxShadow:
                  dropTabIdx === idx ? "inset 2px 0 0 var(--accent)" : undefined,
                opacity: dragTabIdx === idx ? 0.55 : 1,
              }}
              onClick={() => onSelectTab(idx)}
              onContextMenu={(e) => {
                e.preventDefault();
                setTabCtx({ x: e.clientX, y: e.clientY, idx });
              }}
              title={tab.filePath || tab.title}
            >
              <span className="tab-title">{tab.title}</span>
              {tab.isDirty && <span className="tab-dirty-dot" title="Unsaved changes" />}
              {closable && (
                <button
                  className="tab-close"
                  onClick={(e) => {
                    e.stopPropagation();
                    onCloseTab(idx);
                  }}
                  title="Close Tab (Ctrl+W)"
                >
                  <CloseIcon size={9} />
                </button>
              )}
            </div>
          );
        })}
        <button className="tab-new-btn" onClick={onNewTab} title="New Tab (Ctrl+N)">
          <PlusIcon size={12} />
        </button>
      </div>

      {/* Right Action Pills: Magic + Export + Settings */}
      <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
        {magicEnabled && (
          <button
            className="pill-btn"
            style={{
              borderColor: magicStatus.running
                ? "#10A37F"
                : magicOpen
                  ? "var(--accent)"
                  : undefined,
            }}
            onClick={onOpenMagic}
            title="Magic AI Edit (Codex CLI / Local)"
          >
            <SparklesIcon size={12} />
            <span>{magicStatus.running ? magicStatus.status || "Working…" : "Magic"}</span>
          </button>
        )}
        <button
          className="pill-btn prominent"
          onClick={onOpenExport}
          title="Export (Ctrl+E)"
        >
          Export
        </button>
        <button
          className="icon-btn"
          onClick={onOpenSettings}
          title="Settings (Ctrl+,)"
        >
          <SettingsIcon size={15} />
        </button>
      </div>

      {tabCtx && (
        <div
          className="ctx-menu"
          style={{ left: tabCtx.x, top: tabCtx.y }}
          onMouseDown={(e) => e.stopPropagation()}
        >
          <button
            className="ctx-item"
            onClick={() => {
              onCloseTab(tabCtx.idx);
              setTabCtx(null);
            }}
          >
            <span>Close Tab</span>
            <span className="ctx-kbd">Ctrl+W</span>
          </button>
          {tabs.length > 1 && (
            <button
              className="ctx-item"
              onClick={() => {
                onCloseOtherTabs(tabCtx.idx);
                setTabCtx(null);
              }}
            >
              <span>Close Other Tabs</span>
            </button>
          )}
        </div>
      )}
    </header>
  );
}
