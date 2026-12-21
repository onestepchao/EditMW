import { useEffect, useMemo, useRef, useState } from "react";
import { api, getMediaThumbnailUrl } from "../api";
import { formatShortDuration, type MediaLayout } from "../theme";
import type { DragPayload, MediaAsset, SourceHoverPreview } from "../types";
import {
  FilmIcon,
  ImportIcon,
  SearchIcon,
  SolidIcon,
  TextFrameIcon,
  WaveformIcon,
} from "./Icons";

type LibraryViewProps = {
  width: number;
  assets: MediaAsset[];
  layout: MediaLayout;
  mediaSelection: string[];
  onSelectMedia: (ids: string[]) => void;
  onAddPayload: (payload: DragPayload) => void;
  onImportFiles: () => void;
  onImportSamples: () => void;
  onDeleteAssets: (ids: string[]) => void;
  onHoverPreview: (preview: SourceHoverPreview | null) => void;
  dropHover: boolean;
};

export function LibraryView({
  width,
  assets,
  layout,
  mediaSelection,
  onSelectMedia,
  onAddPayload,
  onImportFiles,
  onImportSamples,
  onDeleteAssets,
  onHoverPreview,
  dropHover,
}: LibraryViewProps) {
  const [search, setSearch] = useState("");
  const [thumbs, setThumbs] = useState<Record<string, string>>({});
  const [scrubState, setScrubState] = useState<{
    assetId: string;
    fraction: number;
    url?: string;
  } | null>(null);
  const [ctx, setCtx] = useState<{ x: number; y: number; asset?: MediaAsset } | null>(null);
  const scrubReqRef = useRef(0);

  // Load thumbnails for all assets
  useEffect(() => {
    let cancelled = false;
    for (const a of assets) {
      if (a.kind === "audio" || thumbs[a.id]) continue;
      getMediaThumbnailUrl(a.id).then((url) => {
        if (!cancelled && url) {
          setThumbs((prev) => (prev[a.id] ? prev : { ...prev, [a.id]: url }));
        }
      });
    }
    return () => {
      cancelled = true;
    };
  }, [assets, thumbs]);

  useEffect(() => {
    const close = () => setCtx(null);
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, []);

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return assets;
    return assets.filter((a) => a.name.toLowerCase().includes(q));
  }, [assets, search]);

  const handleTileClick = (e: React.MouseEvent, id: string) => {
    e.stopPropagation();
    if (e.ctrlKey || e.metaKey) {
      if (mediaSelection.includes(id)) {
        onSelectMedia(mediaSelection.filter((x) => x !== id));
      } else {
        onSelectMedia([...mediaSelection, id]);
      }
    } else if (e.shiftKey && mediaSelection.length > 0) {
      const order = filtered.map((a) => a.id);
      const last = order.indexOf(mediaSelection[mediaSelection.length - 1]);
      const cur = order.indexOf(id);
      if (last >= 0 && cur >= 0) {
        const lo = Math.min(last, cur);
        const hi = Math.max(last, cur);
        onSelectMedia(order.slice(lo, hi + 1));
        return;
      }
      onSelectMedia([id]);
    } else {
      onSelectMedia([id]);
    }
  };

  const handleMouseMoveThumb = (e: React.MouseEvent, asset: MediaAsset) => {
    if (asset.kind !== "video") {
      onHoverPreview({ asset, fraction: 0, imageUrl: thumbs[asset.id] });
      return;
    }
    const rect = e.currentTarget.getBoundingClientRect();
    const frac = Math.max(0, Math.min(1, (e.clientX - rect.left) / Math.max(1, rect.width)));
    const reqId = ++scrubReqRef.current;
    setScrubState((prev) => ({
      assetId: asset.id,
      fraction: frac,
      url: prev?.assetId === asset.id ? prev.url : thumbs[asset.id],
    }));
    api.mediaScrubStripRaw(asset.id, frac).then((buf) => {
      if (reqId !== scrubReqRef.current) return;
      if (buf && buf.byteLength > 16) {
        const url = URL.createObjectURL(new Blob([buf], { type: "image/png" }));
        setScrubState((prev) => {
          if (prev?.url && prev.url !== thumbs[asset.id]) URL.revokeObjectURL(prev.url);
          return { assetId: asset.id, fraction: frac, url };
        });
        onHoverPreview({ asset, fraction: frac, imageUrl: url });
      } else {
        onHoverPreview({ asset, fraction: frac, imageUrl: thumbs[asset.id] });
      }
    });
  };

  const clearHover = () => {
    scrubReqRef.current++;
    setScrubState((prev) => {
      if (prev?.url && prev.url !== thumbs[prev.assetId]) URL.revokeObjectURL(prev.url);
      return null;
    });
    onHoverPreview(null);
  };

  const startDrag = (e: React.DragEvent, payload: DragPayload) => {
    e.dataTransfer.setData("application/x-editmw-payload", JSON.stringify(payload));
    e.dataTransfer.effectAllowed = "copy";
  };

  return (
    <aside
      className="library-panel"
      style={{ width }}
      onContextMenu={(e) => {
        e.preventDefault();
        setCtx({ x: e.clientX, y: e.clientY });
      }}
    >
      <div className="panel-header">
        <span className="section-caps">MEDIA</span>
        <div style={{ flex: 1 }} />
        <button
          className="icon-btn sm"
          draggable
          onDragStart={(e) => startDrag(e, { kind: "text" })}
          onClick={() => onAddPayload({ kind: "text" })}
          title="Text: click to add at playhead, or drag to timeline (Alt+T)"
        >
          <TextFrameIcon size={15} />
        </button>
        <button
          className="icon-btn sm"
          draggable
          onDragStart={(e) => startDrag(e, { kind: "solid" })}
          onClick={() => onAddPayload({ kind: "solid" })}
          title="Solid: click to add at playhead, or drag to timeline"
        >
          <SolidIcon size={15} />
        </button>
        <button
          className="icon-btn sm"
          onClick={onImportFiles}
          title="Import Media (Ctrl+I)"
        >
          <ImportIcon size={14} />
        </button>
      </div>

      <div className="search-box">
        <SearchIcon size={12} style={{ color: "var(--text-faint)", flexShrink: 0 }} />
        <input
          type="text"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
          placeholder="Search"
        />
        {search && (
          <button
            className="icon-btn sm"
            style={{ width: 16, height: 16 }}
            onClick={() => setSearch("")}
          >
            ×
          </button>
        )}
      </div>

      <div
        className="library-scroll"
        onClick={() => onSelectMedia([])}
      >
        {assets.length === 0 ? (
          <div className="library-empty">
            <div>
              Imported media
              <br />
              appears here
            </div>
            <button className="pill-btn" onClick={onImportFiles}>
              Import Files…
            </button>
            <button
              className="text-action-btn"
              onClick={onImportSamples}
              title="Load generated P0 test clips (1080p, HLG, Portrait, Photo, WAV)"
            >
              Load Test Clips
            </button>
          </div>
        ) : filtered.length === 0 ? (
          <div className="library-empty">No media matches “{search}”</div>
        ) : layout === "thumbnails" ? (
          <div className="media-grid">
            {filtered.map((asset) => {
              const picked = mediaSelection.includes(asset.id);
              const isScrubbing = scrubState?.assetId === asset.id;
              const imgUrl = isScrubbing && scrubState?.url ? scrubState.url : thumbs[asset.id];
              return (
                <div
                  key={asset.id}
                  className={`media-tile ${picked ? "picked" : ""}`}
                  draggable
                  onDragStart={(e) => startDrag(e, { kind: "asset", id: asset.id })}
                  onClick={(e) => handleTileClick(e, asset.id)}
                  onDoubleClick={(e) => {
                    e.stopPropagation();
                    onAddPayload({ kind: "asset", id: asset.id });
                  }}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    if (!picked) onSelectMedia([asset.id]);
                    setCtx({ x: e.clientX, y: e.clientY, asset });
                  }}
                >
                  <div
                    className="media-thumb-wrap"
                    onMouseMove={(e) => handleMouseMoveThumb(e, asset)}
                    onMouseLeave={clearHover}
                  >
                    {imgUrl ? (
                      <img src={imgUrl} alt={asset.name} draggable={false} />
                    ) : (
                      <div className="media-thumb-placeholder">
                        {asset.kind === "audio" ? (
                          <WaveformIcon size={20} />
                        ) : (
                          <FilmIcon size={20} />
                        )}
                      </div>
                    )}
                    {isScrubbing && (
                      <div
                        className="media-scrub-bar"
                        style={{ left: `${scrubState.fraction * 100}%` }}
                      />
                    )}
                    {asset.kind !== "image" && (
                      <span className="media-dur-badge">
                        {formatShortDuration(asset.duration)}
                      </span>
                    )}
                  </div>
                  <div className="media-tile-name" title={asset.name}>
                    {asset.name}
                  </div>
                </div>
              );
            })}
          </div>
        ) : (
          <div className="media-list">
            {filtered.map((asset) => {
              const picked = mediaSelection.includes(asset.id);
              const imgUrl = thumbs[asset.id];
              return (
                <div
                  key={asset.id}
                  className={`media-row ${picked ? "picked" : ""}`}
                  draggable
                  onDragStart={(e) => startDrag(e, { kind: "asset", id: asset.id })}
                  onClick={(e) => handleTileClick(e, asset.id)}
                  onDoubleClick={(e) => {
                    e.stopPropagation();
                    onAddPayload({ kind: "asset", id: asset.id });
                  }}
                  onMouseEnter={() =>
                    onHoverPreview({ asset, fraction: 0, imageUrl: thumbs[asset.id] })
                  }
                  onMouseLeave={clearHover}
                  onContextMenu={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    if (!picked) onSelectMedia([asset.id]);
                    setCtx({ x: e.clientX, y: e.clientY, asset });
                  }}
                >
                  <div className="media-row-thumb">
                    {imgUrl ? (
                      <img src={imgUrl} alt={asset.name} draggable={false} />
                    ) : (
                      <div className="media-thumb-placeholder">
                        {asset.kind === "audio" ? (
                          <WaveformIcon size={14} />
                        ) : (
                          <FilmIcon size={14} />
                        )}
                      </div>
                    )}
                  </div>
                  <div className="media-row-meta">
                    <div className="media-row-title">{asset.name}</div>
                    <div className="media-row-sub">
                      {asset.kind === "audio"
                        ? formatShortDuration(asset.duration)
                        : `${asset.width}×${asset.height} · ${formatShortDuration(asset.duration)}`}
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {dropHover && (
        <div className="drop-overlay">
          <div className="drop-overlay-pill">Drop files to import</div>
        </div>
      )}

      {ctx && (
        <div
          className="ctx-menu"
          style={{ left: ctx.x, top: ctx.y }}
          onMouseDown={(e) => e.stopPropagation()}
        >
          {ctx.asset && (
            <>
              <button
                className="ctx-item"
                onClick={() => {
                  onAddPayload({ kind: "asset", id: ctx.asset!.id });
                  setCtx(null);
                }}
              >
                <span>Add to Timeline</span>
              </button>
              <button
                className="ctx-item danger"
                onClick={() => {
                  const targets = mediaSelection.includes(ctx.asset!.id)
                    ? mediaSelection
                    : [ctx.asset!.id];
                  onDeleteAssets(targets);
                  setCtx(null);
                }}
              >
                <span>Remove from Library</span>
              </button>
              <div className="ctx-sep" />
            </>
          )}
          <button
            className="ctx-item"
            onClick={() => {
              onImportFiles();
              setCtx(null);
            }}
          >
            <span>Import Media…</span>
            <span className="ctx-kbd">Ctrl+I</span>
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              onAddPayload({ kind: "text" });
              setCtx(null);
            }}
          >
            <span>Add Text</span>
            <span className="ctx-kbd">Alt+T</span>
          </button>
          <button
            className="ctx-item"
            onClick={() => {
              onAddPayload({ kind: "solid" });
              setCtx(null);
            }}
          >
            <span>Add Solid</span>
          </button>
        </div>
      )}
    </aside>
  );
}
