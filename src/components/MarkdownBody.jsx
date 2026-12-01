import { useState } from "react";
import { Check, Copy } from "@phosphor-icons/react";

function renderInline(text) {
  const nodes = [];
  const pattern = /(`[^`]+`|\*\*[^*]+\*\*|\*[^*]+\*|\[([^\]]+)\]\((https?:\/\/[^\s)]+)\))/g;
  let lastIndex = 0;
  let match;
  let key = 0;
  while ((match = pattern.exec(text)) !== null) {
    if (match.index > lastIndex) nodes.push(text.slice(lastIndex, match.index));
    const token = match[0];
    if (token.startsWith("`")) {
      nodes.push(<code key={key++}>{token.slice(1, -1)}</code>);
    } else if (token.startsWith("**")) {
      nodes.push(<strong key={key++}>{token.slice(2, -2)}</strong>);
    } else if (token.startsWith("*")) {
      nodes.push(<em key={key++}>{token.slice(1, -1)}</em>);
    } else if (match[2] && match[3]) {
      nodes.push(<a key={key++} href={match[3]} target="_blank" rel="noreferrer">{match[2]}</a>);
    }
    lastIndex = match.index + token.length;
  }
  if (lastIndex < text.length) nodes.push(text.slice(lastIndex));
  return nodes;
}

function CodeBlock({ code, lang }) {
  const [copied, setCopied] = useState(false);
  const copyCode = async () => {
    try {
      await navigator.clipboard.writeText(code);
      setCopied(true);
      setTimeout(() => setCopied(false), 1600);
    } catch { /* clipboard unavailable */ }
  };
  return (
    <div className="md-code-block">
      <div className="md-code-head">
        <span>{lang || "代码"}</span>
        <button type="button" onClick={copyCode} aria-label="复制代码">
          {copied ? <Check size={13} weight="bold" /> : <Copy size={13} />}
          {copied ? "已复制" : "复制"}
        </button>
      </div>
      <pre><code>{code}</code></pre>
    </div>
  );
}

/** Lightweight, XSS-safe Markdown renderer for AnswerCard, templates, and history previews. */
export function MarkdownBody({ text = "", streaming = false, className = "" }) {
  const source = String(text || "");
  if (!source) return null;

  const lines = source.split(/\r?\n/);
  const blocks = [];
  let list = null;
  let code = null;
  let key = 0;

  const flushList = () => {
    if (!list) return;
    const Tag = list.type;
    blocks.push(
      <Tag key={key++} className={list.task ? "md-task-list" : undefined}>
        {list.items.map((item, idx) => (
          <li key={idx} className={item.checked !== undefined ? "md-task-item" : undefined}>
            {item.checked !== undefined && (
              <span className={`md-check${item.checked ? " done" : ""}`} aria-hidden="true">
                {item.checked && <Check size={10} weight="bold" />}
              </span>
            )}
            <span>{renderInline(item.text)}</span>
          </li>
        ))}
      </Tag>,
    );
    list = null;
  };

  for (const line of lines) {
    const fence = line.trim().match(/^```([A-Za-z0-9_+-]*)$/);
    if (fence) {
      flushList();
      if (code) {
        blocks.push(<CodeBlock key={key++} code={code.lines.join("\n")} lang={code.lang} />);
        code = null;
      } else {
        code = { lang: fence[1] || "", lines: [] };
      }
      continue;
    }
    if (code) {
      code.lines.push(line);
      continue;
    }
    if (!line.trim()) {
      flushList();
      continue;
    }
    const heading = line.match(/^(#{1,3})\s+(.+)$/);
    if (heading) {
      flushList();
      const level = heading[1].length;
      const Tag = level === 1 ? "h3" : level === 2 ? "h4" : "h5";
      blocks.push(<Tag key={key++}>{renderInline(heading[2])}</Tag>);
      continue;
    }
    if (/^[-*_]{3,}\s*$/.test(line)) {
      flushList();
      blocks.push(<hr key={key++} />);
      continue;
    }
    const quote = line.match(/^>\s?(.*)$/);
    if (quote) {
      flushList();
      blocks.push(<blockquote key={key++}>{renderInline(quote[1])}</blockquote>);
      continue;
    }
    const task = line.match(/^[-*]\s+\[([ xX])\]\s+(.+)$/);
    if (task) {
      if (!list || list.type !== "ul" || !list.task) {
        flushList();
        list = { type: "ul", task: true, items: [] };
      }
      list.items.push({ checked: task[1].toLowerCase() === "x", text: task[2] });
      continue;
    }
    const bullet = line.match(/^[-*•]\s+(.+)$/);
    if (bullet) {
      if (!list || list.type !== "ul" || list.task) {
        flushList();
        list = { type: "ul", task: false, items: [] };
      }
      list.items.push({ text: bullet[1] });
      continue;
    }
    const ordered = line.match(/^\d+\.\s+(.+)$/);
    if (ordered) {
      if (!list || list.type !== "ol") {
        flushList();
        list = { type: "ol", task: false, items: [] };
      }
      list.items.push({ text: ordered[1] });
      continue;
    }
    flushList();
    blocks.push(<p key={key++}>{renderInline(line)}</p>);
  }

  flushList();
  if (code) blocks.push(<CodeBlock key={key++} code={code.lines.join("\n")} lang={code.lang} />);

  return (
    <div className={`md-body${streaming ? " streaming" : ""}${className ? ` ${className}` : ""}`}>
      {blocks}
      {streaming && <span className="stream-caret" aria-hidden="true" />}
    </div>
  );
}
