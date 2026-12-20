import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeAll, describe, expect, it } from "vitest";
import { Markdown, preloadRenderers } from "../components/Markdown";

const render = (content: string, streaming = false) =>
  renderToStaticMarkup(createElement(Markdown, { content, streaming }));

// KaTeX and the highlighter are loaded on first use in the app; here they are loaded up front.
beforeAll(async () => {
  await preloadRenderers();
});

/**
 * The real markup tags of rendered output. Text is escaped by React (`&lt;`), so a `<` in the
 * output always starts an element: text that merely looks like HTML is not matched.
 */
const markupTags = (html: string) => html.match(/<[^>]*>/g)?.join("\n") ?? "";


/** The text of rendered markup: tags removed, entities left escaped. */
const visibleText = (html: string) => html.replace(/<[^>]*>/g, "");

/** Elements that could navigate, fetch or run something. */
const DANGEROUS_TAG = /<(a|img|script|iframe|object|embed|form|style|link|meta|base|svg|video|audio|source)[\s>/]/i;
const URL_ATTRIBUTE = /\s(href|src|srcset|action|formaction|xlink:href)=/i;
const EVENT_ATTRIBUTE = /\son[a-z]+=/i;

describe("Markdown rendering of untrusted model output", () => {
  it("renders ordinary Markdown", () => {
    const html = render("# Title\n\nSome **bold**, *italic* and `code`.\n\n- one\n- two\n\n1. a\n2. b");
    expect(html).toContain("<strong");
    expect(html).toContain("<em>");
    expect(html).toContain("<ul");
    expect(html).toContain("<ol");
    expect(html).toContain("Title");
  });

  it("renders GFM tables, strikethrough and task lists", () => {
    const html = render("| a | b |\n|---|---|\n| 1 | 2 |\n\n~~gone~~\n\n- [x] done\n- [ ] todo");
    expect(html).toContain("<table");
    expect(html).toContain("<del>");
    expect(html).toContain('type="checkbox"');
    expect(html).toContain("disabled");
  });

  it("shows raw HTML as text, never as elements", () => {
    const payloads = [
      "<script>alert(1)</script>",
      '<img src=x onerror="alert(1)">',
      '<a href="https://evil.example">click</a>',
      '<iframe src="https://evil.example"></iframe>',
      '<form action="https://evil.example"><input name=x></form>',
      '<svg onload="alert(1)"></svg>',
      "<style>body{display:none}</style>",
      '<div onclick="alert(1)">x</div>',
    ];
    for (const payload of payloads) {
      const html = render(`before\n\n${payload}\n\nafter`);
      expect(html, payload).not.toMatch(DANGEROUS_TAG);
      expect(markupTags(html), payload).not.toMatch(URL_ATTRIBUTE);
      expect(markupTags(html), payload).not.toMatch(EVENT_ATTRIBUTE);
      expect(html, payload).toContain("&lt;");
    }
  });

  it("shows inline raw HTML as text too", () => {
    const html = render('Hello <img src="https://evil.example/x.png" onerror="alert(1)"> world');
    expect(html).not.toMatch(DANGEROUS_TAG);
    expect(markupTags(html)).not.toMatch(URL_ATTRIBUTE);
  });

  it("shows a link as text followed by its URL, without an anchor", () => {
    const html = render("[the docs](https://example.com/docs)");
    expect(html).not.toMatch(DANGEROUS_TAG);
    expect(markupTags(html)).not.toMatch(URL_ATTRIBUTE);
    expect(html).toContain("the docs");
    expect(html).toContain("(https://example.com/docs)");
  });

  it("does not make javascript: or data: links clickable", () => {
    for (const url of ["javascript:alert(1)", "data:text/html,<script>alert(1)</script>", "file:///etc/passwd"]) {
      const html = render(`[go](${url}) and <${url.startsWith("data") ? "https://x.example" : url}>`);
      expect(html, url).not.toMatch(DANGEROUS_TAG);
      expect(markupTags(html), url).not.toMatch(URL_ATTRIBUTE);
    }
  });

  it("shows an autolinked URL once, as text", () => {
    const html = render("see https://example.com/a for details");
    expect(html).not.toMatch(DANGEROUS_TAG);
    expect(html.split("https://example.com/a")).toHaveLength(2);
  });

  it("does not load images: alt text and URL are shown as text", () => {
    const html = render("![a cat](https://tracker.example/pixel.png)");
    expect(html).not.toMatch(DANGEROUS_TAG);
    expect(markupTags(html)).not.toMatch(URL_ATTRIBUTE);
    expect(html).toContain("a cat");
    expect(html).toContain("https://tracker.example/pixel.png");
  });

  it("does not load reference-style or data: images either", () => {
    const html = render("![x][r]\n\n[r]: https://tracker.example/p.png\n\n![y](data:image/png;base64,AAAA)");
    expect(html).not.toMatch(DANGEROUS_TAG);
    expect(markupTags(html)).not.toMatch(URL_ATTRIBUTE);
  });

  it("renders footnote links without anchors", () => {
    const html = render("text[^1]\n\n[^1]: the note");
    expect(html).not.toMatch(DANGEROUS_TAG);
    expect(markupTags(html)).not.toMatch(URL_ATTRIBUTE);
  });

  it("renders a code block with a language label, a Copy button and the code as text", () => {
    const html = render("```ts\nconst a = '<b>';\n```");
    expect(html).toContain(">ts<");
    expect(html).toContain('aria-label="Copy ts code"');
    expect(html).toContain("Copy");
    // The code is highlighted (split into spans), but its text is intact and escaped.
    expect(visibleText(html)).toContain("const a = &#x27;&lt;b&gt;&#x27;;");
    expect(html).not.toMatch(DANGEROUS_TAG);
  });

  it("labels a code block without a language 'code'", () => {
    const html = render("```\nplain\n```");
    expect(html).toContain(">code<");
    expect(html).toContain('aria-label="Copy code"');
  });

  it("ignores a hostile language string", () => {
    const html = render('```"><script>alert(1)</script>\nx\n```');
    expect(html).not.toMatch(DANGEROUS_TAG);
  });

  it("copes with unfinished Markdown while streaming", () => {
    expect(() => render("```ts\nconst a =")).not.toThrow();
    expect(() => render("| a | b |\n|---")).not.toThrow();
    expect(() => render("**bold [link](http")).not.toThrow();
  });

  it("keeps the start number of an ordered list", () => {
    expect(render("3. three\n4. four")).toContain('<ol start="3"');
    expect(render("1. one\n2. two")).not.toContain("start=");
  });

  it("keeps table column alignment and makes the table a labelled, focusable region", () => {
    const html = render("| l | c | r | d |\n|:--|:-:|--:|---|\n| 1 | 2 | 3 | 4 |");
    expect(html).toContain('role="region"');
    expect(html).toContain('aria-label="Table"');
    expect(html).toContain('tabindex="0"');
    const cells = html.match(/<t[hd] class="[^"]*"/g) ?? [];
    expect(cells).toHaveLength(8);
    const align = (cell: string) => /text-(left|center|right)/.exec(cell)?.[1];
    expect(cells.map(align)).toEqual(["left", "center", "right", "left", "left", "center", "right", "left"]);
    expect(html).not.toContain("style=");
  });

  it("renders headings with role=heading and their level", () => {
    const html = render("# One\n\n### Three\n\n###### Six");
    expect(html).toMatch(/<p role="heading" aria-level="1"[^>]*>One</);
    expect(html).toMatch(/<p role="heading" aria-level="3"[^>]*>Three</);
    expect(html).toMatch(/<p role="heading" aria-level="6"[^>]*>Six</);
    expect(html).not.toMatch(/<h[1-6][\s>]/);
  });

  it("keeps the footnote label screen-reader-only", () => {
    const html = render("text[^1]\n\n[^1]: the note");
    const label = /<p role="heading"[^>]*>Footnotes<\/p>/.exec(html)?.[0] ?? "";
    expect(label).toContain("sr-only");
    expect(label).not.toContain("font-semibold");
    expect(render("## Footnotes")).not.toContain("sr-only");
  });

  it("makes a code block a labelled, focusable region", () => {
    const html = render("```ts\nlet a = 1;\n```");
    expect(html).toMatch(/<pre[^>]*role="region"/);
    expect(html).toMatch(/<pre[^>]*aria-label="ts code"/);
    expect(html).toMatch(/<pre[^>]*tabindex="0"/);
  });

  it("strips bidirectional controls from link text, URLs and image alt text", () => {
    const bidi = "\u202e";
    const link = render(`[pay${bidi}fdp.exe](https://example.com/${bidi}gpj.exe)`);
    expect(link).not.toContain(bidi);
    expect(link).toContain("payfdp.exe");
    // The Markdown parser already percent-encodes the control in the URL: it is visible, not acting.
    expect(link).toContain("https://example.com/%E2%80%AEgpj.exe");
    const image = render(`![a${bidi}b](https://x.example/${bidi}p.png)`);
    expect(image).not.toContain(bidi);
    expect(render(`https://example.com/a\u2066b`)).not.toContain("\u2066");
  });
});

describe("syntax highlighting (ADR 0007)", () => {
  it("wraps tokens of a known language in spans with hljs classes", () => {
    const html = render("```ts\nconst a = 1; // note\n```");
    expect(html).toContain('<span class="hljs-keyword">const</span>');
    expect(html).toContain('class="hljs-comment"');
    expect(html).toContain('<code class="hljs">');
  });

  it("does not guess the language of a block without one", () => {
    const html = render("```\nconst a = 1; function f() { return 2 }\n```");
    expect(html).not.toContain("hljs-");
  });

  it("leaves an unknown language unhighlighted without failing", () => {
    const html = render("```nosuchlang\nfoo bar\n```");
    expect(html).not.toContain("hljs-");
    expect(visibleText(html)).toContain("foo bar");
  });

  it("only ever emits spans with hljs classes inside the code", () => {
    const code = render("```html\n<a href=\"https://evil.example\" onclick=\"x()\">t</a><script>alert(1)</script>\n```");
    const inside = /<code class="hljs">([\s\S]*?)<\/code>/.exec(code)?.[1] ?? "";
    const tags = inside.match(/<[^>]*>/g) ?? [];
    expect(tags.length).toBeGreaterThan(0);
    for (const tag of tags) expect(tag, tag).toMatch(/^(<span class="hljs(-[a-z_]+)*( hljs(-[a-z_]+)*)*">|<\/span>)$/);
    expect(visibleText(inside)).toContain("&lt;script&gt;");
    expect(code).not.toMatch(DANGEROUS_TAG);
    expect(markupTags(code)).not.toMatch(URL_ATTRIBUTE);
    expect(markupTags(code)).not.toMatch(EVENT_ATTRIBUTE);
  });

  it("gives every code block a Save button named after its language", () => {
    expect(render("```py\nx = 1\n```")).toContain('aria-label="Save py code as a file"');
    expect(render("```\nplain\n```")).toContain('aria-label="Save code as a file"');
    expect(render("```py\nx = 1\n```")).toContain(">Save</button>");
  });

  it("keeps the code text complete (copy and save use it)", () => {
    const html = render("```python\ndef f(x):\n    return x * 2\n```");
    expect(visibleText(html)).toContain("def f(x):\n    return x * 2");
  });
});

describe("math rendering (ADR 0007)", () => {
  /** Whatever the TeX is, the DOM gets no link, image, form or script and no URL or event attribute. */
  const expectInert = (html: string, label: string) => {
    expect(html, label).not.toMatch(/<(a|img|script|iframe|object|embed|form|style|link|meta|base|video|audio|source|use|foreignObject|image)[\s>/]/i);
    expect(markupTags(html), label).not.toMatch(URL_ATTRIBUTE);
    expect(markupTags(html), label).not.toMatch(EVENT_ATTRIBUTE);
    expect(markupTags(html), label).not.toMatch(/\s(title|id|xmlns|xlink:[a-z]+|data-[a-z-]+)=/i);
    expect(markupTags(html), label).not.toMatch(/url\(|javascript:|expression\(/i);
  };

  it("renders inline and display math with KaTeX markup", () => {
    const html = render("Euler: $$e^{i\\pi}+1=0$$\n\n$$\n\\frac{a}{b}\n$$");
    expect(html).toContain('class="katex"');
    expect(html).toContain("katex-display");
    expect(html).toContain("<math");
    expect(html).toContain("<mfrac");
    expectInert(html, "plain math");
  });

  it("renders roots and arrows (their SVG keeps only drawing attributes)", () => {
    const html = render("$$\\sqrt{x}$$ and $$\\xrightarrow{a}$$ and $$\\cancel{x}$$");
    expect(html).toContain("<svg");
    expect(html).toContain("<path");
    for (const tag of html.match(/<svg[^>]*>/g) ?? []) {
      expect(tag).toMatch(/^<svg( (width|height|viewBox|preserveAspectRatio|aria-hidden|focusable)="[^"]*")*>$/);
    }
    expectInert(html, "svg math");
  });

  it("never turns \\href, \\url, \\includegraphics or \\htmlId into links, images or ids", () => {
    const payloads = [
      "$$\\href{https://evil.example}{click}$$",
      "$$\\href{javascript:alert(1)}{x}$$",
      "$$\\url{https://evil.example/track.png}$$",
      "$$\\includegraphics{https://evil.example/pixel.png}$$",
      "$$\\includegraphics[width=1em]{data:image/png;base64,AAAA}$$",
      "$$\\htmlId{x}{y}$$",
      "$$\\htmlClass{sr-only}{y}$$",
      "$$\\htmlStyle{position:fixed}{y}$$",
      "$$\\htmlData{a=b}{y}$$",
      "$$\n\\href{https://evil.example}{\\text{big}}\n$$",
    ];
    for (const payload of payloads) {
      const html = render(`before\n\n${payload}\n\nafter`);
      expectInert(html, payload);
      expect(html, payload).not.toContain("evil.example\"");
    }
  });

  it("shows invalid TeX as its source text instead of failing", () => {
    expect(() => render("$$\\frac{1}$$ $$\\bad{$$ $$ \\begin{x} $$")).not.toThrow();
    const html = render("$$\\bad{$$");
    expect(html).toContain("katex-error");
    expect(visibleText(html)).toContain("\\bad{");
    expectInert(html, "invalid");
  });

  it("limits sizes and macro expansion", () => {
    const html = render("$$\\rule{9999em}{9999em}$$ and $$\\def\\a{\\a\\a}\\a$$");
    expectInert(html, "limits");
    expect(html).not.toMatch(/(width|height):\s*9999/);
  });

  it("does not let math syntax inside code blocks or inline code render", () => {
    const html = render("`$$x$$`\n\n```\n$$y$$\n```");
    expect(html).not.toContain("katex");
  });

  it("keeps existing escaping: HTML next to math stays text", () => {
    const html = render('$$x$$ <img src=x onerror="alert(1)">');
    expect(html).not.toMatch(/<img/i);
    expect(markupTags(html)).not.toMatch(EVENT_ATTRIBUTE);
  });
});

describe("math delimiters (single $ is text)", () => {
  it("keeps prices and shell variables as text", () => {
    for (const text of ["It costs $5 and $10.", "Use $HOME and $PATH here.", "From $1,000 to $2,000"]) {
      const html = render(text);
      expect(html, text).not.toContain("katex");
      expect(visibleText(html), text).toContain(text.split(" ")[0] ?? "");
    }
    expect(visibleText(render("It costs $5 and $10."))).toContain("$5 and $10");
    expect(visibleText(render("Use $HOME and $PATH here."))).toContain("$HOME and $PATH");
  });

  it("renders $$…$$, \\(…\\) and \\[…\\]", () => {
    const inline = render("Inline $$a^2$$ here.");
    expect(inline).toContain('class="katex"');
    expect(inline).not.toContain("katex-display");
    const paren = render("Euler: \\(e^{i\\pi}+1=0\\) holds.");
    expect(paren).toContain('class="katex"');
    expect(visibleText(paren)).not.toContain("\\(");
    const bracket = render("Then:\n\n\\[\n\\frac{a}{b}\n\\]\n\nDone.");
    expect(bracket).toContain("katex-display");
    expect(bracket).toContain("<mfrac");
    const oneLine = render("\\[ x^2 \\]");
    expect(oneLine).toContain("katex-display");
  });

  it("leaves \\( and \\[ inside code untouched", () => {
    const html = render("`\\(x\\)` and\n\n```\n\\[y\\]\n```");
    expect(html).not.toContain("katex");
    expect(visibleText(html)).toContain("\\(x\\)");
    expect(visibleText(html)).toContain("\\[y\\]");
  });

  it("hides KaTeX's visual HTML from assistive technology (the MathML is read)", () => {
    const html = render("$$x+1$$");
    expect(html).toMatch(/<span class="katex-html" aria-hidden="true">/);
    expect(html).toContain("<math");
  });

  it("renders array column lines (border styles are kept)", () => {
    const html = render("$$\n\\begin{array}{c|c} a & b \\end{array}\n$$");
    expect(html).toMatch(/border-right-style:\s*solid/);
  });
});

describe("rendering limits", () => {
  it("does not highlight a code block over 30 KB", () => {
    const big = "const a = 1;\n".repeat(2600); // about 33 KB
    const html = render("```ts\n" + big + "```");
    expect(html).not.toContain("hljs-keyword");
    expect(html).toContain(">ts<");
    const small = render("```ts\nconst a = 1;\n```");
    expect(small).toContain("hljs-keyword");
  });

  it("typesets at most 100 formulas; the rest stay TeX source", () => {
    const formulas = Array.from({ length: 105 }, (_, i) => `$$x_{${i}}$$`).join(" ");
    const html = render(formulas);
    expect(html.match(/class="katex"/g)).toHaveLength(100);
    expect(visibleText(html)).toContain("x_{104}");
  });
});

describe("streaming", () => {
  it("renders the same reply in blocks while streaming", () => {
    const reply = "# Title\n\nFirst paragraph.\n\n- a\n- b\n\n```ts\nconst a = 1;\n\nconst b = 2;\n```\n\nLast";
    const streamed = render(reply, true);
    const squash = (html: string) => visibleText(html).replace(/\s+/g, "");
    // Only the whitespace between top-level elements differs.
    expect(squash(streamed)).toBe(squash(render(reply)));
    expect(streamed).toContain('role="heading"');
    expect(streamed).toContain("<ul");
  });

  it("disables saving code while the reply streams", () => {
    expect(render("```py\nx = 1\n```", true)).toMatch(/<button[^>]*aria-label="Save py code as a file"[^>]*disabled=""/);
    expect(render("```py\nx = 1\n```", false)).not.toMatch(/<button[^>]*aria-label="Save py code as a file"[^>]*disabled=""/);
  });
});
