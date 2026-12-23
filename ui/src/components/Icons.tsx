// Exact SVG ports of Editroom/UI/Theme.swift LineIcon, TextFrameIcon, SolidIcon + transport & UI icons.

import type { SVGProps } from "react";

type IconProps = SVGProps<SVGSVGElement> & { size?: number };

const base = (size = 15): SVGProps<SVGSVGElement> => ({
  width: size,
  height: size,
  viewBox: "0 0 16 16",
  fill: "none",
  stroke: "currentColor",
  strokeWidth: 1.3,
  strokeLinecap: "round",
  strokeLinejoin: "round",
});

export function CursorIcon({ size = 15, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M3 2 L13 8.2 L8.6 9.1 L11.1 13.5 L9.5 14.4 L7 10 L3.6 12 Z" />
    </svg>
  );
}

export function ScissorsIcon({ size = 15, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <circle cx="4" cy="12" r="2.3" />
      <circle cx="12" cy="12" r="2.3" />
      <path d="M5.6 10.4 L13 2 M10.4 10.4 L3 2" />
    </svg>
  );
}

export function TextFrameIcon({ size = 15, ...rest }: IconProps) {
  return (
    <svg {...base(size)} viewBox="0 0 17 13" {...rest}>
      <rect x="0.8" y="0.8" width="15.4" height="11.4" rx="2.2" />
      <path d="M5 4 H12 M8.5 4 V9.5" />
    </svg>
  );
}

export function SolidIcon({ size = 15, ...rest }: IconProps) {
  return (
    <svg {...base(size)} viewBox="0 0 17 13" {...rest}>
      <rect x="0.8" y="0.8" width="15.4" height="11.4" rx="2.2" />
      <rect x="3.1" y="3.1" width="10.8" height="6.8" rx="1" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function ImportIcon({ size = 15, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M8 1.5 V10 M5 7 L8 10 L11 7 M3 9.5 V12.5 Q3 14 4.5 14 H11.5 Q13 14 13 12.5 V9.5" />
    </svg>
  );
}

export function EyeIcon({ size = 14, off = false, ...rest }: IconProps & { off?: boolean }) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M1.5 8 Q8 1 14.5 8 Q8 15 1.5 8 Z" />
      <circle cx="8" cy="8" r="2" />
      {off && <path d="M2.5 13.5 L13.5 2.5" />}
    </svg>
  );
}

export function LockIcon({ size = 14, locked = true, ...rest }: IconProps & { locked?: boolean }) {
  return (
    <svg {...base(size)} {...rest}>
      <rect x="3" y="7" width="10" height="7.5" rx="1.5" />
      {locked ? (
        <path d="M5.2 7 V5 A2.8 2.8 0 0 1 10.8 5 V7" />
      ) : (
        <path d="M5.2 7 V5 A2.8 2.8 0 0 1 10.8 4.2" />
      )}
    </svg>
  );
}

export function RepeatIcon({ size = 15, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M2 7 V6 Q2 3.5 4.5 3.5 H13 M11 1.5 L13 3.5 L11 5.5" />
      <path d="M14 9 V10 Q14 12.5 11.5 12.5 H3 M5 14.5 L3 12.5 L5 10.5" />
    </svg>
  );
}

export function ScopesIcon({ size = 15, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M1.5 13.5 H14.5" />
      <circle cx="3" cy="9.2" r="0.85" fill="currentColor" stroke="none" />
      <circle cx="6.4" cy="5" r="0.85" fill="currentColor" stroke="none" />
      <circle cx="9.6" cy="8" r="0.85" fill="currentColor" stroke="none" />
      <circle cx="13" cy="3.6" r="0.85" fill="currentColor" stroke="none" />
    </svg>
  );
}

export function FitHorizontalIcon({ size = 15, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M1.5 8 H14.5 M4.5 5 L1.5 8 L4.5 11 M11.5 5 L14.5 8 L11.5 11" />
    </svg>
  );
}

export function ExpandIcon({ size = 15, exit = false, ...rest }: IconProps & { exit?: boolean }) {
  return (
    <svg {...base(size)} {...rest}>
      {exit ? (
        <>
          <path d="M6.5 2.5 V6.5 H2.5 M2 2 L6.5 6.5" />
          <path d="M9.5 13.5 V9.5 H13.5 M14 14 L9.5 9.5" />
        </>
      ) : (
        <>
          <path d="M2 6 V2 H6 M2 2 L6.5 6.5" />
          <path d="M14 10 V14 H10 M14 14 L9.5 9.5" />
        </>
      )}
    </svg>
  );
}

export function SearchIcon({ size = 13, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <circle cx="7" cy="7" r="4.5" />
      <path d="M10.4 10.4 L14 14" />
    </svg>
  );
}

export function SparklesIcon({ size = 13, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M8 1.5 L9.4 5.6 L13.5 7 L9.4 8.4 L8 12.5 L6.6 8.4 L2.5 7 L6.6 5.6 Z" />
      <path d="M12.5 11 L13.1 12.6 L14.7 13.2 L13.1 13.8 L12.5 15.4 L11.9 13.8 L10.3 13.2 L11.9 12.6 Z" />
    </svg>
  );
}

export function SettingsIcon({ size = 15, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <circle cx="8" cy="8" r="2.4" />
      <path d="M8 1.8 V3.3 M8 12.7 V14.2 M1.8 8 H3.3 M12.7 8 H14.2 M3.6 3.6 L4.7 4.7 M11.3 11.3 L12.4 12.4 M12.4 3.6 L11.3 4.7 M4.7 11.3 L3.6 12.4" />
    </svg>
  );
}

export function PlayIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" {...rest}>
      <path d="M4.5 2.8 L13.2 8 L4.5 13.2 Z" />
    </svg>
  );
}

export function PauseIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" {...rest}>
      <rect x="4" y="3" width="2.8" height="10" rx="0.8" />
      <rect x="9.2" y="3" width="2.8" height="10" rx="0.8" />
    </svg>
  );
}

export function StepBackIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" {...rest}>
      <rect x="3" y="3.5" width="1.6" height="9" rx="0.6" />
      <path d="M12.5 3.6 L5.6 8 L12.5 12.4 Z" />
    </svg>
  );
}

export function StepForwardIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" {...rest}>
      <rect x="11.4" y="3.5" width="1.6" height="9" rx="0.6" />
      <path d="M3.5 3.6 L10.4 8 L3.5 12.4 Z" />
    </svg>
  );
}

export function JumpStartIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" {...rest}>
      <rect x="2.5" y="3.5" width="1.5" height="9" rx="0.6" />
      <path d="M8.5 3.8 L4.2 8 L8.5 12.2 Z M13.5 3.8 L9.2 8 L13.5 12.2 Z" />
    </svg>
  );
}

export function JumpEndIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" {...rest}>
      <rect x="12" y="3.5" width="1.5" height="9" rx="0.6" />
      <path d="M2.5 3.8 L6.8 8 L2.5 12.2 Z M7.5 3.8 L11.8 8 L7.5 12.2 Z" />
    </svg>
  );
}

export function PlusIcon({ size = 13, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M8 3 V13 M3 8 H13" />
    </svg>
  );
}

export function CloseIcon({ size = 10, ...rest }: IconProps) {
  return (
    <svg {...base(size)} strokeWidth={1.7} {...rest}>
      <path d="M3.5 3.5 L12.5 12.5 M12.5 3.5 L3.5 12.5" />
    </svg>
  );
}

export function UndoIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M5.5 4 L2.5 7 L5.5 10 M3 7 H10.5 A3 3 0 0 1 10.5 13 H7" />
    </svg>
  );
}

export function RedoIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M10.5 4 L13.5 7 L10.5 10 M13 7 H5.5 A3 3 0 0 0 5.5 13 H9" />
    </svg>
  );
}

export function FilmIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <rect x="2" y="3" width="12" height="10" rx="1.5" />
      <path d="M5 3 V13 M11 3 V13 M2 6 H5 M11 6 H14 M2 10 H5 M11 10 H14" />
    </svg>
  );
}

export function WaveformIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg {...base(size)} {...rest}>
      <path d="M2 8 V8 M4.5 5.5 V10.5 M7 3 V13 M9.5 4.5 V11.5 M12 6 V10 M14 8 V8" />
    </svg>
  );
}

export function MoreIcon({ size = 14, ...rest }: IconProps) {
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" fill="currentColor" {...rest}>
      <circle cx="3.5" cy="8" r="1.2" />
      <circle cx="8" cy="8" r="1.2" />
      <circle cx="12.5" cy="8" r="1.2" />
    </svg>
  );
}
