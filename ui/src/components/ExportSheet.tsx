import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../api";
import {
  projectDuration,
  type ExportCodec,
  type ExportFormat,
  type ExportJobStatus,
  type ExportQuality,
  type ExportSettings,
  type ExportShape,
  type Project,
} from "../types";

type ExportSheetProps = {
  project: Project;
  fcpxmlEnabled: boolean;
  onClose: () => void;
  onToast: (msg: string) => void;
};

function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

function joinOutputPath(folder: string, filename: string, ext: string): string {
  const cleanDir = folder.replace(/[\\/]+$/, "");
  const cleanName = (filename.trim() || "Untitled").replace(/[<>:"/\\|?*]+/g, "_");
  const sep = cleanDir.includes("/") && !cleanDir.includes("\\") ? "/" : "\\";
  return cleanDir ? `${cleanDir}${sep}${cleanName}.${ext}` : `${cleanName}.${ext}`;
}

export function ExportSheet({
  project,
  fcpxmlEnabled,
  onClose,
  onToast,
}: ExportSheetProps) {
  const [filename, setFilename] = useState(project.exportName || "Untitled");
  const [folder, setFolder] = useState(project.exportDir || "");
  const [rangeOnly, setRangeOnly] = useState(
    project.inPoint !== undefined || project.outPoint !== undefined,
  );
  const [format, setFormat] = useState<ExportFormat>("mp4");
  const [height, setHeight] = useState<number | null>(null);
  const [shape, setShape] = useState<ExportShape>("original");
  const [codec, setCodec] = useState<ExportCodec>(project.hdr ? "hevc" : "h264");
  const [quality, setQuality] = useState<ExportQuality>("high");
  const [includeAudio, setIncludeAudio] = useState(true);
  const [loudness, setLoudness] = useState<string>("none");
  const [previewUrl, setPreviewUrl] = useState<string | null>(null);
  const [job, setJob] = useState<ExportJobStatus | null>(null);
  const [startError, setStartError] = useState<string | null>(null);
  const pollRef = useRef<number | null>(null);

  const isRunning = job?.status === "running";

  // Populate real Windows export folder on mount when project doesn't specify one
  useEffect(() => {
    if (project.exportDir) return;
    let alive = true;
    api
      .defaultExportDir()
      .then((dir) => {
        if (alive && dir) setFolder(dir);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [project.exportDir]);

  // Clean up poll interval on unmount
  useEffect(() => {
    return () => {
      if (pollRef.current !== null) {
        window.clearInterval(pollRef.current);
        pollRef.current = null;
      }
    };
  }, []);

  const hasRange = project.inPoint !== undefined || project.outPoint !== undefined;
  const duration = useMemo(() => {
    const full = projectDuration(project);
    if (rangeOnly && hasRange) {
      const a = project.inPoint ?? 0;
      const b = project.outPoint ?? full;
      return Math.max(0, b - a);
    }
    return full;
  }, [project, rangeOnly, hasRange]);

  const outDims = useMemo(() => {
    let w = project.width || 1920;
    let h = project.height || 1080;
    if (shape === "16:9") {
      w = Math.round((h * 16) / 9);
    } else if (shape === "9:16") {
      w = Math.round((h * 9) / 16);
    } else if (shape === "1:1") {
      const s = Math.min(w, h);
      w = s;
      h = s;
    } else if (shape === "4:5") {
      w = Math.round((h * 4) / 5);
    }
    if (height !== null) {
      const scale = height / Math.min(w, h);
      w = Math.round((w * scale) / 2) * 2;
      h = Math.round((h * scale) / 2) * 2;
    }
    w = Math.max(2, Math.round(w / 2) * 2);
    h = Math.max(2, Math.round(h / 2) * 2);
    return { w, h };
  }, [project.width, project.height, shape, height]);

  // Grab a representative still frame from SceneRenderer for the export preview card
  useEffect(() => {
    let alive = true;
    const sampleT = project.inPoint ?? Math.min(0.5, projectDuration(project) * 0.25);
    api.renderProjectFrame(sampleT, 480, 270, false).then((buf) => {
      if (!alive || !buf || buf.byteLength <= 8) return;
      const view = new DataView(buf);
      const w = view.getUint32(0, true);
      const h = view.getUint32(4, true);
      if (w === 0 || h === 0 || buf.byteLength < 8 + w * h * 4) return;
      const c = document.createElement("canvas");
      c.width = w;
      c.height = h;
      const ctx = c.getContext("2d");
      if (!ctx) return;
      const imgData = new ImageData(new Uint8ClampedArray(buf, 8, w * h * 4), w, h);
      ctx.putImageData(imgData, 0, 0);
      setPreviewUrl(c.toDataURL("image/png"));
    });
    return () => {
      alive = false;
    };
  }, [project]);

  const ext = format === "mp4" ? "mp4" : format === "wav" ? "wav" : "fcpxml";

  const chooseFolder = async () => {
    if (isRunning) return;
    const picked = await api.pickFolder();
    if (picked) setFolder(picked);
  };

  const handleStartExport = async () => {
    setStartError(null);
    const outDir = folder || (await api.defaultExportDir().catch(() => ""));
    const fullPath = joinOutputPath(outDir, filename, ext);

    const settings: ExportSettings = {
      format,
      height: format === "mp4" ? height : null,
      codec: project.hdr ? "hevc" : codec,
      quality,
      includeAudio: format === "mp4" ? includeAudio : true,
      loudness:
        format !== "fcpxml" && loudness !== "none" ? Number(loudness) : null,
      shape: format === "mp4" ? shape : "original",
      reframe: [0.5, 0.5],
      rangeOnly: hasRange && rangeOnly,
    };

    try {
      const initial = await api.startExport(settings, fullPath);
      setJob(initial);

      if (pollRef.current !== null) window.clearInterval(pollRef.current);
      pollRef.current = window.setInterval(async () => {
        try {
          const st = await api.exportStatus();
          if (!st) return;
          setJob(st);
          if (st.status !== "running") {
            if (pollRef.current !== null) {
              window.clearInterval(pollRef.current);
              pollRef.current = null;
            }
            if (st.status === "done") {
              const sizeLabel = st.fileBytes ? ` · ${formatBytes(st.fileBytes)}` : "";
              const encLabel = st.encoder ? ` (${st.encoder})` : "";
              const lufsLabel =
                st.loudness && Number.isFinite(st.loudness.lufs) && st.loudness.lufs > -69
                  ? ` · ${st.loudness.lufs.toFixed(1)} LUFS`
                  : "";
              onToast(`Exported ${filename || "Untitled"}.${ext}${encLabel}${sizeLabel}${lufsLabel}`);
            } else if (st.status === "cancelled") {
              onToast("Export cancelled");
            }
          }
        } catch {
          // transient IPC error — retry on next tick
        }
      }, 150);
    } catch (e) {
      setStartError(String(e));
    }
  };

  const handleCancel = async () => {
    if (isRunning) {
      await api.cancelExport().catch(() => {});
    } else {
      onClose();
    }
  };

  const pct = Math.round((job?.progress ?? 0) * 100);

  return (
    <div className="modal-backdrop" onMouseDown={() => !isRunning && onClose()}>
      <div
        className="modal-card"
        style={{ width: 736, padding: "20px 24px 22px" }}
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div style={{ fontSize: 16, fontWeight: 600, marginBottom: 16 }}>Export</div>

        <div style={{ display: "grid", gridTemplateColumns: "284px 1px 1fr", gap: 20, marginBottom: 18 }}>
          {/* Left Form Column */}
          <div style={{ display: "flex", flexDirection: "column", gap: 9, opacity: isRunning ? 0.65 : 1 }}>
            <Row label="Filename">
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  background: "var(--sheet-field)",
                  border: "1px solid var(--sheet-field-stroke)",
                  borderRadius: 7,
                  height: 28,
                  padding: "0 9px",
                }}
              >
                <input
                  type="text"
                  value={filename}
                  disabled={isRunning}
                  onChange={(e) => setFilename(e.target.value)}
                  style={{
                    flex: 1,
                    minWidth: 0,
                    background: "transparent",
                    border: "none",
                    outline: "none",
                    fontSize: 11.5,
                  }}
                />
                <span style={{ color: "var(--sheet-label)", fontSize: 11.5 }}>.{ext}</span>
              </div>
            </Row>

            <Row label="Location">
              <button
                className="field-input"
                disabled={isRunning}
                style={{
                  height: 28,
                  textAlign: "left",
                  cursor: isRunning ? "default" : "pointer",
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                  background: "var(--sheet-field)",
                  borderColor: "var(--sheet-field-stroke)",
                }}
                onClick={chooseFolder}
                title={folder || "Choose folder"}
              >
                {folder || "Desktop"}
              </button>
            </Row>

            {hasRange && (
              <Row label="Range">
                <select
                  className="field-select"
                  disabled={isRunning}
                  value={rangeOnly ? "range" : "whole"}
                  onChange={(e) => setRangeOnly(e.target.value === "range")}
                >
                  <option value="range">In to out</option>
                  <option value="whole">Whole timeline</option>
                </select>
              </Row>
            )}

            <Row label="Format">
              <select
                className="field-select"
                disabled={isRunning}
                value={format}
                onChange={(e) => setFormat(e.target.value as ExportFormat)}
              >
                <option value="mp4">MP4 Video</option>
                <option value="wav">WAV Audio (48 kHz)</option>
                {fcpxmlEnabled && <option value="fcpxml">FCPXML Timeline</option>}
              </select>
            </Row>

            {format === "mp4" && (
              <>
                <Row label="Resolution">
                  <select
                    className="field-select"
                    disabled={isRunning}
                    value={height === null ? "source" : String(height)}
                    onChange={(e) =>
                      setHeight(e.target.value === "source" ? null : Number(e.target.value))
                    }
                  >
                    <option value="source">
                      Source ({project.width} × {project.height})
                    </option>
                    <option value="2160">4K (2160p)</option>
                    <option value="1440">1440p</option>
                    <option value="1080">1080p</option>
                    <option value="720">720p</option>
                  </select>
                </Row>

                <Row label="Shape">
                  <select
                    className="field-select"
                    disabled={isRunning}
                    value={shape}
                    onChange={(e) => setShape(e.target.value as ExportShape)}
                  >
                    <option value="original">Original</option>
                    <option value="16:9">16:9 Landscape</option>
                    <option value="9:16">9:16 Vertical</option>
                    <option value="1:1">1:1 Square</option>
                    <option value="4:5">4:5 Portrait</option>
                  </select>
                </Row>

                <Row label="Codec">
                  <select
                    className="field-select"
                    value={codec}
                    disabled={isRunning || Boolean(project.hdr)}
                    onChange={(e) => setCodec(e.target.value as ExportCodec)}
                  >
                    {project.hdr ? (
                      <option value="hevc">HEVC · HDR (HLG, 10-bit)</option>
                    ) : (
                      <>
                        <option value="h264">H.264 (NVENC / HW)</option>
                        <option value="hevc">HEVC / H.265 (HW)</option>
                      </>
                    )}
                  </select>
                </Row>

                <Row label="Quality">
                  <select
                    className="field-select"
                    disabled={isRunning}
                    value={quality}
                    onChange={(e) => setQuality(e.target.value as ExportQuality)}
                  >
                    <option value="high">High (Master)</option>
                    <option value="web">Web (Compact)</option>
                  </select>
                </Row>

                <Row label="Audio">
                  <label style={{ display: "flex", alignItems: "center", gap: 6, fontSize: 11.5, cursor: "pointer" }}>
                    <input
                      type="checkbox"
                      disabled={isRunning}
                      checked={includeAudio}
                      onChange={(e) => setIncludeAudio(e.target.checked)}
                    />
                    <span>Include AAC audio track</span>
                  </label>
                </Row>
              </>
            )}

            {format !== "fcpxml" && (format !== "mp4" || includeAudio) && (
              <Row label="Loudness">
                <select
                  className="field-select"
                  disabled={isRunning}
                  value={loudness}
                  onChange={(e) => setLoudness(e.target.value)}
                >
                  <option value="none">As mixed</option>
                  <option value="-14">−14 LUFS · web, YouTube</option>
                  <option value="-16">−16 LUFS · podcasts</option>
                  <option value="-23">−23 LUFS · broadcast</option>
                </select>
              </Row>
            )}
          </div>

          {/* Vertical Divider */}
          <div style={{ background: "var(--stroke)" }} />

          {/* Right Preview & Summary Column */}
          <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
            <div
              style={{
                width: "100%",
                aspectRatio: "16 / 9",
                borderRadius: 8,
                background: "#000",
                overflow: "hidden",
                display: "flex",
                alignItems: "center",
                justifyContent: "center",
                border: "1px solid var(--stroke)",
              }}
            >
              {previewUrl ? (
                <img
                  src={previewUrl}
                  alt="Export preview"
                  style={{ width: "100%", height: "100%", objectFit: "contain" }}
                />
              ) : (
                <span style={{ color: "var(--text-faint)", fontSize: 11.5 }}>
                  {project.clips.length === 0 ? "Timeline is empty" : "Preview frame"}
                </span>
              )}
            </div>

            <div style={{ fontSize: 11.5, color: "var(--sheet-label)", lineHeight: 1.7 }}>
              <div style={{ color: "var(--text)", fontWeight: 600 }}>
                {filename || "Untitled"}.{ext}
              </div>
              <div>
                {format === "mp4"
                  ? `${outDims.w} × ${outDims.h} · ${project.fps} fps · ${codec.toUpperCase()} (${quality})`
                  : format === "wav"
                    ? "48 kHz · 16-bit Stereo PCM"
                    : "Final Cut Pro / DaVinci Resolve FCPXML 1.10"}
              </div>
              <div>
                Duration: {duration.toFixed(2)}s
                {loudness !== "none" && format !== "fcpxml" && (format !== "mp4" || includeAudio)
                  ? ` · Target ${loudness} LUFS`
                  : ""}
              </div>
            </div>

            {/* Live export progress / completion card */}
            {job && (
              <div
                style={{
                  background: "var(--sheet-field)",
                  border: "1px solid var(--sheet-field-stroke)",
                  borderRadius: 8,
                  padding: "10px 12px",
                  display: "flex",
                  flexDirection: "column",
                  gap: 6,
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", fontSize: 11.5 }}>
                  <span style={{ fontWeight: 600, color: "var(--text)" }}>
                    {job.status === "running"
                      ? "Exporting…"
                      : job.status === "done"
                        ? "Export Complete"
                        : job.status === "cancelled"
                          ? "Cancelled"
                          : "Export Failed"}
                  </span>
                  <span style={{ color: "var(--sheet-label)", fontVariantNumeric: "tabular-nums" }}>
                    {pct}%
                  </span>
                </div>
                <div
                  style={{
                    height: 6,
                    borderRadius: 99,
                    background: "rgba(255,255,255,0.08)",
                    overflow: "hidden",
                  }}
                >
                  <div
                    style={{
                      width: `${pct}%`,
                      height: "100%",
                      background:
                        job.status === "failed"
                          ? "#F0503C"
                          : job.status === "done"
                            ? "#6CC08B"
                            : "var(--accent)",
                      transition: "width 120ms linear",
                    }}
                  />
                </div>
                {job.status === "done" && (
                  <div style={{ fontSize: 11, color: "var(--sheet-label)", lineHeight: 1.5 }}>
                    <div>
                      {job.encoder ? `Encoder: ${job.encoder}` : "Done"}
                      {job.fileBytes ? ` · ${formatBytes(job.fileBytes)}` : ""}
                    </div>
                    {job.loudness && Number.isFinite(job.loudness.lufs) && job.loudness.lufs > -69 && (
                      <div>
                        Loudness: {job.loudness.lufs.toFixed(1)} LUFS · True Peak{" "}
                        {job.loudness.truePeakDb.toFixed(1)} dBTP
                      </div>
                    )}
                    <div
                      style={{
                        overflow: "hidden",
                        textOverflow: "ellipsis",
                        whiteSpace: "nowrap",
                      }}
                      title={job.outputPath}
                    >
                      {job.outputPath}
                    </div>
                  </div>
                )}
                {job.error && (
                  <div style={{ fontSize: 11, color: "#F0503C", wordBreak: "break-word" }}>
                    {job.error}
                  </div>
                )}
              </div>
            )}

            {startError && (
              <div style={{ fontSize: 11.5, color: "#F0503C", wordBreak: "break-word" }}>
                {startError}
              </div>
            )}
          </div>
        </div>

        {/* Footer */}
        <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
          <button className="pill-btn" onClick={handleCancel}>
            {isRunning ? "Cancel Export" : job?.status === "done" ? "Done" : "Cancel"}
          </button>
          <button
            className="pill-btn prominent"
            disabled={project.clips.length === 0 || isRunning}
            onClick={handleStartExport}
          >
            {isRunning ? `Exporting ${pct}%` : job?.status === "done" ? "Export Again" : "Export"}
          </button>
        </div>
      </div>
    </div>
  );
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div style={{ display: "grid", gridTemplateColumns: "78px 1fr", alignItems: "center", gap: 10 }}>
      <span style={{ fontSize: 11.5, color: "var(--sheet-label)" }}>{label}</span>
      {children}
    </div>
  );
}
