import React, { useMemo, useState } from "react";
import { Check, Copy } from "lucide-react";

// Lightweight, XSS-safe Markdown renderer: text is parsed into a small block/inline
// AST and rendered as React nodes only (no innerHTML). Supported: headings (#–####), tables,
// paragraphs, unordered/ordered lists, blockquotes, fenced code, horizontal rules,
// inline code, **bold** and http(s) links.

type Alignment = "left" | "center" | "right";
type Block =
  | { kind: "heading"; level: 1 | 2 | 3 | 4; text: string }
  | { kind: "table"; header: string[]; align: Alignment[]; rows: string[][] }
  | { kind: "para"; lines: string[] }
  | { kind: "ul"; items: string[] }
  | { kind: "ol"; items: string[]; start: number }
  | { kind: "quote"; lines: string[] }
  | { kind: "code"; lang: string; code: string }
  | { kind: "hr" };

const RE_FENCE = /^\s*```\s*([\w+#.-]*)\s*$/;
const RE_HEADING = /^\s{0,3}(#{1,6})\s+(.+?)\s*#*\s*$/;
const RE_UL = /^\s*[-*+]\s+(.*)$/;
const RE_OL = /^\s*(\d{1,3})[.)]\s+(.*)$/;
const RE_QUOTE = /^\s*>\s?(.*)$/;
const RE_HR = /^\s*([-*_])(\s*\1){2,}\s*$/;

// Split before inline parsing. GFM also treats \| inside a code span as a literal pipe.
function tableCells(line: string): string[] {
  const source = line.trim();
  const cells: string[] = [];
  let cell = "";
  let start = source.startsWith("|") ? 1 : 0;
  for (let i = start; i < source.length; i++) {
    const char = source[i];
    if (char === "\\" && source[i + 1] === "|") {
      cell += "|";
      i++;
    } else if (char === "\\" && source[i + 1] === "\\") {
      cell += "\\\\";
      i++;
    } else if (char === "|") {
      cells.push(cell.trim());
      cell = "";
      start = i + 1;
    } else {
      cell += char;
    }
  }
  if (start < source.length) cells.push(cell.trim());
  return cells;
}

function tableHeader(lines: string[], i: number) {
  const delimiter = lines[i + 1];
  if (!delimiter || (!lines[i].includes("|") && !delimiter.includes("|")) ||
      !/^[:|\s-]+$/.test(delimiter)) return null;
  const header = tableCells(lines[i]);
  const separators = tableCells(delimiter);
  if (!header.length || header.length !== separators.length ||
      !separators.every(cell => /^:?-+:?$/.test(cell))) return null;
  const align = separators.map<Alignment>(cell =>
    !cell.endsWith(":") ? "left" : cell.startsWith(":") ? "center" : "right"
  );
  return { header, align };
}

function isTextLine(line: string) {
  return line.trim() && !RE_FENCE.test(line) && !RE_HEADING.test(line) &&
    !RE_UL.test(line) && !RE_OL.test(line) && !RE_QUOTE.test(line) && !RE_HR.test(line);
}

function parseBlocks(src: string): Block[] {
  const lines = src.replace(/\r\n?/g, "\n").split("\n");
  const blocks: Block[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    if (!line.trim()) {
      i += 1;
      continue;
    }
    const fence = RE_FENCE.exec(line);
    if (fence) {
      const body: string[] = [];
      i += 1;
      while (i < lines.length && !RE_FENCE.test(lines[i])) {
        body.push(lines[i]);
        i += 1;
      }
      i += 1; // closing fence (or EOF)
      blocks.push({ kind: "code", lang: fence[1] || "", code: body.join("\n") });
      continue;
    }
    if (RE_HR.test(line)) {
      blocks.push({ kind: "hr" });
      i += 1;
      continue;
    }
    const table = tableHeader(lines, i);
    if (table) {
      const rows: string[][] = [];
      i += 2;
      // GFM allows short rows, including a lone cell with no pipes.
      while (i < lines.length && isTextLine(lines[i])) {
        rows.push(tableCells(lines[i++]));
      }
      blocks.push({ kind: "table", ...table, rows });
      continue;
    }
    const heading = RE_HEADING.exec(line);
    if (heading) {
      const level = Math.min(4, heading[1].length) as 1 | 2 | 3 | 4;
      blocks.push({ kind: "heading", level, text: heading[2] });
      i += 1;
      continue;
    }
    if (RE_QUOTE.test(line)) {
      const quote: string[] = [];
      while (i < lines.length && RE_QUOTE.test(lines[i])) {
        quote.push(RE_QUOTE.exec(lines[i])![1]);
        i += 1;
      }
      blocks.push({ kind: "quote", lines: quote });
      continue;
    }
    if (RE_UL.test(line)) {
      const items: string[] = [];
      while (i < lines.length && RE_UL.test(lines[i])) {
        items.push(RE_UL.exec(lines[i])![1]);
        i += 1;
      }
      blocks.push({ kind: "ul", items });
      continue;
    }
    const ol = RE_OL.exec(line);
    if (ol) {
      const items: string[] = [];
      while (i < lines.length && RE_OL.test(lines[i])) {
        items.push(RE_OL.exec(lines[i])![2]);
        i += 1;
      }
      blocks.push({ kind: "ol", items, start: Number(ol[1]) || 1 });
      continue;
    }
    const para: string[] = [];
    while (i < lines.length && isTextLine(lines[i]) && !tableHeader(lines, i)) {
      para.push(lines[i]);
      i += 1;
    }
    blocks.push({ kind: "para", lines: para });
  }
  return blocks;
}

const RE_INLINE_TEMPLATE = /(`[^`\n]+`)|(\*\*[^\n]+?\*\*)|(\[[^\]\n]+\]\((https?:\/\/[^\s)]+)\))/g;

function renderInline(text: string, keyPrefix: string, depth = 0): React.ReactNode[] {
  if (depth >= 4) return [text];
  const out: React.ReactNode[] = [];
  const re = new RegExp(RE_INLINE_TEMPLATE.source, "g");
  let last = 0;
  let n = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text)) !== null) {
    if (m.index < last) break;
    if (m.index > last) out.push(text.slice(last, m.index));
    const key = `${keyPrefix}-${n++}`;
    if (m[1]) {
      out.push(
        <code key={key} className="jv-md-code">
          {m[1].slice(1, -1)}
        </code>
      );
    } else if (m[2]) {
      out.push(<strong key={key}>{renderInline(m[2].slice(2, -2), key, depth + 1)}</strong>);
    } else if (m[3] && m[4]) {
      const label = m[3].slice(1, m[3].indexOf("]("));
      out.push(
        <a key={key} className="jv-md-link" href={m[4]} target="_blank" rel="noopener noreferrer">
          {label}
        </a>
      );
    }
    last = m.index + m[0].length;
    if (m[0].length === 0) re.lastIndex += 1;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

const CodeBlock: React.FC<{ lang: string; code: string }> = ({ lang, code }) => {
  const [copied, setCopied] = useState(false);
  const copy = () => {
    void navigator.clipboard
      ?.writeText(code)
      .then(() => {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1400);
      })
      .catch(() => undefined);
  };
  return (
    <div className="jv-md-pre-wrap">
      <div className="jv-md-pre-head">
        <span>{lang ? lang.toUpperCase() : "CODE"}</span>
        <button type="button" className="jv-md-copy" onClick={copy} aria-label="复制代码">
          {copied ? <Check size={11} /> : <Copy size={11} />}
          {copied ? "已复制" : "复制"}
        </button>
      </div>
      <pre className="jv-md-pre">
        <code>{code}</code>
      </pre>
    </div>
  );
};

export const AiMarkdown: React.FC<{ text: string }> = ({ text }) => {
  const blocks = useMemo(() => parseBlocks(text), [text]);
  return (
    <div className="jv-md">
      {blocks.map((b, idx) => {
        const key = `b${idx}`;
        switch (b.kind) {
          case "heading": {
            const Tag = `h${b.level}` as const;
            return (
              <Tag key={key} className={`jv-md-h jv-md-h${b.level}`}>
                {renderInline(b.text, key)}
              </Tag>
            );
          }
          case "table":
            return (
              <div className="jv-md-table-wrap" key={key} tabIndex={0}>
                <table className="jv-md-table">
                  <thead><tr>
                    {b.header.map((cell, col) => (
                      <th key={col} scope="col" style={{ textAlign: b.align[col] }}>
                        {renderInline(cell, `${key}-h${col}`)}
                      </th>
                    ))}
                  </tr></thead>
                  <tbody>
                    {b.rows.map((row, ri) => (
                      <tr key={ri}>
                        {b.align.map((textAlign, col) => (
                          <td key={col} style={{ textAlign }}>
                            {renderInline(row[col] ?? "", `${key}-r${ri}-c${col}`)}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            );
          case "para":
            return (
              <p key={key} className="jv-md-p">
                {b.lines.map((ln, li) => (
                  <React.Fragment key={li}>
                    {li > 0 && <br />}
                    {renderInline(ln, `${key}-${li}`)}
                  </React.Fragment>
                ))}
              </p>
            );
          case "ul":
            return (
              <ul key={key} className="jv-md-ul">
                {b.items.map((it, li) => (
                  <li key={li}>{renderInline(it, `${key}-${li}`)}</li>
                ))}
              </ul>
            );
          case "ol":
            return (
              <ol key={key} className="jv-md-ol" start={b.start}>
                {b.items.map((it, li) => (
                  <li key={li}>{renderInline(it, `${key}-${li}`)}</li>
                ))}
              </ol>
            );
          case "quote":
            return (
              <blockquote key={key} className="jv-md-quote">
                {b.lines.map((ln, li) => (
                  <React.Fragment key={li}>
                    {li > 0 && <br />}
                    {renderInline(ln, `${key}-${li}`)}
                  </React.Fragment>
                ))}
              </blockquote>
            );
          case "code":
            return <CodeBlock key={key} lang={b.lang} code={b.code} />;
          case "hr":
            return <hr key={key} className="jv-md-hr" />;
          default:
            return null;
        }
      })}
    </div>
  );
};
