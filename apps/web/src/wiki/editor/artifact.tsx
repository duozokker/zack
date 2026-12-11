import { useEffect, useRef, useState } from "react";
import { useT } from "../../i18n";

/**
 * The policy every HTML artifact runs under. Scripts and styles inline, a
 * script CDN, images from data/blob/https; no requests (`connect-src`), no
 * forms, no plugins, no frames, no base URL tricks.
 */
export const ARTIFACT_CSP =
  "default-src 'none'; script-src 'unsafe-inline' https://cdn.jsdelivr.net; style-src 'unsafe-inline'; img-src data: blob: https:; font-src data:; media-src data: blob:; connect-src 'none'; form-action 'none'; base-uri 'none'; object-src 'none'; frame-src 'none'; worker-src 'none'";

/**
 * Opaque origin: scripts run, but no cookies, storage, same-origin API calls,
 * popups, forms, modals or top-level navigation. Never add allow-same-origin.
 */
export const ARTIFACT_SANDBOX = "allow-scripts";

const MIN_HEIGHT = 120;
const MAX_HEIGHT = 1200;

// Reports the content height to the parent; the parent only trusts messages
// from this exact frame window.
const reporter = `<script>(()=>{const post=()=>parent.postMessage({type:"zack-h",h:Math.ceil(document.documentElement.getBoundingClientRect().height)},"*");new ResizeObserver(post).observe(document.documentElement);addEventListener("load",post);post();})()</script>`;

const base = `<style>:root{color-scheme:dark}html,body{margin:0;background:transparent}body{padding:16px;font:15px/1.5 ui-sans-serif,system-ui,sans-serif;color:#f6f8fc}</style>`;

/** The artifact as a complete document, CSP first in `<head>`. */
export function artifactDocument(source: string) {
  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${ARTIFACT_CSP}"><meta name="viewport" content="width=device-width,initial-scale=1">${base}${reporter}</head><body>${source}</body></html>`;
}

function hash(text: string) {
  let value = 2166136261;
  for (let i = 0; i < text.length; i++)
    value = Math.imul(value ^ text.charCodeAt(i), 16777619) >>> 0;
  return value.toString(36);
}

/**
 * A sandboxed, auto-sized frame. If the artifact navigates itself away from
 * the document we gave it, the frame is replaced by a notice.
 */
export function ArtifactFrame({
  source,
  title,
}: {
  source: string;
  title: string;
}) {
  const t = useT();
  const [height, setHeight] = useState(MIN_HEIGHT);
  const [leftFor, setLeftFor] = useState<string | null>(null);
  const window_ = useRef<Window | null>(null);
  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      if (!window_.current || event.source !== window_.current) return;
      const data = event.data as { type?: unknown; h?: unknown } | null;
      if (data?.type !== "zack-h" || typeof data.h !== "number") return;
      const next = Math.min(
        MAX_HEIGHT,
        Math.max(MIN_HEIGHT, Math.ceil(data.h)),
      );
      setHeight((current) => (Math.abs(current - next) > 1 ? next : current));
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, []);

  if (leftFor === source)
    return (
      <p className="flex h-[120px] items-center justify-center px-4 text-center text-meta text-text-2">
        {t("webWiki.dasArtefaktWollteEine")}
      </p>
    );

  // A fresh frame element per document, so a late load of the old one can
  // never count against the new one.
  return (
    <Frame
      key={hash(source)}
      title={title}
      srcDoc={artifactDocument(source)}
      height={height}
      onWindow={(win) => {
        window_.current = win;
      }}
      onLeft={() => setLeftFor(source)}
    />
  );
}

function Frame({
  title,
  srcDoc,
  height,
  onWindow,
  onLeft,
}: {
  title: string;
  srcDoc: string;
  height: number;
  onWindow: (win: Window | null) => void;
  onLeft: () => void;
}) {
  const loads = useRef(0);
  return (
    <iframe
      ref={(element) => onWindow(element?.contentWindow ?? null)}
      title={title}
      sandbox={ARTIFACT_SANDBOX}
      // Chromium also enforces the policy from outside (CSP Embedded Enforcement).
      {...{ csp: ARTIFACT_CSP }}
      referrerPolicy="no-referrer"
      loading="lazy"
      srcDoc={srcDoc}
      onLoad={(event) => {
        onWindow(event.currentTarget.contentWindow);
        loads.current += 1;
        if (loads.current > 1) onLeft();
      }}
      className="block w-full border-0 bg-transparent"
      style={{ height }}
    />
  );
}
