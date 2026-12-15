import type React from "react";
import {
  BrainCircuit,
  Gamepad2,
  Gauge,
  ShieldCheck,
  SlidersHorizontal,
  Sparkles,
  Stethoscope,
  Trash2,
} from "lucide-react";

export type CockpitPage =
  | "overview"
  | "ai"
  | "audit"
  | "cleaner"
  | "tuner"
  | "game"
  | "ledger"
  | "settings";

export type CockpitGroupId = "command" | "operations" | "governance";

export interface CockpitModuleDef {
  id: CockpitPage;
  code: string;
  label: string;
  shortLabel: string;
  headerCode: string;
  subtitle: string;
  group: CockpitGroupId;
  shortcut: string;
  keywords: string;
  Icon: React.ComponentType<{ size?: number; strokeWidth?: number }>;
}

export interface CockpitGroupDef {
  id: CockpitGroupId;
  label: string;
  modules: CockpitModuleDef[];
}

export const COCKPIT_MODULES: readonly CockpitModuleDef[] = [
  {
    id: "overview",
    code: "01",
    label: "总览驾驶舱",
    shortLabel: "总览",
    headerCode: "01 // COCKPIT OVERVIEW",
    subtitle: "3D 活体神经核心、全机硬件实时遥测与直连对话中枢",
    group: "command",
    shortcut: "Alt+1",
    keywords: "overview home cockpit 总览 驾驶舱 核心 首页",
    Icon: Gauge,
  },
  {
    id: "ai",
    code: "02",
    label: "AI 神经中枢",
    shortLabel: "AI 中枢",
    headerCode: "02 // NEURAL CORTEX",
    subtitle: "独立模型配置、双路语音交互、实测探针与审批式系统控制",
    group: "command",
    shortcut: "Alt+2",
    keywords: "ai cortex chat assistant voice 神经 中枢 对话 助手 语音 大模型",
    Icon: BrainCircuit,
  },
  {
    id: "audit",
    code: "03",
    label: "体检与排障",
    shortLabel: "体检排障",
    headerCode: "03 // AUDIT & CRASH FORENSICS",
    subtitle: "六维并行系统体检、可逆故障修复与 Windows 蓝屏崩溃溯源",
    group: "operations",
    shortcut: "Alt+3",
    keywords: "audit health check diagnose bsod crash dump 体检 诊断 故障 排查 蓝屏 崩溃",
    Icon: Stethoscope,
  },
  {
    id: "cleaner",
    code: "04",
    label: "深度清理",
    shortLabel: "深度清理",
    headerCode: "04 // DEEP CLEANER",
    subtitle: "17 类外置规则并发扫描、大文件透视与回收站安全隔离清理",
    group: "operations",
    shortcut: "Alt+4",
    keywords: "cleaner junk scan large file 清理 垃圾 大文件 缓存",
    Icon: Trash2,
  },
  {
    id: "tuner",
    code: "05",
    label: "设备调优",
    shortLabel: "设备调优",
    headerCode: "05 // DEVICE TUNER",
    subtitle: "电源计划、内存与 Standby 释放、启动项治理、EcoQoS 压制与场景预设",
    group: "operations",
    shortcut: "Alt+5",
    keywords: "tuner power plan startup ecoqos scene 调优 电源 启动项 进程 场景 内存",
    Icon: SlidersHorizontal,
  },
  {
    id: "game",
    code: "06",
    label: "游戏调度",
    shortLabel: "游戏调度",
    headerCode: "06 // GAME SCHEDULER",
    subtitle: "CPU 拓扑核心分配、每游戏 GPU/FSO 策略、反作弊保护与自动进退场守护",
    group: "operations",
    shortcut: "Alt+6",
    keywords: "game gaming guard cpu affinity topology ccd gpu fso 游戏 调度 守护 核心 显卡",
    Icon: Gamepad2,
  },
  {
    id: "ledger",
    code: "07",
    label: "安全账本",
    shortLabel: "安全账本",
    headerCode: "07 // SAFETY LEDGER",
    subtitle: "原子化变更审计记录、检查点逆序一键回滚与崩溃自愈追踪",
    group: "governance",
    shortcut: "Alt+7",
    keywords: "ledger rollback checkpoint crash 账本 回滚 检查点 崩溃 自愈 审计",
    Icon: ShieldCheck,
  },
  {
    id: "settings",
    code: "08",
    label: "特效与设置",
    shortLabel: "设置",
    headerCode: "08 // OPTICS & SETTINGS",
    subtitle: "纯黑与纸白双档光学色阶、10 项视觉声音开关、环境气象感知与权限/自启管理",
    group: "governance",
    shortcut: "Alt+8",
    keywords: "settings effects theme autostart weather 特效 设置 自启 主题 权限 天气",
    Icon: Sparkles,
  },
];

export const MODULE_BY_ID: Record<CockpitPage, CockpitModuleDef> = COCKPIT_MODULES.reduce(
  (acc, item) => {
    acc[item.id] = item;
    return acc;
  },
  {} as Record<CockpitPage, CockpitModuleDef>
);

export const COCKPIT_GROUPS: readonly CockpitGroupDef[] = [
  {
    id: "command",
    label: "COMMAND · 指挥中枢",
    modules: COCKPIT_MODULES.filter((m) => m.group === "command"),
  },
  {
    id: "operations",
    label: "OPERATIONS · 诊断与调度",
    modules: COCKPIT_MODULES.filter((m) => m.group === "operations"),
  },
  {
    id: "governance",
    label: "GOVERNANCE · 治理与设置",
    modules: COCKPIT_MODULES.filter((m) => m.group === "governance"),
  },
];

export function isCockpitPage(value: string | null): value is CockpitPage {
  return value !== null && Object.prototype.hasOwnProperty.call(MODULE_BY_ID, value);
}
