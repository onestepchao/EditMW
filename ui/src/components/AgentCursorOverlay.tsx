import { useEffect, useState } from "react";

export type LiveAgentCursor = {
  id: string;
  agent: string;
  color: string;
  label: string;
  timeSec?: number | null;
  track?: string | null;
  seenAtMs: number;
};

type AgentCursorOverlayProps = {
  cursors: LiveAgentCursor[];
  pps: number;
  scrollX: number;
  timelineHeight: number;
};

/**
 * Floating pointer-events-none AI Cursor overlay (port of `AgentPresence.swift` + `MagicShow`).
 * Renders the active Codex / Local / Claude cursor directly over the timeline/workspace
 * where the agent just edited, gently bobbing and fading out after 10 seconds of idle.
 */
export function AgentCursorOverlay({
  cursors,
  pps,
  scrollX,
  timelineHeight,
}: AgentCursorOverlayProps) {
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (cursors.length === 0) return;
    const id = window.setInterval(() => setNow(Date.now()), 80);
    return () => window.clearInterval(id);
  }, [cursors.length]);

  const visible = cursors.filter((c) => now - c.seenAtMs < 11_000);
  if (visible.length === 0) return null;

  return (
    <div
      style={{
        position: "fixed",
        inset: 0,
        pointerEvents: "none",
        zIndex: 95,
        overflow: "hidden",
      }}
    >
      {visible.map((c, idx) => {
        const ageSec = (now - c.seenAtMs) / 1000;
        const opacity = ageSec > 9.5 ? Math.max(0, (11 - ageSec) / 1.5) : 1;
        const bob = Math.sin(ageSec * 2.4 + idx) * 2.5;

        // Compute target screen position on the timeline (header ~176px + timeSec * pps - scrollX)
        const baseX =
          c.timeSec !== undefined && c.timeSec !== null
            ? Math.max(210, Math.min(window.innerWidth - 220, 196 + c.timeSec * pps - scrollX))
            : Math.round(window.innerWidth * 0.52 + idx * 36);
        const trackOffset = c.track?.startsWith("V2")
          ? 76
          : c.track?.startsWith("A")
            ? 192
            : 128;
        const baseY = Math.max(
          90,
          Math.min(
            window.innerHeight - 56,
            window.innerHeight - timelineHeight + trackOffset,
          ),
        );

        return (
          <div
            key={c.id}
            style={{
              position: "absolute",
              left: baseX,
              top: baseY + bob,
              opacity,
              transition: "left 280ms cubic-bezier(0.22, 1, 0.36, 1), top 280ms cubic-bezier(0.22, 1, 0.36, 1)",
              display: "flex",
              alignItems: "flex-start",
              gap: 3,
              filter: "drop-shadow(0 3px 8px rgba(0,0,0,0.55))",
            }}
          >
            {/* Classic crisp vector pointer in agent's signature color */}
            <svg width="18" height="22" viewBox="0 0 18 22" fill="none">
              <path
                d="M2 2L15 11.5L9.2 12.6L11.8 19.2L9.2 20.3L6.6 13.7L2.5 17.5L2 2Z"
                fill={c.color}
                stroke="#FFFFFF"
                strokeWidth="1.5"
                strokeLinejoin="round"
              />
            </svg>
            {/* Agent Name + Action Pill */}
            <div
              style={{
                marginTop: 14,
                display: "inline-flex",
                alignItems: "center",
                gap: 6,
                background: c.color,
                color: "#FFFFFF",
                borderRadius: 6,
                padding: "3px 8px",
                fontSize: 11,
                fontWeight: 600,
                whiteSpace: "nowrap",
              }}
            >
              <span>{c.agent}</span>
              {c.label && (
                <span
                  style={{
                    fontWeight: 450,
                    opacity: 0.9,
                    borderLeft: "1px solid rgba(255,255,255,0.32)",
                    paddingLeft: 6,
                    maxWidth: 180,
                    overflow: "hidden",
                    textOverflow: "ellipsis",
                  }}
                >
                  {c.label}
                </span>
              )}
            </div>
          </div>
        );
      })}
    </div>
  );
}
