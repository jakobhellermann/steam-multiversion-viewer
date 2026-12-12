// TODO(ai-review): review for style and correctness
//
// Markers the backend's `unity::markers` emits as JSON strings
// `"__MARK__<type>␞<payload>"` inside the object dump, rendered here
// after shiki:
//
// - `pptr`: `<ref>␞<target>␞<type>␞<file>` (Unity PPtr)
// - `classref`: `<ref>␞<name>␞<file>`, `<ref>` is a `type:<FQN>` hash
//   into the decompiled assembly
// - `color`: `r,g,b,a` float components
// - `enum`: `<label>␞<value>␞<ref>␞<file>`, `<label>` empty without a
//   matching literal
// - `shape`: polygons `|`-joined, points `;`-joined, each `x,y`

import type { TextLink } from "../../data/api";
import { type CodeLink, escHTML } from "../../lib/syntax";
import type { FileLocator } from "./types";

const MARK_PREFIX = "__MARK__";
const MARK_SEP = "␞";
// `[^"]*` suffices: a JSON string can't contain a raw `"`.
const MARKER_RE = new RegExp(`"${MARK_PREFIX}([a-z]+)${MARK_SEP}([^"]*)"`, "g");

/// Post-shiki HTML rewrite that replaces markers with their rendering.
export function makePostProcess(
  locator: FileLocator,
  isLocalRefInTree: (ref: string) => boolean,
  /// Set for a one-sided diff body, which has no `+`/`-` gutter to read the side from.
  side?: "base" | "target",
): (html: string) => string {
  const renderers = makeRenderers(locator, isLocalRefInTree, side);
  return (html) => applyMarkers(html, renderers);
}

/// Diff variant: links on `-` lines resolve against `target`, all others
/// against `base`. Markers carry no side, so an unchanged ref doesn't
/// diff; the side comes from the gutter.
export function makeDiffPostProcess(
  base: FileLocator,
  target: FileLocator,
  isLocalRefInTree: (ref: string) => boolean,
): (html: string) => string {
  const renderBase = makeRenderers(base, isLocalRefInTree, "base");
  const renderTarget = makeRenderers(target, isLocalRefInTree, "target");
  return (html) =>
    html
      .split("\n")
      .map((line) => applyMarkers(line, isRemovalLine(line) ? renderTarget : renderBase))
      .join("\n");
}

type Renderers = {
  pptr: (payload: string) => string;
  classref: (payload: string) => string;
  enum: (payload: string) => string;
};

function makeRenderers(
  locator: FileLocator,
  isLocalRefInTree: (ref: string) => boolean,
  side?: "base" | "target",
): Renderers {
  return {
    pptr: makePptrRenderer(locator, isLocalRefInTree, side),
    classref: makeClassrefRenderer(locator),
    enum: makeEnumRenderer(locator),
  };
}

/// `archive:X/obj:5` → `archive:X/base:obj:5`.
function withSide(ref: string, side: "base" | "target" | undefined): string {
  if (!side) return ref;
  if (ref.startsWith("archive:")) {
    const slash = ref.indexOf("/");
    if (slash >= 0) return `${ref.slice(0, slash + 1)}${side}:${ref.slice(slash + 1)}`;
  }
  return `${side}:${ref}`;
}

function applyMarkers(html: string, renderers: Renderers): string {
  return html.replace(MARKER_RE, (whole: string, type: string, payload: string) => {
    switch (type) {
      case "pptr":
        return renderers.pptr(payload);
      case "classref":
        return renderers.classref(payload);
      case "enum":
        return renderers.enum(payload);
      case "color":
        return renderColor(payload);
      case "shape":
        return renderShape(payload);
      default:
        return whole;
    }
  });
}

/// First visible character after shiki's leading tags is `-`.
const REMOVAL_LINE_RE = /^(?:<[^>]*>)*-/;
function isRemovalLine(lineHtml: string): boolean {
  return REMOVAL_LINE_RE.test(lineHtml);
}

/// Anchors for the backend's text links: a row of this tree if it lists the
/// node, else the node's file on the link's diff side, else plain text.
export function makeCodeLinks(
  links: TextLink[],
  locators: { base: FileLocator; target?: FileLocator },
  isLocalRefInTree: (ref: string) => boolean,
): CodeLink[] {
  const hrefs = {
    base: makeFileHref(locators.base),
    target: locators.target ? makeFileHref(locators.target) : null,
  };
  const linkClass = "cursor-pointer underline decoration-slate-600 hover:decoration-sky-400";
  return links.flatMap(({ start, end, node_id, file, side }): CodeLink[] => {
    if (file === null) {
      const local = [withSide(node_id, side), node_id].find(isLocalRefInTree);
      if (local) {
        return [
          { start, end, attrs: { href: `#${local}`, "data-pptr-ref": local, class: linkClass } },
        ];
      }
      if (!side) return [];
    }
    const locator = side === "target" ? locators.target : locators.base;
    const fileHref = side === "target" ? hrefs.target : hrefs.base;
    if (!locator || !fileHref) {
      throw new Error(`text link on the ${side} side without a ${side} locator: ${node_id}`);
    }
    const attrs = {
      href: `${fileHref(file ?? locator.path)}#${node_id}`,
      "data-pptr-ref": node_id,
      "data-pptr-file": "1",
      class: linkClass,
    };
    return [{ start, end, attrs }];
  });
}

export function makeFileHref(locator: FileLocator): (depotPath: string) => string {
  const branchParam =
    locator.branch === "public" ? "" : `&branch=${encodeURIComponent(locator.branch)}`;
  return (depotPath) =>
    `/apps/${locator.appid}/depots/${locator.depotId}/manifests/${locator.manifestId}/file?path=${encodeURIComponent(depotPath)}${branchParam}`;
}

function makeClassrefRenderer(locator: FileLocator): (payload: string) => string {
  const fileHref = makeFileHref(locator);
  return (payload: string): string => {
    const [ref = "", name = "", file = ""] = payload.split(MARK_SEP);
    const label = escHTML(name);
    if (!ref || !file) {
      return `<span class="text-slate-400">${label}</span>`;
    }
    const href = `${escHTML(fileHref(file))}#${escHTML(ref)}`;
    return `<a href="${href}" data-pptr-ref="${escHTML(ref)}" data-pptr-file="1" class="cursor-pointer text-sky-400 underline decoration-sky-700 hover:decoration-sky-400 hover:text-sky-200">${label}</a>`;
  };
}

function makeEnumRenderer(locator: FileLocator): (payload: string) => string {
  const fileHref = makeFileHref(locator);
  return (payload: string): string => {
    const [label = "", value = "", ref = "", file = ""] = payload.split(MARK_SEP);
    const typeName = escHTML(ref.replace(/^type:/, ""));
    const href = `${escHTML(fileHref(file))}#${escHTML(ref)}`;
    const linkAttrs = `href="${href}" title="${typeName}" data-pptr-ref="${escHTML(ref)}" data-pptr-file="1"`;
    if (!label) {
      return `<a ${linkAttrs} class="cursor-pointer text-amber-400 underline decoration-amber-700 hover:decoration-amber-400">${escHTML(value)}</a>`;
    }
    return `<a ${linkAttrs} class="cursor-pointer text-sky-400 underline decoration-sky-700 hover:decoration-sky-400 hover:text-sky-200">${escHTML(label)}</a> <span class="text-slate-500">(${escHTML(value)})</span>`;
  };
}

function makePptrRenderer(
  locator: FileLocator,
  isLocalRefInTree: (ref: string) => boolean,
  side?: "base" | "target",
) {
  const fileHref = makeFileHref(locator);
  const shortFileLabel = (depotPath: string) => {
    const slash = depotPath.lastIndexOf("/");
    return slash >= 0 ? depotPath.slice(slash + 1) : depotPath;
  };
  return (payload: string): string => {
    const [ref = "", target = "", type = "", file = ""] = payload.split(MARK_SEP);
    // A null pptr in map-key position.
    if (!ref && !target && !type && !file) {
      return '<span class="text-slate-500">null</span>';
    }
    const ty = escHTML(type);
    const pathIdHint = (() => {
      const m = /^obj:(\d+)$/.exec(ref);
      return m ? ` <span class="text-slate-500">#${m[1]}</span>` : "";
    })();
    const hasResolvedName = target !== "" && !/^PathID=\d+$/.test(target);
    let label: string;
    let pathHint = "";
    if (file) {
      const shortFile = escHTML(shortFileLabel(file));
      if (hasResolvedName) {
        label = `${shortFile}<span class="text-slate-500">:</span> ${escHTML(target)}`;
      } else {
        label = shortFile;
        pathHint = pathIdHint;
      }
    } else {
      label = escHTML(target) || '<span class="text-slate-500">null</span>';
    }
    const suffix = `${ty ? ` <span class="text-slate-500">(${ty})</span>` : ""}${pathHint}`;
    if (!ref) {
      return `<span class="text-slate-400">${label}</span>${suffix}`;
    }
    // E.g. Transform refs while the tree only lists GameObjects.
    if (!file && !isLocalRefInTree(ref)) {
      return `<span class="text-slate-400">${label}</span>${suffix}`;
    }
    // The click handler routes `data-pptr-file` links through the router.
    const localRef = escHTML(withSide(ref, side));
    const linkAttrs = file
      ? `href="${escHTML(fileHref(file))}#${escHTML(ref)}" data-pptr-ref="${escHTML(ref)}" data-pptr-file="1"`
      : `href="#${localRef}" data-pptr-ref="${localRef}"`;
    return `<a ${linkAttrs} class="cursor-pointer text-sky-400 underline decoration-sky-700 hover:decoration-sky-400 hover:text-sky-200">${label}</a>${suffix}`;
  };
}

function renderColor(payload: string): string {
  const components = payload.split(",").map(Number);
  // Guards the inline style and title against injection.
  if (
    !/^[-0-9.,eE]+$/.test(payload) ||
    components.length !== 4 ||
    !components.every(Number.isFinite)
  ) {
    return `<span class="text-slate-400">${escHTML(payload)}</span>`;
  }
  // HDR components above 1 clamp: the swatch is a visual hint.
  const hex = `#${components
    .map((c) =>
      Math.round(Math.min(Math.max(c, 0), 1) * 255)
        .toString(16)
        .padStart(2, "0"),
    )
    .join("")}`;
  return `<span title="${payload}"><span class="inline-block h-[0.9em] w-[0.9em] mr-1 rounded-sm border border-slate-700/60" style="background-color: ${hex}; vertical-align: -0.08em"></span><span class="text-slate-300">${hex}</span></span>`;
}

/// A sprite's physics outline as inline SVG.
function renderShape(payload: string): string {
  // Guards the SVG markup against injection.
  if (!/^[-0-9.,;|eE]+$/.test(payload)) {
    return `<span class="text-slate-400">${escHTML(payload)}</span>`;
  }
  const polygons = payload
    .split("|")
    .map((poly) =>
      poly
        .split(";")
        .map((pt) => pt.split(",").map(Number))
        .filter((p) => p.length === 2 && Number.isFinite(p[0]) && Number.isFinite(p[1])),
    )
    .filter((poly) => poly.length > 0);
  const points = polygons.flat();
  if (points.length === 0) return `<span class="text-slate-400">(empty shape)</span>`;

  const xs = points.map((p) => p[0]);
  const ys = points.map((p) => p[1]);
  const [minX, maxX] = [Math.min(...xs), Math.max(...xs)];
  const [minY, maxY] = [Math.min(...ys), Math.max(...ys)];
  const w = maxX - minX || 1;
  const h = maxY - minY || 1;
  const pad = 4;
  const scale = (72 - 2 * pad) / Math.max(w, h);
  // Flip Y: Unity sprite space is y-up, SVG is y-down.
  const sx = (x: number) => (pad + (x - minX) * scale).toFixed(1);
  const sy = (y: number) => (pad + (maxY - y) * scale).toFixed(1);
  const svgW = (pad * 2 + w * scale).toFixed(0);
  const svgH = (pad * 2 + h * scale).toFixed(0);
  const polys = polygons
    .map(
      (poly) =>
        `<polygon points="${poly.map(([x, y]) => `${sx(x)},${sy(y)}`).join(" ")}" fill="rgba(56,189,248,0.15)" stroke="#38bdf8" stroke-width="1" />`,
    )
    .join("");
  const summary = `${polygons.length} ${polygons.length === 1 ? "polygon" : "polygons"}, ${points.length} pts`;
  return `<svg width="${svgW}" height="${svgH}" class="inline-block align-middle rounded-sm border border-slate-700/60 bg-slate-900/40"><title>${summary}</title>${polys}</svg>`;
}
