import React, { useMemo, useState } from "react";
import { Check, ChevronDown, ChevronRight, ListChecks, Play, Sparkles, X } from "lucide-react";

export interface ExtractedActionOption {
  index: number;
  rawText: string;
  cleanText: string;
  baseAction: string;
  hintNote: string | null;
  needsDetail: boolean;
}

export interface ExtractedOptionDeck {
  promptHeader: string | null;
  trailingHint: string | null;
  options: ExtractedActionOption[];
}

const RE_FENCE = /^\s*```/;
const RE_ORDERED = /^\s*(\d{1,2})[.)、]\s+(.+?)\s*$/;
const RE_HEADING_OR_RULE = /^\s*(#{1,6}\s+|[-*_]{3,}\s*$|\|.+\|\s*$)/;

const CHOICE_CUE_RE =
  /[?？]|需要我|你要|选哪|哪一|哪个|哪些|请选择|可选|任选|执行其中|以下操作|下一步|建议操作|候选方案|并行|单独批准|是否执行|怎么选|要执行/;

const NON_CHOICE_HEADER_RE =
  /(?:几点|重要|风险|安全|补充|额外|相关)?(?:提示|注意|注意事项|说明|备注|现象|原因|结论|发现|证据|依据|限制|影响)\s*[:：]?$/;

const ACTION_VERB_RE =
  /^(?:立即|先|继续|深度|安全|一键|自动|手动)?(?:清理|禁用|启用|开启|关闭|切换|释放|发起|扫描|运行|执行|回滚|检查|排查|修复|打开|调整|卸载|抑制|恢复|导出|采集|分析|验证|测试)(?![后时前中完])/;

const NEEDS_DETAIL_RE =
  /请指明|请指定|指明哪|指定哪|哪几个|哪几项|哪个进程|哪个应用|哪些启动项|哪些进程|具体哪|告知哪/;

function stripInlineMarkdown(s: string): string {
  return s
    .replace(/\*\*([^*]+)\*\*/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g, "$1")
    .trim();
}

function splitActionAndHint(clean: string): { baseAction: string; hintNote: string | null } {
  const m = /^(.+?)[（(]([^（）()]{2,48})[）)]\s*$/.exec(clean);
  if (!m) return { baseAction: clean, hintNote: null };
  return { baseAction: m[1].trim(), hintNote: m[2].trim() };
}

/**
 * Extracts a trailing actionable numbered option list (2–6 items) from an
 * assistant message so the user can click/multi-select options directly
 * without typing ambiguous short replies like "1 go".
 */
export function extractActionOptions(markdown: string): ExtractedOptionDeck | null {
  const trimmed = markdown.trim();
  if (!trimmed || trimmed.includes("[SOUL 安全边界拦截]") || trimmed.startsWith("模型服务暂不可用")) {
    return null;
  }

  // Strip fenced code blocks while preserving line structure outside fences
  const rawLines = trimmed.replace(/\r\n?/g, "\n").split("\n");
  const lines: string[] = [];
  let inFence = false;
  for (const line of rawLines) {
    if (RE_FENCE.test(line)) {
      inFence = !inFence;
      continue;
    }
    if (!inFence) {
      lines.push(line);
    }
  }

  // Trim trailing empty lines and > [提示：...] truncation notices
  while (lines.length > 0) {
    const last = lines[lines.length - 1].trim();
    if (!last || last.startsWith("> [提示：")) {
      lines.pop();
    } else {
      break;
    }
  }
  if (lines.length < 2) return null;

  // Walk backwards from the tail: allow at most 2 short trailing non-list lines
  const trailingLines: string[] = [];
  let idx = lines.length - 1;
  while (idx >= 0 && !RE_ORDERED.test(lines[idx])) {
    const t = lines[idx].trim();
    if (!t) {
      idx -= 1;
      continue;
    }
    if (trailingLines.length >= 2 || t.length > 110 || RE_HEADING_OR_RULE.test(t)) {
      return null;
    }
    trailingLines.unshift(t);
    idx -= 1;
  }

  if (idx < 1) return null;

  // Collect contiguous ordered items backwards (allowing blank lines between items)
  const collected: Array<{ num: number; text: string; lineIndex: number }> = [];
  let firstListLine = idx;
  while (idx >= 0) {
    const t = lines[idx].trim();
    if (!t) {
      idx -= 1;
      continue;
    }
    const m = RE_ORDERED.exec(t);
    if (!m) break;
    collected.unshift({ num: Number(m[1]), text: m[2], lineIndex: idx });
    firstListLine = idx;
    idx -= 1;
  }

  if (collected.length < 2 || collected.length > 6) return null;
  // Require sequential 1..N numbering
  for (let i = 0; i < collected.length; i++) {
    if (collected[i].num !== i + 1) return null;
  }

  // Inspect up to 2 non-empty lines immediately above item 1
  const headerLines: string[] = [];
  let hIdx = firstListLine - 1;
  while (hIdx >= 0 && headerLines.length < 2) {
    const t = lines[hIdx].trim();
    if (t) {
      headerLines.unshift(stripInlineMarkdown(t));
    }
    hIdx -= 1;
  }

  const options: ExtractedActionOption[] = [];
  let verbHits = 0;
  for (const item of collected) {
    const cleanText = stripInlineMarkdown(item.text).replace(/[；;。]+$/, "").trim();
    if (cleanText.length < 4 || cleanText.length > 96) return null;
    const { baseAction, hintNote } = splitActionAndHint(cleanText);
    if (ACTION_VERB_RE.test(baseAction)) {
      verbHits += 1;
    }
    options.push({
      index: item.num,
      rawText: item.text,
      cleanText,
      baseAction,
      hintNote,
      needsDetail: NEEDS_DETAIL_RE.test(cleanText),
    });
  }

  const headerContext = headerLines.join(" ");
  const lastHeader = headerLines.length > 0 ? headerLines[headerLines.length - 1] : "";
  if (NON_CHOICE_HEADER_RE.test(lastHeader) && !/[?？]|你要哪个|需要我执行|选哪/.test(trailingLines.join(" "))) {
    return null;
  }
  const trailingContext = trailingLines.map(stripInlineMarkdown).join(" ");
  const hasChoiceCue = CHOICE_CUE_RE.test(headerContext) || CHOICE_CUE_RE.test(trailingContext);
  const majorityActionVerbs = verbHits >= Math.ceil(options.length / 2);

  if (!hasChoiceCue && !majorityActionVerbs) {
    return null;
  }

  const promptHeader =
    headerLines.length > 0 ? headerLines[headerLines.length - 1].replace(/[:：]\s*$/, "") : null;
  const trailingHint = trailingContext ? trailingContext : null;

  return {
    promptHeader,
    trailingHint,
    options,
  };
}

interface AiOptionDeckProps {
  deck: ExtractedOptionDeck;
  defaultExpanded: boolean;
  disabled: boolean;
  onDispatchPrompt: (prompt: string) => void;
}

export const AiOptionDeck: React.FC<AiOptionDeckProps> = ({
  deck,
  defaultExpanded,
  disabled,
  onDispatchPrompt,
}) => {
  const [expanded, setExpanded] = useState(defaultExpanded);
  const [dismissed, setDismissed] = useState(false);
  const [selected, setSelected] = useState<number[]>([]);
  const [detailOpenIdx, setDetailOpenIdx] = useState<number | null>(null);
  const [detailInputs, setDetailInputs] = useState<Record<number, string>>({});

  // Auto-open when a message transitions into being the active latest prompt
  React.useEffect(() => {
    if (defaultExpanded) {
      setExpanded(true);
    }
  }, [defaultExpanded]);

  const selectedOptions = useMemo(
    () => deck.options.filter((o) => selected.includes(o.index)),
    [deck.options, selected]
  );

  if (dismissed) {
    return (
      <div className="jv-opt-collapsed-bar">
        <span className="jv-opt-skipped-pill">已跳过本次候选操作</span>
        <button
          type="button"
          className="jv-opt-reopen-btn"
          onClick={() => {
            setDismissed(false);
            setExpanded(true);
          }}
        >
          <ListChecks size={12} /> 重新展开（{deck.options.length} 项）
        </button>
      </div>
    );
  }

  if (!expanded) {
    return (
      <div className="jv-opt-collapsed-bar">
        <button
          type="button"
          className="jv-opt-reopen-btn"
          onClick={() => setExpanded(true)}
        >
          <ChevronRight size={12} /> 展开候选操作选项卡（{deck.options.length} 项）
        </button>
      </div>
    );
  }

  const toggleSelect = (idx: number) => {
    setSelected((prev) =>
      prev.includes(idx) ? prev.filter((x) => x !== idx) : [...prev, idx].sort((a, b) => a - b)
    );
  };

  const runSingle = (opt: ExtractedActionOption) => {
    if (disabled) return;
    if (opt.needsDetail && !(detailInputs[opt.index] ?? "").trim()) {
      setDetailOpenIdx(opt.index);
      return;
    }
    const detail = (detailInputs[opt.index] ?? "").trim();
    const prompt = detail
      ? `请执行所选方案（第 ${opt.index} 项）：${opt.baseAction}，指定目标为：${detail}`
      : `请执行所选方案（第 ${opt.index} 项）：${opt.cleanText}`;
    setSelected([]);
    setDetailOpenIdx(null);
    onDispatchPrompt(prompt);
  };

  const askListFirst = (opt: ExtractedActionOption) => {
    if (disabled) return;
    setDetailOpenIdx(null);
    onDispatchPrompt(`针对第 ${opt.index} 项「${opt.baseAction}」，请先读取并列出当前本机可操作的具体条目供我确认。`);
  };

  const runBatch = () => {
    if (disabled || selectedOptions.length === 0) return;
    const missingDetail = selectedOptions.find(
      (o) => o.needsDetail && !(detailInputs[o.index] ?? "").trim()
    );
    if (missingDetail) {
      setDetailOpenIdx(missingDetail.index);
      return;
    }
    if (selectedOptions.length === 1) {
      runSingle(selectedOptions[0]);
      return;
    }
    const lines = selectedOptions.map((o) => {
      const detail = (detailInputs[o.index] ?? "").trim();
      return detail
        ? `- 第 ${o.index} 项：${o.baseAction}（指定目标：${detail}）`
        : `- 第 ${o.index} 项：${o.cleanText}`;
    });
    setSelected([]);
    onDispatchPrompt(`请一并执行以下我勾选的 ${selectedOptions.length} 项本机操作方案：\n${lines.join("\n")}`);
  };

  return (
    <section className="jv-opt-deck" aria-label="候选操作快捷选项卡">
      <div className="jv-opt-deck-head">
        <div className="jv-opt-deck-title-group">
          <span className="jv-opt-deck-kicker">
            <Sparkles size={11} /> 快捷执行选项卡
          </span>
          <span className="jv-opt-deck-sub">
            {deck.trailingHint || "点单卡右侧直达执行，或勾选多项一并发送（写操作仍会先弹审批卡确认）"}
          </span>
        </div>
        <div className="jv-opt-deck-head-actions">
          {!defaultExpanded && (
            <button
              type="button"
              className="jv-opt-icon-btn"
              title="收起选项卡"
              onClick={() => setExpanded(false)}
            >
              <ChevronDown size={13} />
            </button>
          )}
          <button
            type="button"
            className="jv-opt-icon-btn"
            title="暂不执行并收起"
            onClick={() => setDismissed(true)}
          >
            <X size={13} />
          </button>
        </div>
      </div>

      <div className="jv-opt-grid" role="group" aria-label="可勾选操作列表">
        {deck.options.map((opt) => {
          const isChecked = selected.includes(opt.index);
          const isDetailOpen = detailOpenIdx === opt.index;
          const detailVal = detailInputs[opt.index] ?? "";

          return (
            <div
              key={opt.index}
              className={`jv-opt-card ${isChecked ? "is-selected" : ""} ${
                isDetailOpen ? "is-detail-open" : ""
              }`}
            >
              <div className="jv-opt-card-main">
                <button
                  type="button"
                  className={`jv-opt-check ${isChecked ? "checked" : ""}`}
                  disabled={disabled}
                  aria-pressed={isChecked}
                  aria-label={`勾选第 ${opt.index} 项：${opt.cleanText}`}
                  onClick={() => toggleSelect(opt.index)}
                >
                  <span className="jv-opt-index">0{opt.index}</span>
                  <span className="jv-opt-box" aria-hidden="true">
                    {isChecked && <Check size={10} strokeWidth={3} />}
                  </span>
                </button>

                <div
                  className="jv-opt-body"
                  onClick={() => {
                    if (!disabled) toggleSelect(opt.index);
                  }}
                >
                  <div className="jv-opt-label">{opt.baseAction}</div>
                  {opt.hintNote && (
                    <span className={`jv-opt-hint ${opt.needsDetail ? "needs-detail" : ""}`}>
                      {opt.hintNote}
                    </span>
                  )}
                </div>

                <div className="jv-opt-cta">
                  {opt.needsDetail ? (
                    <button
                      type="button"
                      className="jv-btn jv-btn-outline jv-btn-sm jv-opt-run-btn"
                      disabled={disabled}
                      onClick={() =>
                        setDetailOpenIdx((cur) => (cur === opt.index ? null : opt.index))
                      }
                    >
                      {detailVal.trim() ? "已填 · 执行" : "指定目标"}
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="jv-btn jv-btn-primary jv-btn-sm jv-opt-run-btn"
                      disabled={disabled}
                      onClick={() => runSingle(opt)}
                    >
                      <Play size={11} /> 立即执行
                    </button>
                  )}
                </div>
              </div>

              {isDetailOpen && (
                <div className="jv-opt-detail-bar">
                  <input
                    type="text"
                    className="jv-opt-detail-input"
                    placeholder="输入要操作的具体名称（如 Steam、OneDrive），或点右侧先列清单…"
                    value={detailVal}
                    disabled={disabled}
                    autoFocus
                    onChange={(e) =>
                      setDetailInputs((prev) => ({ ...prev, [opt.index]: e.target.value }))
                    }
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && detailVal.trim()) {
                        e.preventDefault();
                        runSingle(opt);
                      } else if (e.key === "Escape") {
                        setDetailOpenIdx(null);
                      }
                    }}
                  />
                  <button
                    type="button"
                    className="jv-btn jv-btn-outline jv-btn-sm"
                    disabled={disabled}
                    onClick={() => askListFirst(opt)}
                  >
                    先列清单
                  </button>
                  <button
                    type="button"
                    className="jv-btn jv-btn-primary jv-btn-sm"
                    disabled={disabled || !detailVal.trim()}
                    onClick={() => runSingle(opt)}
                  >
                    确认执行
                  </button>
                </div>
              )}
            </div>
          );
        })}
      </div>

      <div className="jv-opt-deck-foot">
        <span className="jv-opt-foot-summary">
          {selectedOptions.length > 0 ? (
            <>
              已选 <b>{selectedOptions.length}</b> 项（
              {selectedOptions.map((o) => `#${o.index}`).join(" + ")}）
            </>
          ) : (
            "可点单卡立即执行、勾选多项合并执行，或直接跳过"
          )}
        </span>
        <div className="jv-opt-foot-actions">
          {selectedOptions.length > 0 ? (
            <>
              <button
                type="button"
                className="jv-btn jv-btn-outline jv-btn-sm"
                disabled={disabled}
                onClick={() => setSelected([])}
              >
                清空勾选
              </button>
              <button
                type="button"
                className="jv-btn jv-btn-primary jv-btn-sm"
                disabled={disabled}
                onClick={runBatch}
              >
                <Play size={11} /> 执行已选 ({selectedOptions.length} 项)
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                className="jv-btn jv-btn-outline jv-btn-sm"
                disabled={disabled}
                onClick={() => {
                  setDismissed(true);
                  setSelected([]);
                }}
              >
                跳过暂不处理
              </button>
              <button
                type="button"
                className="jv-btn jv-btn-outline jv-btn-sm"
                disabled={disabled}
                onClick={() => {
                  setDismissed(true);
                  setSelected([]);
                  onDispatchPrompt("跳过以上候选修改操作，暂不执行，请继续下一步只读分析或直接给出总结建议。");
                }}
              >
                跳过并继续分析
              </button>
            </>
          )}
        </div>
      </div>
    </section>
  );
};
