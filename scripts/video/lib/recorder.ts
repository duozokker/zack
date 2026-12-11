import { openClipEncoder } from "./ffmpeg.ts";

// biome-ignore lint/suspicious/noExplicitAny: playwright Page / CDPSession
type Page = any;

type RawFrame = {
  ts: number; // seconds from CDP metadata or performance.now()/1000
  jpeg: Buffer;
};

/**
 * Installs a subtle 1x1 invisible compositor ticker so Chromium repaints at
 * steady 60 Hz even during calm holds, ensuring CDP screencast delivers fluid
 * timing across every animation.
 */
async function startHeartbeat(page: Page) {
  await page.evaluate(() => {
    document.getElementById("__zack_heartbeat")?.remove();
    const dot = document.createElement("div");
    dot.id = "__zack_heartbeat";
    dot.style.cssText =
      "position:fixed;right:0;bottom:0;width:2px;height:2px;opacity:0.01;pointer-events:none;z-index:2147483647;background:#fff;will-change:transform;";
    document.body.appendChild(dot);
    let tick = 0;
    let alive = true;
    (window as unknown as Record<string, () => void>).__stopZackHeartbeat =
      () => {
        alive = false;
        dot.remove();
      };
    function loop() {
      if (!alive) return;
      tick = (tick + 1) & 1;
      dot.style.transform = `translate3d(${tick}px,0,0)`;
      requestAnimationFrame(loop);
    }
    requestAnimationFrame(loop);
  });
}

async function stopHeartbeat(page: Page) {
  await page
    .evaluate(() => {
      (
        window as unknown as { __stopZackHeartbeat?: () => void }
      ).__stopZackHeartbeat?.();
    })
    .catch(() => undefined);
}

/**
 * Records a live browser action sequence at smooth CFR using CDP
 * `Page.startScreencast`, resampling timestamped compositor frames into an
 * exact-duration H.264 clip piped straight to ffmpeg (zero temp PNG files).
 */
export async function recordLiveShot(opts: {
  page: Page;
  outPath: string;
  durationSec: number;
  width: number;
  height: number;
  fps?: number;
  quality?: number;
  paceToFit?: boolean;
  action: (
    captureCueFrame: () => Promise<number>,
    cutTo: (prepare: () => Promise<void>) => Promise<void>,
  ) => Promise<void>;
}) {
  const fps = opts.fps ?? 60;
  const quality = opts.quality ?? 92;
  const cdp = await opts.page.context().newCDPSession(opts.page);
  const frames: RawFrame[] = [];

  await startHeartbeat(opts.page);

  // Capture an immediate initial frame so t=0 always has pixels.
  const first = await cdp.send("Page.captureScreenshot", {
    format: "jpeg",
    quality,
  });
  const startWall = performance.now() / 1000;
  const startEpoch = Date.now() / 1000;
  frames.push({ ts: 0, jpeg: Buffer.from(first.data, "base64") });

  let recording = true;
  let capturingCue = false;
  let discardThrough = -1;
  let skipped = 0;
  // biome-ignore lint/suspicious/noExplicitAny: CDP event payload
  const onFrame = (ev: any) => {
    if (!recording) return;
    const rawTs =
      typeof ev.metadata?.timestamp === "number"
        ? ev.metadata.timestamp
        : Date.now() / 1000;
    const rel = Math.max(0, rawTs - startEpoch);
    if (!capturingCue && rel > discardThrough)
      frames.push({ ts: rel - skipped, jpeg: Buffer.from(ev.data, "base64") });
    void cdp
      .send("Page.screencastFrameAck", { sessionId: ev.sessionId })
      .catch(() => undefined);
  };
  cdp.on("Page.screencastFrame", onFrame);

  await cdp.send("Page.startScreencast", {
    format: "jpeg",
    quality,
    maxWidth: opts.width,
    maxHeight: opts.height,
    everyNthFrame: 1,
  });

  // Run the choreographed action, then hold until the target duration is reached.
  await opts.action(
    async () => {
      // Capture the pressed state before releasing the pointer. A compositor
      // notification can otherwise carry an older image under heavy load.
      capturingCue = true;
      const at = Date.now() / 1000 - startEpoch - skipped;
      try {
        const shot = await cdp.send("Page.captureScreenshot", {
          format: "jpeg",
          quality,
        });
        frames.push({ ts: at, jpeg: Buffer.from(shot.data, "base64") });
        return at;
      } finally {
        discardThrough = Date.now() / 1000 - startEpoch;
        capturingCue = false;
      }
    },
    async (prepare) => {
      // Cut directly to the real result after a navigation or server round trip.
      // Keep service latency out of the picture and of subsequent cue offsets.
      const before = Date.now() / 1000;
      capturingCue = true;
      try {
        await prepare();
        const shot = await cdp.send("Page.captureScreenshot", {
          format: "jpeg",
          quality,
        });
        frames.push({
          ts: before - startEpoch - skipped,
          jpeg: Buffer.from(shot.data, "base64"),
        });
      } finally {
        const after = Date.now() / 1000;
        skipped += after - before;
        discardThrough = after - startEpoch;
        capturingCue = false;
      }
    },
  );
  // Keep the result of a slow interaction in the shot. Use the same time
  // mapping for the picture and its click sounds.
  const elapsed = performance.now() / 1000 - startWall - skipped;
  const sourceSec = opts.paceToFit
    ? elapsed + 0.55
    : Math.max(opts.durationSec, elapsed + 0.55);
  await opts.page.waitForTimeout(Math.round((sourceSec - elapsed) * 1000));
  const rate = sourceSec / opts.durationSec;

  recording = false;
  await cdp.send("Page.stopScreencast").catch(() => undefined);
  cdp.off("Page.screencastFrame", onFrame);
  await stopHeartbeat(opts.page);
  await cdp.detach().catch(() => undefined);

  // Resample timestamped frames onto exact CFR slots (0..totalFrames-1).
  const totalFrames = Math.round(opts.durationSec * fps);
  const encoder = openClipEncoder({
    outPath: opts.outPath,
    fps,
    width: opts.width,
    height: opts.height,
  });
  let cursor = 0;
  for (let i = 0; i < totalFrames; i++) {
    const t = (i / fps) * rate;
    while (cursor + 1 < frames.length && frames[cursor + 1].ts <= t) {
      cursor += 1;
    }
    await encoder.writeFrame(frames[cursor].jpeg);
  }
  await encoder.finish();

  const capturedFps = (frames.length / sourceSec).toFixed(1);
  console.log(
    `  [rec] ${opts.outPath.split("/").pop()} — ${opts.durationSec.toFixed(1)}s @ ${fps}fps (${frames.length} raw frames, ~${capturedFps} fps captured)`,
  );
  return (sourceTime: number) => Math.ceil((sourceTime / rate) * fps) / fps;
}

/**
 * Records a deterministic HTML/CSS scene driven by `window.__seek(ms)` using
 * exact frame stepping (30 unique fps duplicated 2:1 into 60 fps CFR) so text
 * typing, window staggers and scrolling prose have zero stutter even on a
 * heavily loaded host.
 */
export async function recordHtmlScene(opts: {
  page: Page;
  url: string;
  outPath: string;
  durationSec: number;
  width: number;
  height: number;
  fps?: number;
  captureFps?: number;
  /** Scene milliseconds per output millisecond; >1 plays the scene faster. */
  timeScale?: number;
  // biome-ignore lint/suspicious/noExplicitAny: scene config payload
  payload: Record<string, any>;
}) {
  const outFps = opts.fps ?? 60;
  const captureFps = opts.captureFps ?? 30;
  await opts.page.goto(opts.url, { waitUntil: "load" });
  await opts.page.evaluate(() => document.fonts.ready);
  await opts.page.evaluate(
    // biome-ignore lint/suspicious/noExplicitAny: scene initializer
    (data: any) => {
      const w = window as unknown as {
        __initScene?: (d: unknown) => void;
        __seek?: (ms: number) => void;
      };
      w.__initScene?.(data);
      w.__seek?.(0);
    },
    opts.payload,
  );
  await opts.page.waitForTimeout(80);

  const cdp = await opts.page.context().newCDPSession(opts.page);
  const totalFrames = Math.round(opts.durationSec * captureFps);
  const encoder = openClipEncoder({
    outPath: opts.outPath,
    fps: outFps,
    inputFps: captureFps,
    width: opts.width,
    height: opts.height,
  });

  try {
    for (let i = 0; i < totalFrames; i++) {
      const ms = (i / captureFps) * 1000 * (opts.timeScale ?? 1);
      await opts.page.evaluate((t: number) => {
        (window as unknown as { __seek?: (ms: number) => void }).__seek?.(t);
      }, ms);
      const shot = await cdp.send("Page.captureScreenshot", {
        format: "jpeg",
        quality: 92,
      });
      await encoder.writeFrame(Buffer.from(shot.data, "base64"));
    }
  } finally {
    try {
      await encoder.finish();
    } finally {
      await cdp.detach().catch(() => undefined);
    }
  }

  console.log(
    `  [rec] ${opts.outPath.split("/").pop()} — ${opts.durationSec.toFixed(1)}s @ ${outFps}fps (${totalFrames} deterministic frames @ ${captureFps}Hz)`,
  );
}
