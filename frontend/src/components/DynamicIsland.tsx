import React, { useEffect, useRef, useState } from "react";
import { ChevronDown } from "lucide-react";
import { BridgeMode } from "../lib/ipc";
import { COCKPIT_MODULES, CockpitPage } from "../lib/navigation";
import { CoreActivityState, ThemeGrade } from "../types/protocol";

export type { CockpitPage };

interface DynamicIslandProps {
  visible: boolean;
  activePage: CockpitPage;
  bridgeMode: BridgeMode;
  activityState: CoreActivityState;
  cpuPct: number;
  memPct: number;
  theme: ThemeGrade;
  forceCollapse?: boolean;
  onSelectPage: (page: CockpitPage) => void;
}

export const STATE_LABEL: Record<CoreActivityState, string> = {
  idle: "核心待机",
  scanning: "深度扫描中",
  cleaning: "执行清理中",
  auditing: "全机体检中",
  tuning: "设备调优中",
  gaming: "游戏守护中",
  ai_thinking: "AI 推理中",
  voice_listening: "声纹监听中",
  voice_speaking: "语音播报中",
  alert: "高负载警戒",
};

export const GRADE_LABEL_ZH: Record<ThemeGrade, string> = {
  obsidian: "极夜纯黑",
  paper: "灰纸白",
};

export function loadStatus(state: CoreActivityState, cpuPct: number, memPct: number) {
  const cpuHigh = cpuPct >= 85;
  const memoryHigh = memPct >= 90;
  return { cpuHigh, memoryHigh, alert: state === "alert" || cpuHigh || memoryHigh };
}

export const DynamicIsland: React.FC<DynamicIslandProps> = ({
  visible,
  activePage,
  bridgeMode,
  activityState,
  cpuPct,
  memPct,
  theme,
  forceCollapse = false,
  onSelectPage,
}) => {
  const [expanded, setExpanded] = useState(false);
  const wrapRef = useRef<HTMLDivElement | null>(null);

  // Mutual exclusion: collapse immediately whenever another global overlay opens
  useEffect(() => {
    if (forceCollapse || !visible) {
      setExpanded(false);
    }
  }, [forceCollapse, visible]);

  // Click outside or press Esc to collapse drawer
  useEffect(() => {
    if (!expanded) return;

    const onPointerDown = (e: PointerEvent) => {
      if (wrapRef.current && !wrapRef.current.contains(e.target as Node)) {
        setExpanded(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setExpanded(false);
      }
    };

    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [expanded]);

  if (!visible) return null;

  const { alert, cpuHigh, memoryHigh } = loadStatus(activityState, cpuPct, memPct);
  const label = STATE_LABEL[alert ? "alert" : activityState];

  return (
    <div ref={wrapRef} className="jv-island-wrap">
      <button
        type="button"
        className={`jv-island state-${alert ? "alert" : activityState}`}
        aria-expanded={expanded}
        aria-label={`顶部灵动岛，${label}，CPU ${cpuPct.toFixed(0)}%，内存 ${memPct.toFixed(0)}%，${GRADE_LABEL_ZH[theme]}，快速切换页面`}
        onClick={() => setExpanded((v) => !v)}
      >
        <span className={`jv-conn-dot ${alert ? "alert" : bridgeMode}`} aria-hidden="true" />
        <span className="jv-island-state">
          {!alert && (activityState === "ai_thinking" ||
            activityState === "voice_listening" ||
            activityState === "voice_speaking" ||
            activityState === "gaming") && (
            <span className={`jv-island-sig ${activityState}`} aria-hidden="true">
              <i />
              <i />
              <i />
              <i />
            </span>
          )}
          {label}
        </span>
        <span className="jv-island-sep" />
        <span className="jv-island-metric">
          CPU <b className={cpuHigh ? "hot" : ""}>{cpuPct.toFixed(0)}%</b>
        </span>
        <span className="jv-island-metric">
          MEM <b className={memoryHigh ? "hot" : ""}>{memPct.toFixed(0)}%</b>
        </span>
        <span className="jv-island-sep jv-island-grade-sep" />
        <span className="jv-island-metric jv-island-grade">
          {GRADE_LABEL_ZH[theme]} <span>{theme.toUpperCase()}</span>
        </span>
        <ChevronDown size={13} aria-hidden="true" />
      </button>

      {expanded && (
        <div className="jv-island-drawer" role="tablist" aria-label="灵动岛快速页面切换">
          {COCKPIT_MODULES.map((mod) => (
            <button
              key={mod.id}
              type="button"
              role="tab"
              aria-selected={activePage === mod.id}
              className={`jv-island-tab ${activePage === mod.id ? "active" : ""}`}
              title={`${mod.code} ${mod.label} (${mod.shortcut})`}
              onClick={() => {
                onSelectPage(mod.id);
                setExpanded(false);
              }}
            >
              {mod.shortLabel}
            </button>
          ))}
        </div>
      )}
    </div>
  );
};
