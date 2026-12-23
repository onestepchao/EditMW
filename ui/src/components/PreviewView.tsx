import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import { formatTime, type TimeStyle } from "../theme";
import {
  defaultTransform,
  projectDuration,
  type Clip,
  type MeterSnapshot,
  type Project,
  type SourceHoverPreview,
} from "../types";
import {
  ExpandIcon,
  ImportIcon,
  JumpEndIcon,
  JumpStartIcon,
  PauseIcon,
  PlayIcon,
  RepeatIcon,
  ScopesIcon,
  StepBackIcon,
  StepForwardIcon,
} from "./Icons";
import { VideoScopesPanel } from "./VideoScopesPanel";

type GlBlitter = {
  gl: WebGL2RenderingContext;
  tex: WebGLTexture;
  texW: number;
  texH: number;
};

function initGlBlitter(canvas: HTMLCanvasElement): GlBlitter | null {
  const gl = canvas.getContext("webgl2", {
    alpha: false,
    antialias: false,
    depth: false,
    stencil: false,
    preserveDrawingBuffer: true,
    powerPreference: "high-performance",
  });
  if (!gl) return null;

  const vs = gl.createShader(gl.VERTEX_SHADER)!;
  gl.shaderSource(
    vs,
    `#version 300 es
    out vec2 v_uv;
    void main() {
      float x = float((gl_VertexID & 1) << 2) - 1.0;
      float y = float((gl_VertexID & 2) << 2) - 1.0;
      v_uv = vec2((x + 1.0) * 0.5, 1.0 - (y + 1.0) * 0.5);
      gl_Position = vec4(x, y, 0.0, 1.0);
    }`,
  );
  gl.compileShader(vs);

  const fs = gl.createShader(gl.FRAGMENT_SHADER)!;
  gl.shaderSource(
    fs,
    `#version 300 es
    precision mediump float;
    in vec2 v_uv;
    uniform sampler2D u_tex;
    out vec4 outColor;
    void main() {
      outColor = texture(u_tex, v_uv);
    }`,
  );
  gl.compileShader(fs);

  const prog = gl.createProgram()!;
  gl.attachShader(prog, vs);
  gl.attachShader(prog, fs);
  gl.linkProgram(prog);
  gl.useProgram(prog);

  const tex = gl.createTexture()!;
  gl.bindTexture(gl.TEXTURE_2D, tex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);

  return { gl, tex, texW: 0, texH: 0 };
}

function drawPacket(blitter: GlBlitter, canvas: HTMLCanvasElement, buf: ArrayBuffer): boolean {
  if (!buf || buf.byteLength <= 8) return false;
  const view = new DataView(buf);
  const w = view.getUint32(0, true);
  const h = view.getUint32(4, true);
  if (w === 0 || h === 0 || buf.byteLength < 8 + w * h * 4) return false;

  if (canvas.width !== w || canvas.height !== h) {
    canvas.width = w;
    canvas.height = h;
  }
  const { gl, tex } = blitter;
  gl.viewport(0, 0, w, h);
  gl.bindTexture(gl.TEXTURE_2D, tex);
  const pixels = new Uint8Array(buf, 8, w * h * 4);
  if (blitter.texW !== w || blitter.texH !== h) {
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
    blitter.texW = w;
    blitter.texH = h;
  } else {
    gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
  }
  gl.drawArrays(gl.TRIANGLES, 0, 3);
  return true;
}

function clearGlBlack(blitter: GlBlitter) {
  const { gl } = blitter;
  gl.clearColor(0.039, 0.039, 0.039, 1);
  gl.clear(gl.COLOR_BUFFER_BIT);
}

function dbToPercent(db: number): number {
  if (!Number.isFinite(db) || db <= -60) return 0;
  return Math.max(0, Math.min(100, ((db + 60) / 60) * 100));
}

type PreviewViewProps = {
  project: Project;
  playhead: number;
  renderNonce: number;
  playing: boolean;
  loop: boolean;
  selection: string[];
  timeStyle: TimeStyle;
  fullscreen: boolean;
  meters: MeterSnapshot | null;
  sourceHover: SourceHoverPreview | null;
  onTogglePlay: () => void;
  onSeek: (t: number) => void;
  onStep: (frames: number) => void;
  onToggleLoop: () => void;
  onToggleFullscreen: () => void;
  onImportMedia: () => void;
  onLiveProject: (p: Project) => void;
  onCommitProject: () => void;
};

export function PreviewView({
  project,
  playhead,
  renderNonce,
  playing,
  loop,
  selection,
  timeStyle,
  fullscreen,
  meters,
  sourceHover,
  onTogglePlay,
  onSeek,
  onStep,
  onToggleLoop,
  onToggleFullscreen,
  onImportMedia,
  onLiveProject,
  onCommitProject,
}: PreviewViewProps) {
  const stageRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const blitterRef = useRef<GlBlitter | null>(null);
  const renderInFlight = useRef(false);
  const pendingRender = useRef<{ t: number; w: number; h: number } | null>(null);

  const [stageSize, setStageSize] = useState({ w: 800, h: 450 });
  const [zoom, setZoom] = useState<number | null>(null); // null = Fit
  const [showScopes, setShowScopes] = useState(false);
  const [scopesData, setScopesData] = useState<Uint8Array | null>(null);
  const [scopesNonce, setScopesNonce] = useState(0);
  const lastScopeFetchRef = useRef(0);
  const scopesActive = showScopes && !fullscreen;

  // Enable/disable Rust-side scopes computation; zero work when hidden
  useEffect(() => {
    api.setVideoScopesEnabled(scopesActive).catch(() => {});
    if (!scopesActive) {
      setScopesData(null);
    } else {
      lastScopeFetchRef.current = 0;
      setScopesNonce((n) => n + 1);
    }
  }, [scopesActive]);

  useEffect(() => {
    return () => {
      api.setVideoScopesEnabled(false).catch(() => {});
    };
  }, []);

  // Measure available stage size
  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const ro = new ResizeObserver((entries) => {
      const r = entries[0]?.contentRect;
      if (r && r.width > 0 && r.height > 0) {
        setStageSize({ w: r.width, h: r.height });
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, [fullscreen, scopesActive]);

  // Compute displayed frame dimensions
  const aspect = Math.max(0.1, project.width / Math.max(1, project.height));
  const availW = Math.max(120, stageSize.w - 32);
  const availH = Math.max(120, stageSize.h - 20);
  const fitW = Math.min(availW, availH * aspect);
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  const viewW = zoom === null ? fitW : (project.width * zoom) / dpr;
  const viewH = viewW / aspect;

  // Target render resolution capped nicely for snappy interactive preview
  const renderW = Math.max(160, Math.min(1280, Math.round(viewW * dpr)));
  const renderH = Math.max(90, Math.min(720, Math.round(viewH * dpr)));

  // Init WebGL2 blitter once
  useEffect(() => {
    const c = canvasRef.current;
    if (!c) return;
    blitterRef.current = initGlBlitter(c);
    if (blitterRef.current) clearGlBlack(blitterRef.current);
    return () => {
      blitterRef.current = null;
    };
  }, []);

  // Trigger GPU render whenever playhead, project version, or size changes
  useEffect(() => {
    const blitter = blitterRef.current;
    const canvas = canvasRef.current;
    if (!blitter || !canvas) return;
    if (project.clips.length === 0) {
      clearGlBlack(blitter);
      setScopesData(null);
      return;
    }

    const run = async (t: number, w: number, h: number) => {
      renderInFlight.current = true;
      try {
        const buf = await api.renderProjectFrame(t, w, h, !playing);
        if (blitterRef.current && canvasRef.current) {
          if (!drawPacket(blitterRef.current, canvasRef.current, buf)) {
            clearGlBlack(blitterRef.current);
          }
        }
        if (scopesActive && !sourceHover) {
          const now = performance.now();
          if (!playing || now - lastScopeFetchRef.current >= 66) {
            lastScopeFetchRef.current = now;
            const raw = await api.videoScopes();
            if (raw && raw.byteLength >= 256 * 256 * 3) {
              setScopesData(new Uint8Array(raw));
            }
          }
        } else if (sourceHover) {
          setScopesData(null);
        }
      } catch {
        // ignore transient frame error
      } finally {
        renderInFlight.current = false;
        const next = pendingRender.current;
        if (next) {
          pendingRender.current = null;
          run(next.t, next.w, next.h);
        }
      }
    };

    if (renderInFlight.current) {
      pendingRender.current = { t: playhead, w: renderW, h: renderH };
    } else {
      run(playhead, renderW, renderH);
    }
  }, [playhead, renderNonce, scopesNonce, scopesActive, renderW, renderH, playing, project.clips.length, sourceHover]);

  const duration = useMemo(() => projectDuration(project), [project]);

  // Single selected visual clip for interactive drag-to-move / scale handles
  const targetClip = useMemo<Clip | null>(() => {
    const visual = project.clips.filter(
      (c) => selection.includes(c.id) && c.kind !== "audio",
    );
    return visual.length === 1 ? visual[0] : null;
  }, [project.clips, selection]);

  const targetActive =
    targetClip &&
    playhead >= targetClip.start - 0.001 &&
    playhead <= targetClip.start + targetClip.duration + 0.001;

  // Interactive drag-to-move on preview frame
  const handleFrameMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0 || !targetClip || !targetActive || sourceHover) return;
    e.preventDefault();
    const startX = e.clientX;
    const startY = e.clientY;
    const isText = targetClip.kind === "text";
    const initX = isText ? targetClip.text.x : (targetClip.transform?.x ?? 0);
    const initY = isText ? targetClip.text.y : (targetClip.transform?.y ?? 0);

    const onMove = (ev: MouseEvent) => {
      const dx = (ev.clientX - startX) / Math.max(1, viewW);
      const dy = (ev.clientY - startY) / Math.max(1, viewH);
      const next: Project = {
        ...project,
        clips: project.clips.map((c) => {
          if (c.id !== targetClip.id) return c;
          if (isText) {
            return {
              ...c,
              text: {
                ...c.text,
                x: Math.max(0, Math.min(1, initX + dx)),
                y: Math.max(0, Math.min(1, initY + dy)),
              },
            };
          }
          let nx = initX + dx;
          let ny = initY + dy;
          if (Math.abs(nx) * viewW < 5) nx = 0;
          if (Math.abs(ny) * viewH < 5) ny = 0;
          const tf = { ...(c.transform ?? defaultTransform()), x: nx, y: ny };
          return { ...c, transform: tf };
        }),
      };
      onLiveProject(next);
    };

    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      onCommitProject();
    };

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  // Interactive corner scale drag
  const handleScaleMouseDown = (e: React.MouseEvent) => {
    if (!targetClip || targetClip.kind === "text") return;
    e.stopPropagation();
    e.preventDefault();
    const startX = e.clientX;
    const initScale = targetClip.transform?.scale ?? 1.0;

    const onMove = (ev: MouseEvent) => {
      const delta = (ev.clientX - startX) / Math.max(120, viewW * 0.5);
      const scale = Math.max(0.05, Math.min(8, Math.round((initScale + delta) * 100) / 100));
      const next: Project = {
        ...project,
        clips: project.clips.map((c) => {
          if (c.id !== targetClip.id) return c;
          const tf = { ...(c.transform ?? defaultTransform()), scale };
          return { ...c, transform: tf };
        }),
      };
      onLiveProject(next);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      onCommitProject();
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  const masterLvl = meters ? dbToPercent(meters.master.level) : 0;
  const masterPeak = meters ? dbToPercent(meters.master.peak) : 0;
  const masterClip = meters?.master.clipped ?? false;

  // Compute overlay box for selected transformable clip
  const overlayRect = useMemo(() => {
    if (!targetClip || !targetActive || targetClip.kind === "text" || playing || sourceHover) {
      return null;
    }
    const tf = targetClip.transform ?? defaultTransform();
    const bw = viewW * tf.scale;
    const bh = viewH * tf.scale;
    const bx = viewW * 0.5 + tf.x * viewW - bw * 0.5;
    const by = viewH * 0.5 + tf.y * viewH - bh * 0.5;
    return { x: bx, y: by, w: bw, h: bh };
  }, [targetClip, targetActive, viewW, viewH, playing, sourceHover]);

  const hasVisibleCaptions = Boolean(project.captions && !project.captions.hidden);

  // Drag captions directly inside viewer (`80e92bf`)
  const handleCaptionMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0 || !project.captions || sourceHover) return;
    e.stopPropagation();
    e.preventDefault();
    const startX = e.clientX;
    const startY = e.clientY;
    const style = project.captions.style;
    const align = style.align ?? "center";
    const initX = style.x ?? (align === "left" ? 0.07 : align === "right" ? 0.93 : 0.5);
    const initY = style.y ?? 0.78;

    const onMove = (ev: MouseEvent) => {
      const dx = (ev.clientX - startX) / Math.max(1, viewW);
      const dy = (ev.clientY - startY) / Math.max(1, viewH);
      let nx = Math.max(0.02, Math.min(0.98, initX + dx));
      const ny = Math.max(0.05, Math.min(0.95, initY + dy));
      if (Math.abs(nx - 0.5) < 0.015) nx = 0.5;
      onLiveProject({
        ...project,
        captions: {
          ...project.captions!,
          style: { ...project.captions!.style, x: nx, y: ny },
        },
      });
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      onCommitProject();
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  return (
    <section className={`preview-panel ${fullscreen ? "fullscreen" : ""}`}>
      <div className="preview-viewport-row">
        <div className="preview-stage" ref={stageRef}>
        <div
          className="preview-frame-box"
          style={{
            width: Math.round(viewW),
            height: Math.round(viewH),
            overflow: "hidden",
            cursor: targetClip && targetActive && !sourceHover ? "move" : "default",
          }}
          onMouseDown={handleFrameMouseDown}
        >
          <canvas ref={canvasRef} className="preview-canvas" />

          {/* Draggable caption anchor handle when captions track is visible (`80e92bf`) */}
          {hasVisibleCaptions && !playing && !sourceHover && (
            <div
              onMouseDown={handleCaptionMouseDown}
              title="Drag to reposition captions"
              style={{
                position: "absolute",
                left: `${((project.captions!.style.x ?? (project.captions!.style.align === "left" ? 0.07 : project.captions!.style.align === "right" ? 0.93 : 0.5)) * 100).toFixed(2)}%`,
                top: `${(project.captions!.style.y * 100).toFixed(2)}%`,
                transform: "translate(-50%, -50%)",
                padding: "3px 8px",
                borderRadius: 5,
                border: "1px dashed rgba(242, 214, 64, 0.72)",
                background: "rgba(0, 0, 0, 0.25)",
                color: "rgba(255,255,255,0.85)",
                fontSize: 10,
                cursor: "grab",
                userSelect: "none",
              }}
            >
              Captions
            </div>
          )}

          {/* Transform selection bounding box & corner scale handle */}
          {overlayRect && (
            <div
              className="transform-box-overlay"
              style={{
                left: overlayRect.x,
                top: overlayRect.y,
                width: overlayRect.w,
                height: overlayRect.h,
              }}
            >
              <div
                className="transform-handle"
                style={{ right: -5, bottom: -5 }}
                onMouseDown={handleScaleMouseDown}
                title="Drag to scale"
              />
            </div>
          )}

          {/* Mask outline when selected clip has an active mask */}
          {targetClip && targetActive && targetClip.mask?.on && !playing && !sourceHover && (
            <div
              style={{
                position: "absolute",
                left: `${(targetClip.mask.x - targetClip.mask.width / 2) * 100}%`,
                top: `${(targetClip.mask.y - targetClip.mask.height / 2) * 100}%`,
                width: `${targetClip.mask.width * 100}%`,
                height: `${targetClip.mask.height * 100}%`,
                border: "1.5px dashed rgba(255,255,255,0.85)",
                borderRadius: `${targetClip.mask.corners}%`,
                transform: `rotate(${targetClip.mask.rotation}deg)`,
                pointerEvents: "none",
              }}
            />
          )}

          {/* Empty viewer prompt */}
          {project.clips.length === 0 && !sourceHover && (
            <div className="empty-viewer-prompt" onClick={onImportMedia}>
              <ImportIcon size={24} />
              <div style={{ fontSize: 13, fontWeight: 500 }}>
                {project.assets.length === 0
                  ? "Import media or drop files to start"
                  : "Double-click media or drag clips onto the timeline"}
              </div>
              <div style={{ fontSize: 11, color: "var(--text-faint)" }}>
                {project.width} × {project.height} · {project.fps} fps
              </div>
            </div>
          )}

          {/* Library hover scrub source preview */}
          {sourceHover && (
            <div className="source-preview-overlay">
              {sourceHover.imageUrl && <img src={sourceHover.imageUrl} alt={sourceHover.asset.name} />}
              <div className="source-preview-tag">
                Source · {sourceHover.asset.name} ·{" "}
                {formatTime(sourceHover.asset.duration * sourceHover.fraction, project.fps, timeStyle)}
              </div>
            </div>
          )}
        </div>
        </div>
        {scopesActive && (
          <VideoScopesPanel traces={sourceHover ? null : scopesData} hdr={project.hdr === true} />
        )}
      </div>

      {/* Transport Bar */}
      <div className="transport-bar">
        <div className="timecode-readout">
          <span className="timecode-now">{formatTime(playhead, project.fps, timeStyle)}</span>
          <span className="timecode-total">/ {formatTime(duration, project.fps, timeStyle)}</span>
        </div>

        <div className="transport-center">
          <button
            className="icon-btn sm"
            onClick={() => onSeek(0)}
            title="Go to Start (Home)"
          >
            <JumpStartIcon size={13} />
          </button>
          <button
            className="icon-btn sm"
            onClick={() => onStep(-1)}
            title="Back One Frame (←)"
          >
            <StepBackIcon size={13} />
          </button>
          <button
            className="play-circle-btn"
            onClick={onTogglePlay}
            title="Play / Pause (Space)"
          >
            {playing ? <PauseIcon size={14} /> : <PlayIcon size={14} style={{ marginLeft: 1 }} />}
          </button>
          <button
            className="icon-btn sm"
            onClick={() => onStep(1)}
            title="Forward One Frame (→)"
          >
            <StepForwardIcon size={13} />
          </button>
          <button
            className="icon-btn sm"
            onClick={() => onSeek(duration)}
            title="Go to End (End)"
          >
            <JumpEndIcon size={13} />
          </button>
        </div>

        <div className="transport-right">
          <button
            className={`icon-btn sm ${loop ? "active" : ""}`}
            onClick={onToggleLoop}
            title="Loop Playback (L)"
          >
            <RepeatIcon size={14} />
          </button>
          {!fullscreen && (
            <button
              className={`icon-btn sm ${showScopes ? "active" : ""}`}
              onClick={() => setShowScopes((v) => !v)}
              title="Video Scopes"
            >
              <ScopesIcon size={14} />
            </button>
          )}

          {/* Master L/R live audio meter */}
          <div className="meter-bars" title={`Master: ${meters ? meters.master.level.toFixed(1) : "-∞"} dBFS`}>
            {[0, 1].map((ch) => (
              <div key={ch} className="meter-col">
                <div
                  className="meter-fill"
                  style={{
                    height: `${ch === 0 ? masterLvl : Math.max(0, masterPeak * 0.94)}%`,
                    background: masterClip
                      ? "#FF4A1C"
                      : masterLvl > 82
                        ? "#F2C14E"
                        : "var(--meter-low)",
                  }}
                />
              </div>
            ))}
          </div>

          <select
            className="zoom-select"
            value={zoom === null ? "fit" : String(zoom)}
            onChange={(e) => setZoom(e.target.value === "fit" ? null : Number(e.target.value))}
            title="Viewer Zoom"
          >
            <option value="fit">Fit</option>
            <option value="0.25">25%</option>
            <option value="0.5">50%</option>
            <option value="1">100%</option>
            <option value="2">200%</option>
          </select>

          <button
            className="icon-btn sm"
            onClick={onToggleFullscreen}
            title="Full Screen Viewer (F)"
          >
            <ExpandIcon size={14} exit={fullscreen} />
          </button>
        </div>
      </div>
    </section>
  );
}
