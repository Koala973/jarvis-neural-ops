import React, { useEffect, useRef, useState } from "react";
import { BridgeMode } from "../lib/ipc";
import { soundEngine } from "../lib/sound";

interface BootBriefingProps {
  isMac?: boolean;
  visible: boolean;
  bridgeMode: BridgeMode;
  glassCoreEnabled: boolean;
  uiSounds: boolean;
  voiceAnnouncer: boolean;
  onFinish: () => void;
}

const STEPS = [
  "01 COCKPIT    // 3D 活体莫比乌斯粒子核心与纯黑/纸白双档引擎",
  "02 AI CORTEX  // 独立神经中枢、审批式工具链与双路语音",
  "03 FORENSICS  // 六维并行系统体检与 Windows 蓝屏溯源",
  "04 CLEANER    // 17 类规则并发扫描与安全回收隔离",
  "05 TUNER      // 电源方案、内存释放、启动项与场景调优",
  "06 GAME GUARD // CPU 拓扑调度与反作弊零注入护盾",
  "07 LEDGER     // 原子化安全账本与检查点逆序回滚",
  "08 OPTICS     // 本机 Named Pipe 鉴权桥接与权限核验",
];

const STEP_INTERVAL_MS = 280;
const HOLD_AFTER_LAST_MS = 480;

export const BootBriefing: React.FC<BootBriefingProps> = ({
  isMac = false,
  visible,
  bridgeMode,
  glassCoreEnabled,
  uiSounds,
  voiceAnnouncer,
  onFinish,
}) => {
  const [stepCount, setStepCount] = useState(1);
  // Read the sound switch at tick time so toggling it mid-briefing takes effect.
  const soundsRef = useRef(uiSounds);
  soundsRef.current = uiSounds;
  // Keep the timeline independent of parent re-renders (telemetry ticks every second).
  const finishRef = useRef(onFinish);
  finishRef.current = onFinish;

  useEffect(() => {
    if (!visible) return;
    setStepCount(1);
    if (soundsRef.current) soundEngine.playBootTick(0);
    const timers: number[] = [];
    for (let i = 1; i < STEPS.length; i += 1) {
      timers.push(
        window.setTimeout(() => {
          setStepCount(i + 1);
          if (soundsRef.current) soundEngine.playBootTick(i, i === STEPS.length - 1);
        }, i * STEP_INTERVAL_MS)
      );
    }
    timers.push(
      window.setTimeout(
        () => finishRef.current(),
        (STEPS.length - 1) * STEP_INTERVAL_MS + HOLD_AFTER_LAST_MS
      )
    );
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" || e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        finishRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      timers.forEach((t) => window.clearTimeout(t));
      window.removeEventListener("keydown", onKey);
    };
  }, [visible]);

  if (!visible) return null;

  const statusTag = (idx: number): string => {
    if (idx === 0) return glassCoreEnabled ? "WEBGL2" : "0 GPU";
    if (idx === 1) return voiceAnnouncer ? "VOICE ON" : bridgeMode === "online" ? "ARMED" : "DEMO";
    if (idx === 5) return bridgeMode === "online" ? "ARMED" : "DEMO ENGINE";
    if (idx === 7) {
      return bridgeMode === "online"
        ? "LINKED"
        : bridgeMode === "bridge_only"
          ? "DAEMON OFFLINE"
          : "DEMO MODE";
    }
    return "OK";
  };

  return (
    <div className="jv-boot" role="dialog" aria-label="开机战术简报">
      <div className="jv-boot-scanline" aria-hidden="true" />
      <div className="jv-boot-box">
        <div className="jv-mono-chip">
          <span className="jv-chip-dot" />
          <span>SYSTEM BOOT BRIEFING // NEURAL OPS</span>
        </div>
        <div className="jv-boot-title">JARVIS // NEURAL OPS</div>

        <div className="jv-boot-checks">
          {STEPS.map((line, idx) => {
            const displayLine =
              isMac && idx === 2
                ? "03 FORENSICS  // 六维并行系统体检与 macOS 诊断日志溯源"
                : isMac && idx === 7
                  ? "08 OPTICS     // 本机 Unix Socket 鉴权桥接与权限核验"
                  : line;
            const ready = idx < stepCount;
            return (
              <div
                key={line}
                className="jv-boot-row"
                style={{ opacity: ready ? 1 : 0.25 }}
              >
                <span>{displayLine}</span>
                <span className={ready ? "jv-boot-ok" : ""}>
                  {ready ? `[${statusTag(idx)}]` : "[...]"}
                </span>
              </div>
            );
          })}
        </div>

        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            paddingTop: "8px",
            borderTop: "1px solid var(--jv-line)",
          }}
        >
          <span
            className="jv-mono"
            style={{ fontSize: "10.5px", color: "var(--jv-ink-3)" }}
          >
            光学自检进行中 · 约 2.5 秒自动进入驾驶舱
          </span>
          <button
            type="button"
            className="jv-btn jv-btn-outline jv-btn-sm"
            onClick={onFinish}
          >
            跳过 [ESC]
          </button>
        </div>
      </div>
    </div>
  );
};
