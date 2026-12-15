import React, { useEffect, useState } from "react";

export interface RadialSectorAction {
  id: string;
  label: string;
  sub: string;
  run: () => void;
}

interface RadialMenuProps {
  open: boolean;
  actions: RadialSectorAction[];
  onClose: () => void;
}

function sectorPath(
  cx: number,
  cy: number,
  innerR: number,
  outerR: number,
  startDeg: number,
  endDeg: number
): string {
  const rad = (d: number) => (d * Math.PI) / 180;
  const x1 = cx + outerR * Math.cos(rad(startDeg));
  const y1 = cy + outerR * Math.sin(rad(startDeg));
  const x2 = cx + outerR * Math.cos(rad(endDeg));
  const y2 = cy + outerR * Math.sin(rad(endDeg));
  const x3 = cx + innerR * Math.cos(rad(endDeg));
  const y3 = cy + innerR * Math.sin(rad(endDeg));
  const x4 = cx + innerR * Math.cos(rad(startDeg));
  const y4 = cy + innerR * Math.sin(rad(startDeg));
  const largeArc = endDeg - startDeg > 180 ? 1 : 0;
  return [
    `M ${x1.toFixed(1)} ${y1.toFixed(1)}`,
    `A ${outerR} ${outerR} 0 ${largeArc} 1 ${x2.toFixed(1)} ${y2.toFixed(1)}`,
    `L ${x3.toFixed(1)} ${y3.toFixed(1)}`,
    `A ${innerR} ${innerR} 0 ${largeArc} 0 ${x4.toFixed(1)} ${y4.toFixed(1)}`,
    "Z",
  ].join(" ");
}

export const RadialMenu: React.FC<RadialMenuProps> = ({
  open,
  actions,
  onClose,
}) => {
  const [selectedIdx, setSelectedIdx] = useState(0);

  useEffect(() => {
    if (open) {
      setSelectedIdx(0);
    }
  }, [open]);

  useEffect(() => {
    if (!open || actions.length === 0) return;

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        onClose();
        return;
      }

      // Direct 1-8 sector selection
      if (e.key >= "1" && e.key <= "9" && !e.ctrlKey && !e.altKey && !e.metaKey) {
        const idx = Number(e.key) - 1;
        if (idx >= 0 && idx < actions.length) {
          e.preventDefault();
          const chosen = actions[idx];
          onClose();
          chosen.run();
        }
        return;
      }

      if (e.key === "ArrowRight" || e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIdx((i) => (i + 1) % actions.length);
        return;
      }

      if (e.key === "ArrowLeft" || e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIdx((i) => (i - 1 + actions.length) % actions.length);
        return;
      }

      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        const chosen = actions[selectedIdx];
        if (chosen) {
          onClose();
          chosen.run();
        }
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [actions, onClose, open, selectedIdx]);

  if (!open) return null;

  const count = Math.max(1, actions.length);
  const size = 376;
  const cx = size / 2;
  const cy = size / 2;
  const innerR = 58;
  const outerR = 172;
  const slice = 360 / count;
  const gap = 3;

  return (
    <div
      className="jv-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="径向战术轮盘（1-8 或方向键选择）"
      onClick={onClose}
    >
      <div
        className="jv-radial-stage"
        style={{ width: size, height: size }}
        onClick={(e) => e.stopPropagation()}
      >
        <svg
          className="jv-radial-svg"
          viewBox={`0 0 ${size} ${size}`}
          style={{ width: size, height: size }}
        >
          {actions.map((action, idx) => {
            // Align sector 0 cleanly to true North (-90 deg), proceeding clockwise
            const centerDeg = -90 + idx * slice;
            const start = centerDeg - slice / 2 + gap / 2;
            const end = centerDeg + slice / 2 - gap / 2;
            const midRad = (centerDeg * Math.PI) / 180;
            const labelR = (innerR + outerR) / 2 + 4;
            const keyR = innerR + 16;
            const lx = cx + labelR * Math.cos(midRad);
            const ly = cy + labelR * Math.sin(midRad);
            const kx = cx + keyR * Math.cos(midRad);
            const ky = cy + keyR * Math.sin(midRad);
            const isSelected = idx === selectedIdx;

            return (
              <g
                key={action.id}
                role="button"
                tabIndex={0}
                aria-label={`${idx + 1}. ${action.label}`}
                onMouseEnter={() => setSelectedIdx(idx)}
                onClick={() => {
                  onClose();
                  action.run();
                }}
              >
                <path
                  className={`jv-radial-sector ${isSelected ? "selected" : ""}`}
                  d={sectorPath(cx, cy, innerR, outerR, start, end)}
                />
                <text className="jv-radial-key" x={kx} y={ky}>
                  {idx + 1}
                </text>
                <text className="jv-radial-label" x={lx} y={ly - 6}>
                  {action.label}
                </text>
                <text className="jv-radial-sub" x={lx} y={ly + 10}>
                  {action.sub}
                </text>
              </g>
            );
          })}

          <circle
            cx={cx}
            cy={cy}
            r={46}
            fill="var(--jv-surface-solid)"
            stroke="var(--jv-red)"
            strokeWidth="1.5"
            style={{ cursor: "pointer" }}
            onClick={onClose}
          />
          <text className="jv-radial-label" x={cx} y={cy - 6}>
            JARVIS
          </text>
          <text className="jv-radial-sub" x={cx} y={cy + 10}>
            1-8 / ESC
          </text>
        </svg>
      </div>
    </div>
  );
};
