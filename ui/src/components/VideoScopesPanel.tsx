import { useEffect, useRef } from "react";

const SIDE = 256;
const PLANE = SIDE * SIDE;

function vectorscopeTarget(r: number, g: number, b: number, hdr: boolean): { x: number; y: number } {
  const wr = hdr ? 67 : 54;
  const wb = hdr ? 15 : 19;
  const y = (wr * r + (256 - wr - wb) * g + wb * b) >> 8;
  const col = Math.max(0, Math.min(255, 128 + Math.trunc(((b - y) * 128) / (256 - wb))));
  const row = Math.max(0, Math.min(255, 127 - Math.trunc(((r - y) * 128) / (256 - wr))));
  return { x: col / 255, y: row / 255 };
}

type ScopeCardProps = {
  title: string;
  help: string;
  planeOffset: number;
  traces: Uint8Array | null;
  paradeTint?: boolean;
  round?: boolean;
  hdr: boolean;
};

function ScopeCard({ title, help, planeOffset, traces, paradeTint, round, hdr }: ScopeCardProps) {
  const boxRef = useRef<HTMLDivElement>(null);
  const traceCanvasRef = useRef<HTMLCanvasElement>(null);
  const gridCanvasRef = useRef<HTMLCanvasElement>(null);

  // Draw the 256x256 grayscale trace (tinted in 3 thirds for RGB Parade)
  useEffect(() => {
    const canvas = traceCanvasRef.current;
    if (!canvas) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;

    if (!traces || traces.length < planeOffset + PLANE) {
      ctx.fillStyle = "#000";
      ctx.fillRect(0, 0, SIDE, SIDE);
      return;
    }

    const img = ctx.createImageData(SIDE, SIDE);
    const dst = img.data;
    for (let y = 0; y < SIDE; y++) {
      const rowBase = y * SIDE;
      for (let x = 0; x < SIDE; x++) {
        const v = traces[planeOffset + rowBase + x];
        const o = (rowBase + x) * 4;
        if (paradeTint) {
          if (x < 85) {
            // #FF6B6B
            dst[o] = v;
            dst[o + 1] = (v * 0x6b) >> 8;
            dst[o + 2] = (v * 0x6b) >> 8;
          } else if (x < 170) {
            // #5FD38A
            dst[o] = (v * 0x5f) >> 8;
            dst[o + 1] = (v * 0xd3) >> 8;
            dst[o + 2] = (v * 0x8a) >> 8;
          } else {
            // #6FA8FF
            dst[o] = (v * 0x6f) >> 8;
            dst[o + 1] = (v * 0xa8) >> 8;
            dst[o + 2] = v;
          }
        } else {
          dst[o] = v;
          dst[o + 1] = v;
          dst[o + 2] = v;
        }
        dst[o + 3] = 255;
      }
    }
    ctx.putImageData(img, 0, 0);
  }, [traces, planeOffset, paradeTint]);

  // Draw static graticule overlay only when box resizes or HDR mode changes
  useEffect(() => {
    const box = boxRef.current;
    const grid = gridCanvasRef.current;
    if (!box || !grid) return;

    const drawGrid = () => {
      const rect = box.getBoundingClientRect();
      const cssW = Math.max(1, Math.floor(rect.width));
      const cssH = Math.max(1, Math.floor(rect.height));
      const dpr = Math.min(2, window.devicePixelRatio || 1);
      grid.width = Math.round(cssW * dpr);
      grid.height = Math.round(cssH * dpr);
      const ctx = grid.getContext("2d");
      if (!ctx) return;

      ctx.save();
      ctx.scale(dpr, dpr);
      ctx.clearRect(0, 0, cssW, cssH);
      ctx.strokeStyle = "rgba(255, 255, 255, 0.18)";
      ctx.lineWidth = 0.75;
      ctx.fillStyle = "rgba(255, 255, 255, 0.55)";
      ctx.font = "8.5px -apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif";

      if (round) {
        const mx = cssW / 2;
        const my = cssH / 2;
        ctx.beginPath();
        ctx.ellipse(mx, my, Math.max(1, mx - 0.5), Math.max(1, my - 0.5), 0, 0, Math.PI * 2);
        ctx.moveTo(mx, 0);
        ctx.lineTo(mx, cssH);
        ctx.moveTo(0, my);
        ctx.lineTo(cssW, my);
        // Skin tone line: 123 deg round from the right
        ctx.moveTo(mx, my);
        ctx.lineTo(mx * (1 - 0.545), my * (1 - 0.839));
        ctx.stroke();

        ctx.textAlign = "center";
        ctx.textBaseline = "middle";
        const targets: [string, number, number, number][] = [
          ["R", 191, 0, 0],
          ["M", 191, 0, 191],
          ["B", 0, 0, 191],
          ["C", 0, 191, 191],
          ["G", 0, 191, 0],
          ["Y", 191, 191, 0],
        ];
        for (const [name, r, g, b] of targets) {
          const t = vectorscopeTarget(r, g, b, hdr);
          ctx.fillText(name, t.x * cssW, t.y * cssH);
        }
      } else {
        ctx.beginPath();
        for (let i = 0; i <= 4; i++) {
          const y = 0.5 + (i * (cssH - 1)) / 4;
          ctx.moveTo(0, y);
          ctx.lineTo(cssW, y);
        }
        ctx.stroke();
        ctx.textAlign = "left";
        ctx.textBaseline = "top";
        ctx.fillText("100", 3, 2);
        ctx.textBaseline = "bottom";
        ctx.fillText("0", 3, cssH - 2);
      }
      ctx.restore();
    };

    drawGrid();
    const ro = new ResizeObserver(drawGrid);
    ro.observe(box);
    return () => ro.disconnect();
  }, [round, hdr]);

  return (
    <div className="scope-card" title={help}>
      <div className="scope-card-title">{title}</div>
      <div className={`scope-card-stage ${round ? "round" : ""}`}>
        <div className="scope-canvas-box" ref={boxRef}>
          <canvas ref={traceCanvasRef} width={SIDE} height={SIDE} className="scope-trace-canvas" />
          <canvas ref={gridCanvasRef} className="scope-grid-canvas" />
        </div>
      </div>
    </div>
  );
}

type VideoScopesPanelProps = {
  traces: Uint8Array | null;
  hdr: boolean;
};

export function VideoScopesPanel({ traces, hdr }: VideoScopesPanelProps) {
  return (
    <aside className="video-scopes-panel">
      <ScopeCard
        title="Waveform"
        help="Brightness across the picture, from black (0) to white (100)"
        planeOffset={0}
        traces={traces}
        hdr={hdr}
      />
      <ScopeCard
        title="RGB Parade"
        help="Red, green and blue across the picture. Uneven channels show a colour cast"
        planeOffset={PLANE}
        traces={traces}
        paradeTint
        hdr={hdr}
      />
      <ScopeCard
        title="Vectorscope"
        help="Hue by direction, saturation by distance from the middle. Skin tones fall along the diagonal line"
        planeOffset={PLANE * 2}
        traces={traces}
        round
        hdr={hdr}
      />
    </aside>
  );
}
