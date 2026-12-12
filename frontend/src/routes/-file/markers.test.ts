// TODO(ai-review): review for style and correctness
import { describe, expect, test } from "vitest";

import { makeCodeLinks, makeDiffPostProcess, makePostProcess } from "./markers";
import type { FileLocator } from "./types";

const BASE_MANIFEST = "708613018541602983";
const TARGET_MANIFEST = "5850920340624324409";

const base: FileLocator = {
  appid: 367520,
  depotId: 367523,
  manifestId: BASE_MANIFEST,
  branch: "public",
  path: "hollow_knight_Data/level146",
};
const target: FileLocator = { ...base, manifestId: TARGET_MANIFEST };

const SEP = "␞";
const REF_FILE = "hollow_knight_Data/sharedassets0.assets";
const encFile = encodeURIComponent(REF_FILE);
// A pptr marker as it appears in the raw dump: a JSON string value.
const marker = (pathId: number) =>
  `"__MARK__pptr${SEP}obj:${pathId}${SEP}CommonSettings${SEP}LightingSettings${SEP}${REF_FILE}"`;

describe("makeDiffPostProcess", () => {
  test("removed line links into target manifest, added line into base", () => {
    const diff = [
      `--- 367523/${TARGET_MANIFEST}  2026-01-26`,
      `+++ 367523/${BASE_MANIFEST}   2026-03-27`,
      "@@ -16,7 +16,7 @@",
      `-  "m_LightingSettings": ${marker(176)},`,
      `+  "m_LightingSettings": ${marker(183)},`,
      "   }",
    ].join("\n");

    const lines = makeDiffPostProcess(base, target, () => true)(diff).split("\n");
    const removed = lines[3];
    const added = lines[4];

    // Removed (-) side: the old manifest, with its own PathID.
    expect(removed).toContain(`/manifests/${TARGET_MANIFEST}/file?path=${encFile}#obj:176`);
    expect(removed).not.toContain(BASE_MANIFEST);

    // Added (+) side: the base manifest, with its PathID.
    expect(added).toContain(`/manifests/${BASE_MANIFEST}/file?path=${encFile}#obj:183`);
    expect(added).not.toContain(TARGET_MANIFEST);
  });

  test("recovers the diff side through shiki line markup", () => {
    // Shiki wraps each line in spans and may color the gutter token; the
    // side detection must see through that markup.
    const shikiLine = (gutter: string, body: string) =>
      `<span class="line"><span style="color:#569cd6">${gutter}</span><span style="color:#ce9178">${body}</span></span>`;
    const html = [
      shikiLine("-", `  "m_LightingSettings": ${marker(176)},`),
      shikiLine("+", `  "m_LightingSettings": ${marker(183)},`),
    ].join("\n");

    const lines = makeDiffPostProcess(base, target, () => true)(html).split("\n");
    expect(lines[0]).toContain(`/manifests/${TARGET_MANIFEST}/file?path=${encFile}#obj:176`);
    expect(lines[1]).toContain(`/manifests/${BASE_MANIFEST}/file?path=${encFile}#obj:183`);
  });

  test("context line (unchanged ref) resolves against the base manifest", () => {
    const diff = [`   "m_LightingSettings": ${marker(183)},`].join("\n");
    const out = makeDiffPostProcess(base, target, () => true)(diff);
    expect(out).toContain(`/manifests/${BASE_MANIFEST}/file?path=${encFile}#obj:183`);
    expect(out).not.toContain(TARGET_MANIFEST);
  });
});

describe("makePostProcess local-ref side tagging", () => {
  // A same-file (local) pptr: no file part, so it's an in-page hash jump.
  const localMarker = (pathId: number) =>
    `"__MARK__pptr${SEP}obj:${pathId}${SEP}PathID=${pathId}${SEP}Transform${SEP}"`;

  test("one-sided removed body tags refs target", () => {
    const out = makePostProcess(target, () => true, "target")(`  "component": ${localMarker(42)}`);
    expect(out).toContain('href="#target:obj:42"');
    expect(out).toContain('data-pptr-ref="target:obj:42"');
  });

  test("one-sided added body tags refs base", () => {
    const out = makePostProcess(base, () => true, "base")(`  "component": ${localMarker(42)}`);
    expect(out).toContain('href="#base:obj:42"');
  });

  test("single-file view (no side) leaves refs bare", () => {
    const out = makePostProcess(base, () => true)(`  "component": ${localMarker(42)}`);
    expect(out).toContain('href="#obj:42"');
    expect(out).not.toContain("base:obj:42");
  });
});

describe("makePostProcess classref", () => {
  const DLL = "hollow_knight_Data/Managed/Assembly-CSharp.dll";
  const classrefMarker = (fqn: string) =>
    `"__MARK__classref${SEP}type:${fqn}${SEP}${fqn}${SEP}${DLL}"`;

  test("m_ClassName links into the managed dll at the type hash", () => {
    const html = `  "m_ClassName": ${classrefMarker("SceneManager")},`;
    const out = makePostProcess(base, () => true)(html);
    expect(out).toContain(
      `/manifests/${BASE_MANIFEST}/file?path=${encodeURIComponent(DLL)}#type:SceneManager`,
    );
    // The on-screen label is the class name, and there's no pptr-style
    // `(type)` suffix on a classref.
    expect(out).toContain(">SceneManager</a>");
    expect(out).not.toContain("(MonoScript)");
  });

  test("namespaced class keeps the dotted FQN in both label and hash", () => {
    const html = `  "m_ClassName": ${classrefMarker("Foo.Bar.SceneManager")},`;
    const out = makePostProcess(base, () => true)(html);
    expect(out).toContain("#type:Foo.Bar.SceneManager");
    expect(out).toContain(">Foo.Bar.SceneManager</a>");
  });
});

describe("makePostProcess enum", () => {
  const DLL = "hollow_knight_Data/Managed/Assembly-CSharp.dll";
  const enumMarker = (label: string, value: number) =>
    `"__MARK__enum${SEP}${label}${SEP}${value}${SEP}type:GlobalEnums.MapZone${SEP}${DLL}"`;
  const attrs = `href="/apps/367520/depots/367523/manifests/${BASE_MANIFEST}/file?path=${encodeURIComponent(DLL)}#type:GlobalEnums.MapZone" title="GlobalEnums.MapZone" data-pptr-ref="type:GlobalEnums.MapZone" data-pptr-file="1"`;

  test("literal links to the enum type, value follows", () => {
    const out = makePostProcess(base, () => true)(`  "zone": ${enumMarker("CLIFFS", 2)},`);
    expect(out).toBe(
      `  "zone": <a ${attrs} class="cursor-pointer text-sky-400 underline decoration-sky-700 hover:decoration-sky-400 hover:text-sky-200">CLIFFS</a> <span class="text-slate-500">(2)</span>,`,
    );
  });

  test("value without a literal renders as the bare number", () => {
    const out = makePostProcess(base, () => true)(`  "zone": ${enumMarker("", 99)},`);
    expect(out).toBe(
      `  "zone": <a ${attrs} class="cursor-pointer text-amber-400 underline decoration-amber-700 hover:decoration-amber-400">99</a>,`,
    );
  });
});

describe("makePostProcess color", () => {
  test("shows the hex with the exact components as a tooltip", () => {
    const html = `  "m_Color": "__MARK__color${SEP}0.6971595,0.9485294,0.6765246,1",`;
    const out = makePostProcess(base, () => true)(html);
    expect(out).toContain('title="0.6971595,0.9485294,0.6765246,1"');
    expect(out).toContain("background-color: #b2f2adff");
    expect(out.trimEnd().endsWith(",")).toBe(true);
  });

  test("clamps components outside 0..1 in the hex", () => {
    const html = `  "m_Color": "__MARK__color${SEP}3.5,-1,0.5,1",`;
    const out = makePostProcess(base, () => true)(html);
    expect(out).toContain("background-color: #ff0080ff");
  });

  test("rejects a payload with junk in the components", () => {
    const html = `  "m_Color": "__MARK__color${SEP}<script>",`;
    const out = makePostProcess(base, () => true)(html);
    expect(out).not.toContain("background-color");
    expect(out).not.toContain("<script>");
  });
});

describe("makePostProcess shape", () => {
  test("renders one polygon per shape with a count tooltip", () => {
    const html = `  "m_PhysicsShape": "__MARK__shape${SEP}0,0;1,0;0,1|2,2;3,3",`;
    const out = makePostProcess(base, () => true)(html);
    expect(out).toContain("<svg");
    expect((out.match(/<polygon/g) ?? []).length).toBe(2);
    expect(out).toContain("<title>2 polygons, 5 pts</title>");
    // The JSON comma after the value survives (the marker only replaces
    // the quoted string).
    expect(out.trimEnd().endsWith(",")).toBe(true);
  });

  test("rejects a payload with non-numeric junk", () => {
    const html = `  "x": "__MARK__shape${SEP}<script>",`;
    const out = makePostProcess(base, () => true)(html);
    expect(out).not.toContain("<svg");
    expect(out).not.toContain("<script>");
  });
});

describe("makeCodeLinks", () => {
  test("links this file's tree nodes by hash and other files by route", () => {
    const links = makeCodeLinks(
      [
        { start: 0, end: 5, node_id: "type:Local", file: null },
        { start: 6, end: 9, node_id: "type:NotInTree", file: null },
        { start: 10, end: 16, node_id: "type:UnityEngine.Object", file: REF_FILE },
      ],
      { base },
      (ref) => ref === "type:Local",
    );
    expect(links.map((l) => [l.start, l.attrs.href, l.attrs["data-pptr-file"]])).toEqual([
      [0, "#type:Local", undefined],
      [
        10,
        `/apps/367520/depots/367523/manifests/${BASE_MANIFEST}/file?path=${encFile}#type:UnityEngine.Object`,
        "1",
      ],
    ]);
  });
});

describe("makeCodeLinks in a diff", () => {
  test("routes each side to its manifest and falls back to the side's file", () => {
    const links = makeCodeLinks(
      [
        { start: 0, end: 3, node_id: "type:Added", file: null, side: "base" },
        { start: 4, end: 7, node_id: "type:Unchanged", file: null, side: "target" },
        { start: 8, end: 11, node_id: "type:Ext", file: REF_FILE, side: "target" },
      ],
      { base, target },
      (ref) => ref === "base:type:Added",
    );
    const route = (manifest: string, path: string) =>
      `/apps/367520/depots/367523/manifests/${manifest}/file?path=${encodeURIComponent(path)}`;
    expect(links.map((l) => l.attrs.href)).toEqual([
      "#base:type:Added",
      `${route(TARGET_MANIFEST, base.path)}#type:Unchanged`,
      `${route(TARGET_MANIFEST, REF_FILE)}#type:Ext`,
    ]);
  });
});
