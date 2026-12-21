import { createContext, createElement, memo, useContext, useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import ReactMarkdown, { type Components, type Options } from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
// The KaTeX stylesheet; vite.config.ts drops its woff and ttf fallbacks (woff2 only).
import "katex/dist/katex.min.css";
import "../highlight.css";
import {
  codeLanguage,
  codeText,
  hastText,
  hljsClassName,
  limitRenderWork,
  MATHML_TAGS,
  mathmlAttributes,
  pickAttributes,
  safeClassName,
  safeStyle,
  shownUrl,
  stripBidi,
  SVG_ATTRIBUTES,
  withoutFinalNewline,
  type HastNode,
} from "../lib/markdown";
import { useT } from "../i18n";
import { mayContainCode, mayContainMath, normalizeMathDelimiters, splitBlocks } from "../lib/markdownSource";
import { CopyButton } from "./CopyButton";
import { SaveCodeButton, type SaveStatus } from "./SaveCodeButton";

/**
 * Renders an assistant reply (ADR 0006). The reply is untrusted data:
 * - no `rehype-raw`: HTML in the text is shown as text, never as elements;
 * - links never become `<a>`: the text is followed by the URL as plain text, so nothing in the
 *   WebView can be navigated to or clicked through;
 * - images never become `<img>`: alt text and URL are shown as text, so nothing is fetched;
 * - only the elements below are allowed at all.
 *
 * ADR 0007 adds syntax highlighting and math, both produced by rehype plugins (never from raw
 * HTML): code tokens are rendered by `renderTokens` as `span`s with `hljs-*` classes only, and the
 * KaTeX output (`span`, MathML, and the `svg`/`path`/`line` of radicals and arrows) goes through
 * components that keep a short list of attributes and drop everything else (`href`, `src`,
 * `on*`, `title`, free-form styles).
 */
const ALLOWED = [
  "p", "br", "strong", "em", "del", "code", "pre", "ul", "ol", "li", "blockquote", "hr",
  "h1", "h2", "h3", "h4", "h5", "h6", "table", "thead", "tbody", "tr", "th", "td",
  "input", "a", "img", "sup", "section",
  // ADR 0007: KaTeX output. `a` and `img` stay in the list only because components replace them.
  "span", "svg", "path", "line", ...MATHML_TAGS,
];

const muted = "text-muted";

function asNode(node: unknown): HastNode | undefined {
  return node as HastNode | undefined;
}

/** Headings stay headings for assistive technology, without the browser's large default styles. */
const heading = (level: number, size: string): Components["h1"] =>
  function Heading({ children, className }) {
    // remark-gfm marks the footnote section's label as screen-reader-only: keep it that way.
    const hidden = typeof className === "string" && className.split(" ").includes("sr-only");
    return (
      <p role="heading" aria-level={level} className={hidden ? "sr-only" : `mt-3 mb-1 font-semibold ${size}`}>
        {children}
      </p>
    );
  };

type Align = "left" | "right" | "center";
const ALIGN_CLASS: Record<Align, string> = { left: "text-left", right: "text-right", center: "text-center" };
/** Column alignment arrives as `style={{ textAlign }}` (or `align`); only the three known values are used. */
function alignClass(props: { align?: unknown; style?: { textAlign?: unknown } }): string {
  const value = props.style?.textAlign ?? props.align;
  return value === "right" || value === "center" ? ALIGN_CLASS[value] : ALIGN_CLASS.left;
}

/** A KaTeX element rendered with only the attributes of `pick`; children stay. */
const katexElement =
  (tag: string, pick: (props: Record<string, unknown>) => Record<string, string>) =>
  function KatexElement(props: Record<string, unknown>): ReactNode {
    return createElement(tag, pick(props), props.children as ReactNode);
  };

const mathComponents: Record<string, (props: Record<string, unknown>) => ReactNode> = {
  span: function KatexSpan(props) {
    const className = safeClassName(props.className);
    const style = safeStyle(props.style);
    // KaTeX hides its visual HTML from assistive technology (the MathML is read instead).
    const hidden = props["aria-hidden"] === true || props["aria-hidden"] === "true" || props.ariaHidden === true || props.ariaHidden === "true";
    return (
      <span {...(className && { className })} {...(style && { style })} {...(hidden && { "aria-hidden": "true" as const })}>
        {props.children as ReactNode}
      </span>
    );
  },
  svg: function KatexSvg(props) {
    const style = safeStyle(props.style);
    return createElement(
      "svg",
      { ...pickAttributes(props, SVG_ATTRIBUTES.svg), "aria-hidden": "true", focusable: "false", ...(style && { style }) },
      props.children as ReactNode,
    );
  },
  path: katexElement("path", (p) => pickAttributes(p, SVG_ATTRIBUTES.path)),
  line: katexElement("line", (p) => pickAttributes(p, SVG_ATTRIBUTES.line)),
  ...Object.fromEntries(MATHML_TAGS.map((tag) => [tag, katexElement(tag, mathmlAttributes)])),
};

const components = {
  ...mathComponents,
  a({ node, href, children }) {
    const url = href ?? "";
    // In-page anchors (footnotes) have nowhere to go: show only their text.
    if (url === "" || url.startsWith("#")) return <span>{children}</span>;
    // Plain text only: bidirectional controls must not reorder what the user reads.
    const text = stripBidi(hastText(asNode(node)));
    const sameAsText = text.trim() === stripBidi(url).trim();
    return (
      <span>
        {!sameAsText && <span className="underline decoration-dotted">{text}</span>}
        <span className={`${muted} break-all`}>{sameAsText ? shownUrl(url) : ` (${shownUrl(url)})`}</span>
      </span>
    );
  },
  img: function MarkdownImage({ alt, src }: { alt?: string; src?: string }) {
    const t = useT().chat.code;
    const url = src ?? "";
    return <span className={`${muted} break-all`}>{t.image(alt ? stripBidi(alt) : null, url ? shownUrl(url) : null)}</span>;
  },
  pre({ node }) {
    const code = asNode(node)?.children?.find((c) => c.type === "element" && c.tagName === "code");
    return <CodeBlock language={codeLanguage(code)} code={codeText(code)} tokens={withoutFinalNewline(code?.children)} />;
  },
  code({ children }) {
    return (
      <code className="rounded bg-sunken px-1 py-0.5 font-mono text-[12px] break-words">
        {children}
      </code>
    );
  },
  p: ({ children }) => <p className="my-2">{children}</p>,
  ul: ({ children }) => <ul className="my-2 list-disc pl-5">{children}</ul>,
  ol: ({ children, start }) => (
    <ol start={typeof start === "number" ? start : undefined} className="my-2 list-decimal pl-5">
      {children}
    </ol>
  ),
  li: ({ children }) => <li className="my-0.5">{children}</li>,
  blockquote: ({ children }) => (
    <blockquote className="my-2 border-l-2 border-control pl-3">{children}</blockquote>
  ),
  hr: () => <hr className="my-3 border-line" />,
  h1: heading(1, "text-[16px]"),
  h2: heading(2, "text-[15px]"),
  h3: heading(3, "text-[14px]"),
  h4: heading(4, "text-[13px]"),
  h5: heading(5, "text-[13px]"),
  h6: heading(6, "text-[13px]"),
  strong: ({ children }) => <strong className="font-semibold">{children}</strong>,
  table: function MarkdownTable({ children }: { children?: ReactNode }) {
    const t = useT().chat.code;
    return (
      <div
        tabIndex={0}
        role="region"
        aria-label={t.table}
        className="my-2 overflow-x-auto p-px focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
      >
        <table className="border-collapse text-[12px]">{children}</table>
      </div>
    );
  },
  th: ({ children, ...props }) => (
    <th className={`border border-line px-2 py-1 font-semibold ${alignClass(props)}`}>
      {children}
    </th>
  ),
  td: ({ children, ...props }) => (
    <td className={`border border-line px-2 py-1 ${alignClass(props)}`}>{children}</td>
  ),
  input: function MarkdownCheckbox({ type, checked }: { type?: string; checked?: boolean }) {
    const t = useT().chat.code;
    if (type !== "checkbox") return null;
    return (
      <input
        type="checkbox"
        checked={checked === true}
        disabled
        readOnly
        aria-label={checked === true ? t.done : t.notDone}
        className="mr-1.5 align-middle"
      />
    );
  },
} as Components;

/**
 * The highlighted tokens of a code block: text, and `span`s with `hljs-*` classes. Any other node
 * is reduced to its text, so nothing but spans can come out of the highlighter.
 */
function renderTokens(nodes: readonly HastNode[] | undefined, depth = 0): ReactNode[] {
  return (nodes ?? []).map((node, index) => {
    if (node.type === "text") return node.value ?? "";
    if (node.type === "element" && node.tagName === "span" && depth < 20) {
      const className = hljsClassName(node.properties?.className);
      return (
        <span key={index} {...(className && { className })}>
          {renderTokens(node.children, depth + 1)}
        </span>
      );
    }
    return hastText(node);
  });
}

function CodeBlock({ language, code, tokens }: { language: string | null; code: string; tokens?: HastNode[] }) {
  const t = useT().chat;
  const name = language ?? t.code.code;
  const [saved, setSaved] = useState<SaveStatus | null>(null);
  const streaming = useContext(StreamingContext);
  return (
    <div className="my-2 overflow-hidden rounded-lg border border-line">
      <div className="flex items-center justify-between bg-sunken px-2 py-0.5">
        <span className={`text-[11px] ${muted}`}>{name}</span>
        <span className="flex items-center gap-0.5">
          <CopyButton text={code} label={t.code.copy(language)} what={t.code.copyWhat(language)} />
          <SaveCodeButton code={code} language={language} disabled={streaming} onStatus={setSaved} />
        </span>
      </div>
      <div role="status" aria-live="polite" className="selectable px-2 text-[11px] break-all empty:hidden">
        {saved?.kind === "saved" && <span className="text-ok">{t.code.savedTo(saved.path)}</span>}
      </div>
      {saved?.kind === "error" && (
        <p role="alert" className="selectable px-2 text-[11px] break-words text-danger">
          {saved.message}
        </p>
      )}
      <pre
        tabIndex={0}
        role="region"
        aria-label={t.code.region(language)}
        className="overflow-x-auto px-3 py-2 font-mono text-[12px] leading-snug focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none focus-visible:ring-inset"
      >
        <code className="hljs">{tokens ? renderTokens(tokens) : code}</code>
      </pre>
    </div>
  );
}

/** ADR 0007: KaTeX never runs `\href`, `\url`, `\includegraphics` or `\htmlClass` (trust off); invalid TeX stays as text. */
export const KATEX_OPTIONS = {
  trust: false,
  strict: "ignore",
  maxSize: 20,
  maxExpand: 500,
  throwOnError: false,
} as const;

/** True while the reply is still streaming: saving a code block waits until it is complete. */
const StreamingContext = createContext(false);

// A single `$` is never math, so prices and shell variables ("$5 and $10", "$HOME") stay text.
// `$$…$$` is math; `\(…\)` and `\[…\]` are rewritten to it by `normalizeMathDelimiters`.
const remarkPlugins: Options["remarkPlugins"] = [remarkGfm, [remarkMath, { singleDollarTextMath: false }]];
const rehypeLimits = () => (tree: unknown) => {
  limitRenderWork(tree as HastNode);
};

/*
 * KaTeX and the highlighter (with its languages) are loaded on first use: only when a reply
 * contains math or a fenced code block. Until they are loaded the reply renders without them.
 */
type Plugin = NonNullable<Options["rehypePlugins"]>[number];
const renderers: { katex: Plugin | null; highlight: Plugin | null } = { katex: null, highlight: null };
let mathLoad: Promise<void> | null = null;
let codeLoad: Promise<void> | null = null;
let version = 0;
const listeners = new Set<() => void>();
const changed = () => {
  version += 1;
  cachedPlugins = null;
  for (const l of listeners) l();
};
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => listeners.delete(listener);
};
const getVersion = () => version;

function loadMath(): Promise<void> {
  mathLoad ??= import("rehype-katex").then(
    (m) => {
      renderers.katex = [m.default, KATEX_OPTIONS];
      changed();
    },
    () => {
      mathLoad = null; // try again next time; the reply stays readable as text
    },
  );
  return mathLoad;
}

function loadCode(): Promise<void> {
  // Highlighting only for blocks with a language; no auto-detection (cost, false guesses).
  codeLoad ??= import("rehype-highlight").then(
    (m) => {
      renderers.highlight = [m.default, { detect: false }];
      changed();
    },
    () => {
      codeLoad = null;
    },
  );
  return codeLoad;
}

/** Loads KaTeX and the highlighter now (tests render synchronously and need them up front). */
export function preloadRenderers(): Promise<void> {
  return Promise.all([loadMath(), loadCode()]).then(() => undefined);
}

let cachedPlugins: Options["rehypePlugins"] | null = null;
function rehypePlugins(): Options["rehypePlugins"] {
  cachedPlugins ??= [
    rehypeLimits,
    ...(renderers.katex ? [renderers.katex] : []),
    ...(renderers.highlight ? [renderers.highlight] : []),
  ];
  return cachedPlugins;
}

// The default transform would blank "unsafe" URLs; they are only ever shown as text here.
const keepUrl = (url: string) => url;

/** One parsed piece of a reply. `version` changes when KaTeX or the highlighter has loaded. */
const Block = memo(function Block({ content }: { content: string; version: number }) {
  return (
    <ReactMarkdown
      remarkPlugins={remarkPlugins}
      rehypePlugins={rehypePlugins()}
      components={components}
      allowedElements={ALLOWED}
      unwrapDisallowed
      urlTransform={keepUrl}
    >
      {content}
    </ReactMarkdown>
  );
});

/**
 * A reply. While it streams it is rendered as top-level blocks: finished blocks keep their
 * rendered output and only the last one is parsed again for each update. Once complete it is
 * rendered in one piece (so footnotes and reference links resolve across blocks).
 */
export const Markdown = memo(function Markdown({ content, streaming = false }: { content: string; streaming?: boolean }) {
  const loaded = useSyncExternalStore(subscribe, getVersion, getVersion);
  const source = normalizeMathDelimiters(content);
  const needsMath = mayContainMath(source);
  const needsCode = mayContainCode(source);
  useEffect(() => {
    if (needsMath && !renderers.katex) void loadMath();
    if (needsCode && !renderers.highlight) void loadCode();
  }, [needsMath, needsCode]);
  const blocks = streaming ? splitBlocks(source) : [source];
  return (
    <StreamingContext.Provider value={streaming}>
      <div className="sky-markdown [&>*:first-child]:mt-0 [&>*:last-child]:mb-0">
        {blocks.map((block, index) => (
          <Block key={index} content={block} version={loaded} />
        ))}
      </div>
    </StreamingContext.Provider>
  );
});
