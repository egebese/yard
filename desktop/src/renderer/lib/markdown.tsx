import DOMPurify from "dompurify";
import { marked } from "marked";
import { memo, useMemo, type MouseEvent } from "react";

// What a model writes is never trusted: no styles, no scripts, no frames, and no picture from the network,
// which would tell a stranger's server that the text was read.
const purify = DOMPurify(window);
purify.addHook("afterSanitizeAttributes", (node) => {
  if (node.tagName === "IMG" && !/^data:image\//i.test(node.getAttribute("src") ?? "")) {
    const alt = node.getAttribute("alt") || node.getAttribute("src") || "";
    node.replaceWith(node.ownerDocument.createTextNode(alt));
  } else if (node.tagName === "INPUT") {
    // Only the ticks of a task list.
    if (node.getAttribute("type") === "checkbox") node.setAttribute("disabled", "");
    else node.remove();
  } else if (node.tagName === "A") {
    node.setAttribute("rel", "noreferrer");
  }
});

function html(markdown: string): string {
  return purify.sanitize(marked.parse(markdown, { async: false, gfm: true }), {
    USE_PROFILES: { html: true },
    FORBID_TAGS: ["style", "form", "button", "select", "textarea", "iframe", "video", "audio", "svg", "math"],
    FORBID_ATTR: ["style", "class", "id", "srcset"],
    ADD_DATA_URI_TAGS: ["img"],
  });
}

/** A top-level block. It parses again only when its own source changes, so a long answer costs its last paragraph per token. */
const Block = memo(function Block({ source }: { source: string }) {
  const markup = useMemo(() => html(source), [source]);
  return <div className="md-block" dangerouslySetInnerHTML={{ __html: markup }} />;
});

/** Links leave for the browser; the window itself never navigates. */
function follow(e: MouseEvent<HTMLDivElement>): void {
  const link = (e.target as HTMLElement).closest("a");
  if (!link) return;
  e.preventDefault();
  const href = link.getAttribute("href") ?? "";
  if (/^(https?|mailto):/i.test(href)) window.yard.openExternal(href);
}

export const Markdown = memo(function Markdown({ text }: { text: string }) {
  const blocks = useMemo(() => marked.lexer(text, { gfm: true }).flatMap((t) => (t.type === "space" ? [] : [t.raw])), [text]);
  return (
    <div className="md" onClick={follow}>
      {blocks.map((source, i) => (
        <Block key={i} source={source} />
      ))}
    </div>
  );
});
