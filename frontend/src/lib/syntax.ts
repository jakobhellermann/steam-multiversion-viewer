// TODO(ai-review): review for style and correctness
import { createHighlighterCore, type HighlighterCore } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";

/// Shipped grammars, loaded on first use. `shiki/core` instead of the full bundle keeps
/// rolldown from emitting a chunk for each of its ~200 grammars.
const GRAMMARS = {
  xml: () => import("@shikijs/langs/xml"),
  json: () => import("@shikijs/langs/json"),
  lua: () => import("@shikijs/langs/lua"),
  ini: () => import("@shikijs/langs/ini"),
  csharp: () => import("@shikijs/langs/csharp"),
  diff: () => import("@shikijs/langs/diff"),
  glsl: () => import("@shikijs/langs/glsl"),
  cpp: () => import("@shikijs/langs/cpp"),
  playmakerfsm: () => import("./playmakerfsmGrammar"),
} as const;
export type Lang = keyof typeof GRAMMARS;

const THEME = "github-dark";

let highlighterPromise: Promise<HighlighterCore> | null = null;

/// App-wide shiki highlighter, without grammars until `ensureLang`.
export function getHighlighter(): Promise<HighlighterCore> {
  if (!highlighterPromise) {
    highlighterPromise = createHighlighterCore({
      themes: [import("@shikijs/themes/github-dark")],
      langs: [],
      // avoids the ~600KB oniguruma wasm chunk
      engine: createJavaScriptRegexEngine(),
    });
  }
  return highlighterPromise;
}

const loadedLangs = new Set<Lang>();

async function ensureLang(lang: Lang): Promise<void> {
  if (loadedLangs.has(lang)) return;
  const h = await getHighlighter();
  await h.loadLanguage(GRAMMARS[lang]());
  loadedLangs.add(lang);
}

const EXT_TO_LANG: Record<string, Lang> = {
  xml: "xml",
  xaml: "xml",
  svg: "xml",
  config: "xml",
  json: "json",
  jsonc: "json",
  lua: "lua",
  ini: "ini",
  cs: "csharp",
};

export function langForPath(path: string): Lang | null {
  const slash = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  const name = slash >= 0 ? path.slice(slash + 1) : path;
  const dot = name.lastIndexOf(".");
  if (dot < 0) return null;
  const ext = name.slice(dot + 1).toLowerCase();
  return EXT_TO_LANG[ext] ?? null;
}

const MIME_TO_LANG: Record<string, Lang> = {
  "text/x-diff": "diff",
  "text/x-csharp": "csharp",
  "application/x-csharp": "csharp",
  "application/json": "json",
  "text/xml": "xml",
  "application/xml": "xml",
  "text/x-lua": "lua",
  "text/x-glsl": "glsl",
  "text/x-metal": "cpp",
  "text/x-playmaker-fsm": "playmakerfsm",
};

export function langForMime(mime: string): Lang | null {
  return MIME_TO_LANG[mime.toLowerCase()] ?? null;
}

/// The JS regex engine compiles each rule's regex on first match, so loading a grammar alone
/// leaves part of the setup to the first real highlight.
const WARMUP_CODE: Partial<Record<Lang, string>> = {
  csharp: `using System;
public class A : B, IC {
  private static readonly int d = 1; // e
  public string F { get; set; } = "g";
  public override void H(int i) { if (i > 0) { return; } }
}`,
};

/// Loads and exercises `lang` while the content that needs it is still loading.
export function warmLang(lang: Lang) {
  void highlight(WARMUP_CODE[lang] ?? "", lang);
}

/// An `<a>` over `code.slice(start, end)`.
export type CodeLink = { start: number; end: number; attrs: Record<string, string> };

/// `code` as a highlighted `<pre>` HTML string.
export async function highlight(code: string, lang: Lang, links: CodeLink[] = []): Promise<string> {
  const [h] = await Promise.all([getHighlighter(), ensureLang(lang)]);
  const decorations = links.map(({ start, end, attrs }) => ({
    start,
    end,
    tagName: "a",
    properties: attrs,
    alwaysWrap: true,
  }));
  return h.codeToHtml(code, { lang, theme: THEME, decorations });
}

/// `code` as escaped HTML with `links` as anchors. `offset` is where `code` starts in the text
/// the link offsets refer to.
export function linkPlain(code: string, links: CodeLink[], offset = 0): string {
  let html = "";
  let pos = 0;
  for (const { start, end, attrs } of links) {
    const from = start - offset;
    const to = end - offset;
    if (from < pos || to > code.length) continue;
    const attrHtml = Object.entries(attrs)
      .map(([k, v]) => ` ${k}="${escAttr(v)}"`)
      .join("");
    html += `${escHTML(code.slice(pos, from))}<a${attrHtml}>${escHTML(code.slice(from, to))}</a>`;
    pos = to;
  }
  return html + escHTML(code.slice(pos));
}

export function escHTML(s: string): string {
  return s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}

function escAttr(s: string): string {
  return escHTML(s).replace(/"/g, "&quot;");
}
