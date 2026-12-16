import { Switch } from "./Switch";
import { GRADE_LABEL_ZH } from "./DynamicIsland";
import { PageHeader } from "./PageHeader";
import { MODULE_BY_ID } from "../lib/navigation";
import React from "react";
import { Bot, Play, Shield, Sliders, Sparkles } from "lucide-react";
import { formatUptime } from "../lib/format";
import { BridgeMode } from "../lib/ipc";
import {
  AUTOSTART_TASK_NAME,
  CleanDeleteMode,
  DaemonStatus,
  EffectsConfig,
  JarvisConfig,
  ThemeGrade,
} from "../types/protocol";

export interface SettingsPageProps {
  isMac?: boolean;
  config: JarvisConfig;
  status: DaemonStatus;
  bridgeMode: BridgeMode;
  savingConfig: boolean;
  autostartBusy: boolean;
  onUpdateConfig: (next: JarvisConfig) => void;
  onInstallAutostart: () => void;
  onUninstallAutostart: () => void;
  onReplayBriefing: () => void;
  onOpenAiConfig: () => void;
  weatherEnabled?: boolean;
  weatherCity?: string;
  onUpdateWeather?: (enabled: boolean, city: string) => void;
  onRelaunchElevated?: () => void;
  relaunchBusy?: boolean;
}

const GRADE_OPTIONS: Array<{
  id: ThemeGrade;
  desc: string;
  swatch: string;
}> = [
  {
    id: "obsidian",
    desc: "冰冷纯黑底色与高反差冷银边界，突出中央粒子核心。",
    swatch: "linear-gradient(135deg, #000000 0%, #07090d 72%, #1d2430 100%)",
  },
  {
    id: "paper",
    desc: "浅灰底色搭配深色文字，适合明亮环境。",
    swatch: "linear-gradient(135deg, #ffffff 0%, #eaeef2 70%, #becad6 100%)",
  },
];

const EFFECT_ITEMS: Array<{
  key: keyof EffectsConfig;
  title: string;
  code: string;
  desc: string;
}> = [
  {
    key: "glass_core",
    title: "3D 莫比乌斯玻璃核心",
    code: "WEBGL2 // GPU",
    desc: "关闭后释放 WebGL2 上下文，以静态标尺显示综合负载。",
  },
  {
    key: "ambient_particles",
    title: "背景点阵与微粒光晕",
    code: "FIELD // GRID",
    desc: "显示点阵和渐变光晕，关闭后使用纯色背景。",
  },
  {
    key: "high_freq_telemetry",
    title: "高频遥测实时刷新",
    code: "TELEMETRY // HZ",
    desc: "按设定周期刷新硬件数据，关闭后每 4 秒采样一次。",
  },
  {
    key: "dynamic_island",
    title: "顶部灵动岛胶囊",
    code: "HUD // ISLAND",
    desc: "在顶部显示核心活动、CPU 和内存负载，点击可快速切换页面。",
  },
  {
    key: "command_palette",
    title: "命令面板 (Ctrl+Shift+K)",
    code: "CMD // SEARCH",
    desc: "快速搜索指令、跳转页面、启动扫描或切换色阶。",
  },
  {
    key: "radial_menu",
    title: "径向战术轮盘 (Alt+Q)",
    code: "HUD // RADIAL",
    desc: "用快捷轮盘打开 AI 中枢、切换语音播报或执行常用指令。",
  },
  {
    key: "boot_briefing",
    title: "开机战术简报遮罩",
    code: "BOOT // CHECK",
    desc: "进入驾驶舱时播放约 2 秒的自检简报，可随时跳过。",
  },
  {
    key: "ui_sounds",
    title: "精密交互微音效",
    code: "AUDIO // SYNTH",
    desc: "为开关操作和开机自检播放轻微提示音。",
  },
  {
    key: "voice_announcer",
    title: "语音战术播报",
    code: "VOICE // TTS",
    desc: "自动朗读 AI 新回复，与中枢的扬声器按钮同步。关闭后立即停播。",
  },
  {
    key: "reduced_motion",
    title: "全局动效降级模式",
    code: "POWER // CALM",
    desc: "抑制界面过渡动画并同步通知 3D 玻璃核心进入低动态节能节律。",
  },
];

export const SettingsPage: React.FC<SettingsPageProps> = ({
  isMac = false,
  config,
  status,
  bridgeMode,
  savingConfig,
  autostartBusy,
  onUpdateConfig,
  onInstallAutostart,
  onUninstallAutostart,
  onReplayBriefing,
  onOpenAiConfig,
  weatherEnabled = false,
  weatherCity = "",
  onUpdateWeather,
  onRelaunchElevated,
  relaunchBusy = false,
}) => {
  const [enabled, setEnabled] = React.useState(weatherEnabled);
  const [city, setCity] = React.useState(weatherCity);
  React.useEffect(() => {
    setEnabled(weatherEnabled);
    setCity(weatherCity);
  }, [weatherCity, weatherEnabled]);

  const toggleEffect = (key: keyof EffectsConfig) => {
    onUpdateConfig({
      ...config,
      effects: {
        ...config.effects,
        [key]: !config.effects[key],
      },
    });
  };

  const setTheme = (theme: ThemeGrade) => {
    onUpdateConfig({ ...config, theme });
  };

  const setDefaultDeleteMode = (default_delete_mode: CleanDeleteMode) => {
    onUpdateConfig({ ...config, default_delete_mode });
  };

  const setTelemetryInterval = (telemetry_interval_ms: number) => {
    onUpdateConfig({ ...config, telemetry_interval_ms });
  };

  const enabledCount = Object.values(config.effects).filter(Boolean).length;

  return (
    <div className="jv-page jv-settings">
      <PageHeader
        code={MODULE_BY_ID.settings.headerCode}
        title="特效与设置"
        description="调整界面色阶、交互特效和守护设置。色阶和特效会立即生效。"
        actions={
          <div className="jv-header-actions">
            <span className="jv-badge neutral">已启用 {enabledCount} / 10 项特效</span>
            <span className="jv-mono" style={{ fontSize: "11px", color: "var(--jv-ink-3)" }}>
              {savingConfig ? "正在同步…" : bridgeMode === "online" ? "配置已同步" : "本地配置"}
            </span>
            <button type="button" className="jv-btn jv-btn-outline jv-btn-sm" onClick={onReplayBriefing}>
              <Play size={12} /> 重播开机简报
            </button>
          </div>
        }
      />

      {/* Optical Grade Switcher */}
      <section className="jv-card">
        <div className="jv-card-head">
          <span className="jv-card-title">
            <Sparkles size={13} /> 双档光学色阶
          </span>
          <span className="jv-card-sub">REALTIME OPTICAL GRADE</span>
        </div>

        <div className="jv-grade-cards">
          {GRADE_OPTIONS.map((g) => (
            <button
              key={g.id}
              type="button"
              className={`jv-grade-card ${config.theme === g.id ? "active" : ""}`}
              aria-pressed={config.theme === g.id}
              onClick={() => setTheme(g.id)}
            >
              <div className="jv-swatch" style={{ background: g.swatch }} />
              <div style={{ minWidth: 0 }}>
                <div className="jv-grade-title">
                  <strong style={{ color: "var(--jv-ink)", fontSize: "13px" }}>
                    {GRADE_LABEL_ZH[g.id]}
                  </strong>
                  <span className="jv-mono">
                    {g.id.toUpperCase()}
                  </span>
                </div>
                <div style={{ fontSize: "11.5px", color: "var(--jv-ink-3)", marginTop: "3px" }}>
                  {g.desc}
                </div>
              </div>
            </button>
          ))}
        </div>
      </section>

      {/* 10 Independent Effects Toggles */}
      <section>
        <div className="jv-group-head" style={{ marginBottom: "8px" }}>
          <span className="jv-group-name">
            <Sliders size={12} style={{ verticalAlign: "-2px", marginRight: "6px" }} />
            特效矩阵（逐项独立开关）
          </span>
          <span className="jv-mono" style={{ fontSize: "11px", color: "var(--jv-ink-3)" }}>
            EFFECTS_CONFIG // 10 MODULES
          </span>
        </div>

        <div className="jv-effects-grid">
          {EFFECT_ITEMS.map((item) => {
            const on = config.effects[item.key];
            const displayTitle =
              isMac && item.key === "command_palette"
                ? "命令面板 (⌘⇧K)"
                : isMac && item.key === "radial_menu"
                  ? "径向战术轮盘 (⌥Q)"
                  : item.title;
            return (
              <article key={item.key} className="jv-card jv-effect-card">
                <div style={{ minWidth: 0 }}>
                  <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
                    <strong style={{ fontSize: "13px", color: "var(--jv-ink)" }}>
                      {displayTitle}
                    </strong>
                  </div>
                  <div
                    className="jv-mono"
                    style={{ fontSize: "10px", color: "var(--jv-ink-3)", marginTop: "2px" }}
                  >
                    {item.code}
                  </div>
                  <div className="jv-effect-desc">
                    {item.desc}
                  </div>
                  {item.key === "voice_announcer" && (
                    <button
                      type="button"
                      className="jv-link-btn"
                      style={{ marginTop: "8px" }}
                      onClick={onOpenAiConfig}
                    >
                      <Bot size={12} /> 前往 AI 与语音 API 配置 →
                    </button>
                  )}
                </div>

                <Switch checked={on} ariaLabel={item.title} onChange={() => toggleEffect(item.key)} />
              </article>
            );
          })}
        </div>
      </section>

      <section className="jv-card">
        <div className="jv-card-head">
          <span className="jv-card-title">环境气象感知（可选）</span>
          <Switch checked={enabled} onChange={setEnabled} ariaLabel="环境气象感知" />
        </div>
        <p className="jv-page-desc">默认关闭，无需定位权限。开启后按城市名查询 Open-Meteo，离线时自动隐藏天气信息。</p>
        <form className="jv-permission" onSubmit={e => {
          e.preventDefault();
          if (!enabled || city.trim()) onUpdateWeather?.(enabled, city.trim());
        }}>
          <input className="jv-input" aria-label="天气城市" placeholder="城市名，如杭州"
            value={city} onChange={e => setCity(e.target.value)} />
          <button type="submit" className="jv-btn jv-btn-outline" disabled={!onUpdateWeather || (enabled && !city.trim())}>
            保存天气设置
          </button>
        </form>
      </section>

      {/* System Guardian & Autostart Control */}
      <section className="jv-card">
        <div className="jv-card-head">
          <span className="jv-card-title">
            <Shield size={13} /> 守护权限与自启
          </span>
          <span className="jv-card-sub">
            {bridgeMode === "online" ? "LIVE DAEMON" : bridgeMode === "bridge_only" ? "BRIDGE ONLY" : "DEMO"}
          </span>
        </div>

        {!isMac && !status.is_elevated && (
          <div className="jv-permission jv-warning-ink">
            普通权限无法注册 JarvisAuto、读取受保护的 Minidump 或清理 Standby。
            <button type="button" className="jv-btn jv-btn-primary" disabled={!onRelaunchElevated || relaunchBusy}
              onClick={onRelaunchElevated}>
              {relaunchBusy ? "正在请求提权…" : "以管理员提权重启"}
            </button>
          </div>
        )}
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(auto-fit, minmax(min(100%, 300px), 1fr))",
            gap: "18px",
          }}
        >
          <div className="jv-kv-grid">
            <span className="jv-kv-k">守护版本 / 协议</span>
            <span className="jv-kv-v">
              v{status.version} / proto {status.protocol_version}
            </span>
            <span className="jv-kv-k">守护进程 PID</span>
            <span className="jv-kv-v">{status.pid}</span>
            <span className="jv-kv-k">当前权限上下文</span>
            <span className="jv-kv-v">
              {status.is_elevated ? "管理员高权限" : "普通用户权限"}
            </span>
            <span className="jv-kv-k">
              {isMac ? "登录自启 (LaunchAgent)" : `计划任务 (${AUTOSTART_TASK_NAME})`}
            </span>
            <span className="jv-kv-v">
              {status.autostart_task_installed
                ? isMac
                  ? "已安装 · LaunchAgent 自启"
                  : "已安装 · 免 UAC 自启"
                : "未安装"}
            </span>
            {!isMac && (
              <>
                <span className="jv-kv-k">受限 JobObject 检测</span>
                <span className="jv-kv-v">
                  {status.in_blocking_job ? "受限中" : "无阻塞限制"}
                </span>
              </>
            )}
            <span className="jv-kv-k">{isMac ? "本地 IPC 端点" : "Named Pipe 端点"}</span>
            <span className="jv-kv-v">{status.pipe_name}</span>
            <span className="jv-kv-k">守护运行时长</span>
            <span className="jv-kv-v">{formatUptime(status.uptime_secs)}</span>
          </div>

          <div style={{ display: "flex", flexDirection: "column", gap: "14px" }}>
            {isMac ? (
              <div>
                <div className="jv-stat-label" style={{ marginBottom: "6px" }}>
                  窗口与菜单栏行为
                </div>
                <span style={{ fontSize: "12px", color: "var(--jv-ink-3)", lineHeight: 1.5 }}>
                  点击左上角红灯将隐藏窗口并驻留顶部菜单栏，单击 Dock 或菜单栏图标可秒速唤回；按 ⌘Q 或在菜单栏选择「退出 JARVIS」可彻底退出守护进程。
                </span>
              </div>
            ) : (
              <div>
                <div className="jv-stat-label" style={{ marginBottom: "6px" }}>
                  关闭窗口行为（系统托盘驻留）
                </div>
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "12px" }}>
                  <span style={{ fontSize: "12px", color: "var(--jv-ink-3)", lineHeight: 1.5 }}>
                    {config.close_to_tray
                      ? "已开启：关闭界面后缩入右下角托盘继续后台守护，单击图标即可唤回"
                      : "默认关闭：关闭界面即彻底退出守护进程与托盘图标（游戏守卫运行中除外）"}
                  </span>
                  <Switch
                    checked={Boolean(config.close_to_tray)}
                    ariaLabel="关闭窗口后驻留托盘"
                    onChange={(next) => onUpdateConfig({ ...config, close_to_tray: next })}
                  />
                </div>
              </div>
            )}

            <div>
              <div className="jv-stat-label" id="autostart-settings" tabIndex={-1} style={{ marginBottom: "6px" }}>
                {isMac ? "macOS 登录自启控制 (LaunchAgent)" : "Windows 计划任务免 UAC 自启控制"}
              </div>
              <div style={{ display: "flex", gap: "8px", flexWrap: "wrap" }}>
                <button
                  type="button"
                  className="jv-btn jv-btn-primary jv-btn-sm"
                  disabled={autostartBusy}
                  onClick={onInstallAutostart}
                >
                  {isMac ? "安装登录自启" : "安装计划任务自启"}
                </button>
                <button
                  type="button"
                  className="jv-btn jv-btn-outline jv-btn-sm"
                  disabled={autostartBusy}
                  onClick={onUninstallAutostart}
                >
                  {isMac ? "卸载登录自启" : "卸载计划任务自启"}
                </button>
              </div>
            </div>

            <div>
              <div className="jv-stat-label" style={{ marginBottom: "6px" }}>
                默认清理删除模式
              </div>
              <div className="jv-mode-group">
                {(
                  [
                    ["dry_run", "仅预览"],
                    ["recycle_bin", isMac ? "废纸篓（推荐）" : "回收站（推荐）"],
                    ["permanent", "彻底删除"],
                  ] as const
                ).map(([m, label]) => (
                  <button
                    key={m}
                    type="button"
                    className={`jv-mode-btn ${
                      config.default_delete_mode === m ? "active" : ""
                    } ${m === "permanent" ? "danger" : ""}`}
                    onClick={() => setDefaultDeleteMode(m)}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </div>

            <div>
              <div className="jv-stat-label" style={{ marginBottom: "6px" }}>
                高频遥测采样周期
              </div>
              <div className="jv-mode-group">
                {[500, 1000, 2000, 4000].map((ms) => (
                  <button
                    key={ms}
                    type="button"
                    className={`jv-mode-btn ${
                      config.telemetry_interval_ms === ms ? "active" : ""
                    }`}
                    onClick={() => setTelemetryInterval(ms)}
                  >
                    {ms >= 1000 ? `${ms / 1000}s` : `${ms}ms`}
                  </button>
                ))}
              </div>
            </div>
          </div>
        </div>
      </section>
    </div>
  );
};
