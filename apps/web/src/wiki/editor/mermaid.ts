import type { Look } from "../../settings/look";

type Mermaid = typeof import("mermaid")["default"];
export type MermaidResult = { svg: string; width: number } | { error: string };

let loading: Promise<Mermaid> | undefined;
let queue: Promise<unknown> = Promise.resolve();
let sequence = 0;
const cache = new Map<string, MermaidResult>();

/** Glass over the night: nodes are tinted panes with a cool edge. */
const glass = {
  darkMode: true,
  mainBkg: "#1c2242",
  primaryColor: "#1c2242",
  primaryTextColor: "#f6f8fc",
  primaryBorderColor: "#5f77c4",
  secondaryColor: "#231f45",
  tertiaryColor: "#12162c",
  lineColor: "#8ea5e8",
  textColor: "#c9d2ec",
  nodeBorder: "#5f77c4",
  clusterBkg: "#10142a",
  clusterBorder: "#39447a",
  edgeLabelBackground: "#12162c",
  noteBkgColor: "#231f45",
  noteTextColor: "#f6f8fc",
  noteBorderColor: "#6d5fc4",
  actorBkg: "#1c2242",
  actorBorder: "#5f77c4",
  actorTextColor: "#f6f8fc",
  signalColor: "#c9d2ec",
  signalTextColor: "#f6f8fc",
};

/** The plain looks (looks.css): flat boxes in the page's own colours, as Notion draws them. */
const plain = (dark: boolean) => {
  const text = dark ? "#ebebea" : "#37352f";
  const box = dark ? "#252525" : "#ffffff";
  const edge = dark ? "#4a4a48" : "#d3d1cb";
  const ground = dark ? "#191919" : "#ffffff";
  const note = dark ? "#3a3426" : "#fbf3db";
  const noteEdge = dark ? "#6b5a2e" : "#e9d9a8";
  return {
    darkMode: dark,
    mainBkg: box,
    primaryColor: box,
    primaryTextColor: text,
    primaryBorderColor: edge,
    secondaryColor: dark ? "#2a2a2a" : "#f7f7f5",
    tertiaryColor: ground,
    lineColor: dark ? "#8a8a87" : "#9b9a97",
    textColor: text,
    nodeBorder: edge,
    clusterBkg: dark ? "#202020" : "#f7f7f5",
    clusterBorder: edge,
    edgeLabelBackground: ground,
    noteBkgColor: note,
    noteTextColor: text,
    noteBorderColor: noteEdge,
    actorBkg: box,
    actorBorder: edge,
    actorTextColor: text,
    signalColor: text,
    signalTextColor: text,
  };
};

/** The look on <html> (settings/look.ts), read when a diagram renders. */
function currentLook(): Look {
  const look = document.documentElement.dataset.look;
  return look === "dark" || look === "light" ? look : "glut";
}

/** Mermaid is large; it loads the first time a diagram scrolls into view. */
function load() {
  loading ??= import("mermaid").then(({ default: mermaid }) => mermaid);
  return loading;
}

/** Mermaid keeps one global configuration; set it for the look before each render. */
function configure(mermaid: Mermaid, look: Look, flow = false) {
  mermaid.initialize({
    startOnLoad: false,
    ...(flow && { htmlLabels: false }),
    flowchart: {
      useMaxWidth: false,
      nodeSpacing: 24,
      rankSpacing: 25,
      padding: 8,
    },
    securityLevel: "strict",
    theme: "base",
    look: "classic",
    fontFamily:
      '"Instrument Sans Variable", ui-sans-serif, system-ui, sans-serif',
    themeCSS:
      look === "glut"
        ? ".node rect{rx:10px;ry:10px}.edgeLabel{font-size:12.5px}.cluster rect{rx:14px;ry:14px}"
        : ".node rect{rx:6px;ry:6px}.edgeLabel{font-size:12.5px}.cluster rect{rx:8px;ry:8px}",
    themeVariables: {
      fontSize: "14.5px",
      background: "transparent",
      ...(look === "glut" ? glass : plain(look === "dark")),
    },
  });
}

function message(error: unknown) {
  const text = error instanceof Error ? error.message : String(error);
  return text.split("\n").slice(0, 3).join("\n").trim();
}

/**
 * Renders one diagram. Renders run one after another (Mermaid keeps global
 * state) and results are cached by source text.
 */
export function renderMermaid(
  source: string,
  look: Look = currentLook(),
): Promise<MermaidResult> {
  const key = `${look}\n${source}`;
  const cached = cache.get(key);
  if (cached) return Promise.resolve(cached);
  const job = queue.then(async (): Promise<MermaidResult> => {
    const mermaid = await load();
    configure(mermaid, look);
    let result: MermaidResult;
    try {
      const parsed = await mermaid.parse(source);
      if (parsed.diagramType.startsWith("flowchart"))
        configure(mermaid, look, true);
      const { svg } = await mermaid.render(
        `zack-mermaid-${++sequence}`,
        source,
      );
      const root = new DOMParser().parseFromString(
        svg,
        "image/svg+xml",
      ).documentElement;
      const width = Number(
        root.getAttribute("viewBox")?.trim().split(/\s+/)[2],
      );
      result = { svg, width };
    } catch (error) {
      result = { error: message(error) };
    }
    if (cache.size > 100) cache.clear();
    cache.set(key, result);
    return result;
  });
  queue = job.catch(() => undefined);
  return job;
}
