// TODO(ai-review): review for style and correctness
import { useQuery } from "@tanstack/react-query";
import { memo, useMemo } from "react";

import { fetchTransformedFile, type FileView } from "../../data/api";
import { formatBytes } from "../../lib/format";
import { mediaKindForPath } from "../../lib/mediaKind";
import { type CodeLink, highlight, langForMime, langForPath, linkPlain } from "../../lib/syntax";
import { MediaPlayer } from "./MediaPlayer";
import { StructuredView } from "./StructuredView";
import type { FileLocator } from "./types";

/// Native image/audio/video element for a media file.
export function MediaView({
  kind,
  src,
  alt,
  imgClassName,
  onError,
}: {
  kind: "image" | "audio" | "video";
  src: string;
  alt?: string;
  /// Extra `<img>` classes; ignored for audio/video.
  imgClassName?: string;
  onError?: () => void;
}) {
  if (kind === "image") {
    return (
      <img src={src} alt={alt} className={`max-w-full ${imgClassName ?? ""}`} onError={onError} />
    );
  }
  return <MediaPlayer kind={kind} src={src} />;
}

/// Preview of a file's contents: media, structured view, transformer output or text.
export function FilePreview({
  view,
  rawSrc,
  locator,
  showHeader = true,
  onSelectedHistoryNodeChange,
}: {
  view: FileView;
  rawSrc: string;
  locator: FileLocator;
  showHeader?: boolean;
  onSelectedHistoryNodeChange?: (nodeId: string | undefined) => void;
}) {
  if (view.kind !== "file") {
    return null;
  }
  const header = showHeader ? (
    <h2 className="mb-2 text-sm font-semibold text-slate-400">Preview</h2>
  ) : null;

  const sectionClass = showHeader ? "mt-6" : "";

  if (view.rich_view === "structured") {
    // `min-h-0` lets the flex item shrink below its content height.
    return (
      <section className={`${sectionClass} flex min-h-0 flex-1 flex-col`}>
        <StructuredView
          locator={locator}
          showHeader={showHeader}
          onSelectedHistoryNodeChange={onSelectedHistoryNodeChange}
        />
      </section>
    );
  }

  const media = mediaKindForPath(view.path);
  if (media) {
    return (
      <section className={sectionClass}>
        {header}
        <MediaView
          kind={media}
          src={rawSrc}
          alt={view.path}
          imgClassName="rounded border border-slate-800 surface-well"
        />
      </section>
    );
  }

  if (view.content_kind === "binary") {
    if (view.rich_view === "transformed") {
      return (
        <section className={sectionClass}>
          {header}
          <TransformedPreview locator={locator} />
        </section>
      );
    }
    return (
      <section className={sectionClass}>
        {header}
        <p className="text-sm text-slate-500">
          Binary file — {formatBytes(view.size)}. No inline preview.
        </p>
      </section>
    );
  } else if (view.content_kind === "too_large") {
    return (
      <section className={sectionClass}>
        {header}
        <p className="text-sm text-slate-500">
          File is {formatBytes(view.size)}; preview cap is {formatBytes(view.preview_cap_bytes)}.
        </p>
      </section>
    );
  } else if (view.content_kind === "text" && view.content != null) {
    return (
      <section className={sectionClass}>
        {header}
        <HighlightedPre code={view.content} lang={langForPath(view.path)} />
      </section>
    );
  }

  return null;
}

function TransformedPreview({ locator }: { locator: FileLocator }) {
  const query = useQuery({
    queryKey: [
      "file-transformed",
      locator.appid,
      locator.depotId,
      locator.manifestId,
      locator.branch,
      locator.path,
    ],
    queryFn: () =>
      fetchTransformedFile(
        locator.appid,
        locator.depotId,
        locator.manifestId,
        locator.branch,
        locator.path,
      ),
  });
  if (query.isPending) {
    return <p className="text-sm text-slate-500">Decompiling… (first run can take a while)</p>;
  }
  if (query.error) {
    return (
      <p className="text-sm text-red-300">
        Decompile failed: {query.error instanceof Error ? query.error.message : String(query.error)}
      </p>
    );
  }
  if (query.data == null) {
    return <p className="text-sm text-slate-500">Not transformable.</p>;
  }
  return <HighlightedPre code={query.data.text} lang={langForMime(query.data.mime)} />;
}

/// Line height of `text-xs`.
const LINE_HEIGHT_PX = 16;
const NO_LINKS: CodeLink[] = [];
const CHUNK_LINES = 200;

/// Syntax-highlighted code block.
// Memoised: parent rerenders would otherwise re-diff a multi-megabyte innerHTML blob.
export const HighlightedPre = memo(function HighlightedPre({
  code,
  lang,
  bare = false,
  postProcess,
  links = NO_LINKS,
}: {
  code: string;
  lang: ReturnType<typeof langForPath>;
  /// Omit border and padding.
  bare?: boolean;
  /// Rewrite of the rendered HTML, applied after highlighting.
  postProcess?: (html: string) => string;
  /// Anchors over spans of `code`, sorted by start.
  links?: CodeLink[];
}) {
  // Shiki tokenises synchronously on the main thread; a 1 MB file freezes the tab for seconds.
  const HIGHLIGHT_MAX_CHARS = 100_000;
  const tooBigForHighlight = code.length > HIGHLIGHT_MAX_CHARS;
  const html = useQuery({
    queryKey: ["syntax-highlight", lang, code, links],
    queryFn: () => (lang ? highlight(code, lang, links) : Promise.resolve(null)),
    enabled: lang != null && !tooBigForHighlight,
    staleTime: Infinity,
    gcTime: Infinity,
  });
  // `contain-intrinsic-size` keeps the scrollbar stable for chunks skipped by `content-visibility`.
  const lines = useMemo(() => code.split("\n"), [code]);
  const lineCount = lines.length;
  const chunks = useMemo(() => {
    if (lines.length <= CHUNK_LINES * 2) return null;
    const out: { text: string; lines: number; offset: number }[] = [];
    let offset = 0;
    for (let i = 0; i < lines.length; i += CHUNK_LINES) {
      const block = lines.slice(i, i + CHUNK_LINES);
      const text = block.join("\n");
      out.push({ text, lines: block.length, offset });
      offset += text.length + 1;
    }
    return out;
  }, [lines]);
  const cvStyle = {
    contentVisibility: "auto",
    containIntrinsicSize: `1px ${lineCount * LINE_HEIGHT_PX}px`,
  } as React.CSSProperties;
  if (html.data) {
    const chrome = bare
      ? "text-xs [&_pre]:m-0! [&_pre]:bg-transparent! [&_pre]:p-0! [&_pre]:min-w-max"
      : "overflow-x-auto rounded border border-slate-800 surface-well text-xs [&_pre]:m-0! [&_pre]:bg-transparent! [&_pre]:p-3!";
    const rendered = postProcess ? postProcess(html.data) : html.data;
    return (
      <div className={chrome} style={cvStyle} dangerouslySetInnerHTML={{ __html: rendered }} />
    );
  }
  // Plain fallback also runs `postProcess`, so markers never flash raw while shiki tokenises.
  const plainHtml = (text: string, offset: number) => {
    const html = linkPlain(text, links, offset);
    return postProcess ? postProcess(html) : html;
  };
  const chrome = bare
    ? "font-mono text-xs whitespace-pre"
    : "overflow-x-auto rounded border border-slate-800 surface-well p-3 font-mono text-xs whitespace-pre";
  if (chunks) {
    // One huge <pre> is laid out whole; blocks let `content-visibility` skip the off-screen ones.
    // Markers and links never contain a newline, so none straddles a block.
    return (
      <pre className={chrome}>
        {chunks.map((chunk, i) => (
          <div
            key={i}
            style={{
              contentVisibility: "auto",
              containIntrinsicSize: `auto 1px auto ${chunk.lines * LINE_HEIGHT_PX}px`,
            }}
            dangerouslySetInnerHTML={{ __html: plainHtml(chunk.text, chunk.offset) }}
          />
        ))}
      </pre>
    );
  }
  return (
    <pre
      className={chrome}
      style={cvStyle}
      dangerouslySetInnerHTML={{ __html: plainHtml(code, 0) }}
    />
  );
});
