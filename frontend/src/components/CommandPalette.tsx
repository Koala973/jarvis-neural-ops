import React, { useEffect, useMemo, useRef, useState } from "react";
import { Search } from "lucide-react";

export interface PaletteCommand {
  id: string;
  label: string;
  group: string;
  shortcut?: string;
  keywords: string;
  run: () => void;
}

interface CommandPaletteProps {
  open: boolean;
  commands: PaletteCommand[];
  onClose: () => void;
}

export const CommandPalette: React.FC<CommandPaletteProps> = ({
  open,
  commands,
  onClose,
}) => {
  const [query, setQuery] = useState("");
  const [selectedIdx, setSelectedIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return commands;
    return commands.filter(
      (c) =>
        c.label.toLowerCase().includes(q) ||
        c.group.toLowerCase().includes(q) ||
        c.keywords.toLowerCase().includes(q) ||
        (c.shortcut && c.shortcut.toLowerCase().includes(q))
    );
  }, [commands, query]);

  useEffect(() => {
    if (open) {
      setQuery("");
      setSelectedIdx(0);
      requestAnimationFrame(() => inputRef.current?.focus());
    }
  }, [open]);

  useEffect(() => {
    setSelectedIdx(0);
  }, [query]);

  if (!open) return null;

  const execute = (cmd: PaletteCommand | undefined) => {
    if (!cmd) return;
    onClose();
    cmd.run();
  };

  return (
    <div
      className="jv-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="JARVIS 命令面板"
      onClick={onClose}
    >
      <div className="jv-palette" onClick={(e) => e.stopPropagation()}>
        <div className="jv-palette-input-row">
          <Search size={16} color="var(--jv-red)" />
          <input
            ref={inputRef}
            className="jv-palette-input"
            placeholder="输入指令、页面或快捷键（如：AI 中枢、体检、蓝屏、深度清理、游戏调度、折栏、Paper）..."
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                e.stopPropagation();
                onClose();
              } else if (e.key === "ArrowDown") {
                e.preventDefault();
                setSelectedIdx((i) =>
                  filtered.length === 0 ? 0 : (i + 1) % filtered.length
                );
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setSelectedIdx((i) =>
                  filtered.length === 0
                    ? 0
                    : (i - 1 + filtered.length) % filtered.length
                );
              } else if (e.key === "Enter") {
                e.preventDefault();
                execute(filtered[selectedIdx]);
              }
            }}
          />
          <span className="jv-kbd">ESC</span>
        </div>

        <div className="jv-palette-list">
          {filtered.length === 0 ? (
            <div style={{ padding: "18px 14px", color: "var(--jv-ink-3)" }}>
              未匹配到相关指令
            </div>
          ) : (
            filtered.map((cmd, idx) => (
              <button
                key={cmd.id}
                type="button"
                className={`jv-palette-item ${idx === selectedIdx ? "selected" : ""}`}
                onMouseEnter={() => setSelectedIdx(idx)}
                onClick={() => execute(cmd)}
              >
                <div>
                  <div style={{ fontWeight: 600 }}>{cmd.label}</div>
                  <div
                    style={{
                      fontSize: "10.5px",
                      color: "var(--jv-ink-3)",
                      fontFamily: "var(--jv-mono)",
                    }}
                  >
                    {cmd.group}
                  </div>
                </div>
                {cmd.shortcut && <span className="jv-kbd">{cmd.shortcut}</span>}
              </button>
            ))
          )}
        </div>
      </div>
    </div>
  );
};
