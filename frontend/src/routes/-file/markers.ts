// TODO(ai-review): review for style and correctness
//
// Wire-format markers shared with the backend's `unity::markers`
// module. The backend emits each marker as a JSON string
//
//   __MARK__<type>␞<payload>
//
// inside the pretty-printed object dump. One regex on the post-shiki
// HTML matches every marker, then `renderMarker` dispatches on the
// type tag.
//
// Adding a new marker means three places: a type tag + format helper
// on the backend, an arm in the dump walker, and a matching case in
// `renderMarker` below.
//
// Currently shipped markers:
//
// - `pptr` — `__MARK__pptr␞<ref>␞<target>␞<type>␞<file>` (Unity PPtr).
//   Inside a structured-diff content body both sides emit byte-equal
//   markers — the per-side routing is taken from the unified-diff
//   `+`/`-` gutter, not baked into the marker shape.
// - `classref` — `__MARK__classref␞<ref>␞<name>␞<file>` (a managed
//   class reference, e.g. a MonoScript's `m_ClassName` linking into the
//   decompiled `Managed/<Assembly>.dll`; `<ref>` is a `type:<FQN>` hash
//   the dll structured-view jumps to). Always an external link, so it
//   reuses the pptr renderer's file→`?path=` / ref→`#hash` plumbing but
//   carries no pptr `(type)` suffix.
// - `color` — `__MARK__color␞#rrggbbaa` (rgba color).
// - `enum` — `__MARK__enum␞<label>␞<value>␞<ref>␞<file>` (enum field,
//   `<label>` empty without a matching literal).

import type { TextLink } from "../../data/api";
import { type CodeLink, escHTML } from "../../lib/syntax";
import type { FileLocator } from "./types";

const MARK_PREFIX = "__MARK__";
const MARK_SEP = "␞";
// `[^"]*` for the payload is enough because JSON strings can't contain
// raw `"` (it'd close the string) and `␞` is JSON-stringify-stable —
// shiki keeps the whole marker inside one string token.
const MARKER_RE = new RegExp(`"${MARK_PREFIX}([a-z]+)${MARK_SEP}([^"]*)"`, "g");

/// Compose a post-shiki HTML rewrite that swaps each marker for its
/// rendered HTML. Unknown types pass through untouched so a backend
/// that ships a marker before the frontend understands it doesn't
/// crash the page.
///
/// `isLocalRefInTree` decides whether a same-file pptr ref is a real
/// jump target (rendered as a link) or a dead one (rendered as plain
/// text). The backend filters most dead refs (self-transforms, etc)
/// but some — like Transform refs on components when the tree only
/// lists GameObjects — still come through with the marker shape.
export function makePostProcess(
  locator: FileLocator,
  isLocalRefInTree: (ref: string) => boolean,
  /// Diff side to tag local refs with. Set for a one-sided diff body
  /// (an added/removed node has no `+`/`-` gutter to read the side off,
  /// so the whole body belongs to one side). `undefined` in the
  /// single-file view, where refs carry no side.
  side?: "base" | "target",
): (html: string) => string {
  const renderers = makeRenderers(locator, isLocalRefInTree, side);
  return (html) => applyMarkers(html, renderers);
}

/// Diff variant: pptr links on a removed (`-`) line resolve against the
/// `target` manifest, everything else (added `+`, context, headers)
/// against `base`. Both diff sides emit byte-equal markers — an
/// unchanged ref must not show up as a change — so the side isn't in
/// the marker; we recover it per line from the unified-diff gutter.
/// Handles both shiki HTML (markup stripped to find the gutter) and the
/// plain pre-shiki fallback.
export function makeDiffPostProcess(
  base: FileLocator,
  target: FileLocator,
  isLocalRefInTree: (ref: string) => boolean,
): (html: string) => string {
  // Tag local refs with the side they were dumped from. A bare `obj:N`
  // is ambiguous when base and target reuse a path id for different
  // objects; the side lets the tree resolve to the right node id
  // (`base:`/`target:`/`mod:`) instead of guessing.
  const renderBase = makeRenderers(base, isLocalRefInTree, "base");
  const renderTarget = makeRenderers(target, isLocalRefInTree, "target");
  return (html) =>
    html
      .split("\n")
      .map((line) => applyMarkers(line, isRemovalLine(line) ? renderTarget : renderBase))
      .join("\n");
}

/// The per-locator renderers a marker can dispatch to. Bundled so both
/// the single-side and diff post-processors thread the same set through
/// `applyMarkers`. `color` needs no locator so it stays a free function.
type Renderers = {
  pptr: (payload: string) => string;
  classref: (payload: string) => string;
  enum: (payload: string) => string;
};

function makeRenderers(
  locator: FileLocator,
  isLocalRefInTree: (ref: string) => boolean,
  /// Diff side this set renders for. Set only by the diff post-processor;
  /// `undefined` in the single-file view, where refs need no side.
  side?: "base" | "target",
): Renderers {
  return {
    pptr: makePptrRenderer(locator, isLocalRefInTree, side),
    classref: makeClassrefRenderer(locator),
    enum: makeEnumRenderer(locator),
  };
}

/// Glue the diff side into a local ref so it matches a side-prefixed
/// tree node id. The side goes on the inner part, after any bundle
/// `archive:<entry>/` prefix: `archive:X/obj:5` → `archive:X/base:obj:5`.
function withSide(ref: string, side: "base" | "target" | undefined): string {
  if (!side) return ref;
  if (ref.startsWith("archive:")) {
    const slash = ref.indexOf("/");
    if (slash >= 0) return `${ref.slice(0, slash + 1)}${side}:${ref.slice(slash + 1)}`;
  }
  return `${side}:${ref}`;
}

function applyMarkers(html: string, renderers: Renderers): string {
  return html.replace(MARKER_RE, (whole, type, payload) => {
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

/// A rendered diff line is a removal when its first visible character —
/// past any markup shiki opened the line with — is `-`. Only the
/// leading tags are skipped, so this stays cheap on long, span-heavy
/// lines instead of stripping the whole line to read one char.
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

/// Build the `…/file?path=<depotPath>` href (plus the non-public
/// `&branch=` param) for one locator.
export function makeFileHref(locator: FileLocator): (depotPath: string) => string {
  const branchParam =
    locator.branch === "public" ? "" : `&branch=${encodeURIComponent(locator.branch)}`;
  return (depotPath) =>
    `/apps/${locator.appid}/depots/${locator.depotId}/manifests/${locator.manifestId}/file?path=${encodeURIComponent(depotPath)}${branchParam}`;
}

/// A `classref` link: always external (it points into a decompiled
/// assembly), so it goes straight through the file-href + `#type:<FQN>`
/// hash plumbing. The click handler keys off `data-pptr-file="1"` to
/// route external links through tanstack-router, same as an external
/// pptr — no separate handler needed.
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

/// Literal links to the enum type, value in grey. Without a literal: the value in amber.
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
  // Only show the file's basename in the link label — the full depot
  // path (the `<Game>_Data/StreamingAssets/aa/StandaloneWindows64/…`
  // mouthful for addressables bundles) belongs in the `href` hover,
  // not on screen for every pptr in the dump.
  const shortFileLabel = (depotPath: string) => {
    const slash = depotPath.lastIndexOf("/");
    return slash >= 0 ? depotPath.slice(slash + 1) : depotPath;
  };
  return (payload: string): string => {
    const [ref = "", target = "", type = "", file = ""] = payload.split(MARK_SEP);
    // Fully-empty payload = null pptr that landed in a map-key
    // position. Render as plain `null` to avoid a stray "()".
    if (!ref && !target && !type && !file) {
      return '<span class="text-slate-500">null</span>';
    }
    // Label shape:
    //  - local refs: just the target name (the row in the tree they
    //    point at carries everything else).
    //  - external refs: `<file>: <name>` when the backend resolved a
    //    real `m_Name`; `<file> #<pathid>` otherwise. Either way the
    //    file is what makes the reference unambiguous.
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
    // Same-file refs to objects the tree doesn't list (e.g. Transform
    // components when the tree only carries GameObjects) have no jump
    // target — render plain so the user doesn't chase a dead click.
    if (!file && !isLocalRefInTree(ref)) {
      return `<span class="text-slate-400">${label}</span>${suffix}`;
    }
    // Both local and external refs get a real `href` so browsers show
    // the target on hover and middle-/ctrl-click opens a new tab. The
    // click handler tells them apart via `data-pptr-file`: same-file
    // refs go through the in-page hash logic, external refs through
    // tanstack-router.
    const localRef = escHTML(withSide(ref, side));
    const linkAttrs = file
      ? `href="${escHTML(fileHref(file))}#${escHTML(ref)}" data-pptr-ref="${escHTML(ref)}" data-pptr-file="1"`
      : `href="#${localRef}" data-pptr-ref="${localRef}"`;
    return `<a ${linkAttrs} class="cursor-pointer text-sky-400 underline decoration-sky-700 hover:decoration-sky-400 hover:text-sky-200">${label}</a>${suffix}`;
  };
}

function renderColor(payload: string): string {
  // The backend constrains the payload to `#` + 8 lower-case hex
  // chars; bail out on anything else so a malformed marker can't
  // smuggle attribute-breaking characters into the inline style.
  if (!/^#[0-9a-f]{8}$/.test(payload)) {
    return `<span class="text-slate-400">${escHTML(payload)}</span>`;
  }
  return `<span class="inline-block h-[0.9em] w-[0.9em] mr-1 rounded-sm border border-slate-700/60" style="background-color: ${payload}; vertical-align: -0.08em"></span><span class="text-slate-300">${payload}</span>`;
}

/// Render a `shape` marker (a sprite's 2D physics outline) as a small
/// inline SVG. Payload: polygons `|`-joined, points `;`-joined, each
/// `x,y`. We reject anything outside that numeric grammar so a
/// malformed marker can't inject markup into the SVG.
function renderShape(payload: string): string {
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
