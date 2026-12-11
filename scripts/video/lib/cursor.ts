/**
 * Browser-side smooth cursor, click ripple, eased scroll, and plug-in terminal
 * overlay injected into real Zack web app pages during trailer capture.
 */
// biome-ignore lint/suspicious/noExplicitAny: playwright Page
type Page = any;

export async function installCursor(page: Page, startX = 960, startY = 540) {
  await page.evaluate(
    ({ x, y }: { x: number; y: number }) => {
      document.getElementById("__zack_cursor_root")?.remove();
      const root = document.createElement("div");
      root.id = "__zack_cursor_root";
      root.style.cssText =
        "position:fixed;inset:0;pointer-events:none;z-index:2147483640;overflow:hidden;";
      root.innerHTML = `
        <div id="__zack_ripple" style="position:fixed;left:0;top:0;width:44px;height:44px;margin:-22px 0 0 -22px;border-radius:999px;border:2px solid rgba(111,157,255,0.85);background:rgba(111,157,255,0.18);opacity:0;transform:translate3d(${x}px,${y}px,0) scale(0.3);transition:none;"></div>
        <div id="__zack_pointer" style="position:fixed;left:0;top:0;width:28px;height:32px;transform:translate3d(${x}px,${y}px,0);filter:drop-shadow(0 6px 12px rgba(0,0,0,0.65));will-change:transform;">
          <svg width="28" height="32" viewBox="0 0 28 32" fill="none" xmlns="http://www.w3.org/2000/svg">
            <path d="M4.2 2.4L23.5 16.3L14.2 17.6L18.6 26.8L14.7 28.6L10.3 19.3L4.2 24.4V2.4Z" fill="#f6f8fc" stroke="#090b13" stroke-width="2" stroke-linejoin="round"/>
          </svg>
        </div>
      `;
      document.body.appendChild(root);
      (window as unknown as Record<string, unknown>).__zackCursorPos = { x, y };
    },
    { x: startX, y: startY },
  );
}

/** Moves both the visible cursor overlay and Playwright's real mouse along an eased cubic curve. */
export async function glideTo(
  page: Page,
  targetX: number,
  targetY: number,
  durationMs = 700,
) {
  const start = (await page.evaluate(
    () =>
      (window as unknown as { __zackCursorPos?: { x: number; y: number } })
        .__zackCursorPos ?? { x: 960, y: 540 },
  )) as { x: number; y: number };

  // Subtle curved arc so cursor movement feels human, never robotic linear.
  const dx = targetX - start.x;
  const dy = targetY - start.y;
  const ctrlX = start.x + dx * 0.45 - dy * 0.08;
  const ctrlY = start.y + dy * 0.45 + dx * 0.06;

  await page.evaluate(
    ({
      sx,
      sy,
      cx,
      cy,
      tx,
      ty,
      dur,
    }: {
      sx: number;
      sy: number;
      cx: number;
      cy: number;
      tx: number;
      ty: number;
      dur: number;
    }) =>
      new Promise<void>((resolve) => {
        const el = document.getElementById("__zack_pointer");
        const t0 = performance.now();
        const ease = (p: number) =>
          p < 0.5 ? 4 * p * p * p : 1 - (-2 * p + 2) ** 3 / 2;
        function step(now: number) {
          const raw = Math.min(1, (now - t0) / Math.max(16, dur));
          const u = ease(raw);
          const inv = 1 - u;
          const x = inv * inv * sx + 2 * inv * u * cx + u * u * tx;
          const y = inv * inv * sy + 2 * inv * u * cy + u * u * ty;
          if (el)
            el.style.transform = `translate3d(${x.toFixed(1)}px,${y.toFixed(1)}px,0)`;
          (window as unknown as Record<string, unknown>).__zackCursorPos = {
            x,
            y,
          };
          if (raw < 1) requestAnimationFrame(step);
          else resolve();
        }
        requestAnimationFrame(step);
      }),
    {
      sx: start.x,
      sy: start.y,
      cx: ctrlX,
      cy: ctrlY,
      tx: targetX,
      ty: targetY,
      dur: durationMs,
    },
  );
  await page.mouse.move(targetX, targetY);
}

export async function glideAndClick(
  page: Page,
  // biome-ignore lint/suspicious/noExplicitAny: playwright Locator
  locator: any,
  durationMs = 750,
  pauseBeforeClickMs = 220,
  onLand?: () => Promise<void>,
) {
  const box = await locator.boundingBox();
  if (!box)
    throw new Error("glideAndClick: target element has no bounding box");
  let tx = box.x + box.width * 0.5;
  let ty = box.y + box.height * 0.5;
  await glideTo(page, tx, ty, durationMs);
  // The layout can shift while the cursor travels (a card settles, a hint row
  // appears). Measure again and follow the target before clicking.
  const settled = await locator.boundingBox();
  if (settled) {
    const sx = settled.x + settled.width * 0.5;
    const sy = settled.y + settled.height * 0.5;
    if (Math.hypot(sx - tx, sy - ty) > 3) {
      tx = sx;
      ty = sy;
      await glideTo(page, tx, ty, 220);
    }
  }
  await page.waitForTimeout(pauseBeforeClickMs);
  // Press scale + ripple feedback synced with the real click.
  await page.evaluate(
    ({ x, y }: { x: number; y: number }) => {
      const pointer = document.getElementById("__zack_pointer");
      const ripple = document.getElementById("__zack_ripple");
      if (pointer) {
        pointer.style.transform = `translate3d(${x}px,${y}px,0) scale(0.86)`;
      }
      if (ripple) {
        ripple.style.transition = "none";
        ripple.style.opacity = "0.95";
        ripple.style.transform = `translate3d(${x}px,${y}px,0) scale(0.35)`;
      }
    },
    { x: tx, y: ty },
  );
  await onLand?.();
  await page.evaluate(
    ({ x, y }: { x: number; y: number }) => {
      const pointer = document.getElementById("__zack_pointer");
      const ripple = document.getElementById("__zack_ripple");
      if (pointer)
        setTimeout(() => {
          pointer.style.transform = `translate3d(${x}px,${y}px,0) scale(1)`;
        }, 140);
      if (ripple) {
        void ripple.offsetWidth;
        ripple.style.transition =
          "transform 420ms cubic-bezier(0.22,1,0.36,1), opacity 420ms ease-out";
        ripple.style.opacity = "0";
        ripple.style.transform = `translate3d(${x}px,${y}px,0) scale(1.6)`;
      }
    },
    { x: tx, y: ty },
  );
  await page.mouse.click(tx, ty);
}

/** Smoothly scrolls the active scroll container (main pane or window) by deltaY px. */
export async function smoothScroll(
  page: Page,
  deltaY: number,
  durationMs = 2200,
) {
  await page.evaluate(
    ({ dy, dur }: { dy: number; dur: number }) =>
      new Promise<void>((resolve) => {
        const candidates = [
          document.querySelector("main"),
          ...Array.from(document.querySelectorAll("div, main, section")),
          document.scrollingElement,
        ].filter((el): el is HTMLElement => {
          if (!el || !(el instanceof HTMLElement)) return false;
          if (el.scrollHeight <= el.clientHeight + 40) return false;
          const ov = getComputedStyle(el).overflowY;
          return (
            el === document.scrollingElement ||
            ov === "auto" ||
            ov === "scroll" ||
            ov === "overlay"
          );
        });
        // Pick the widest scrollable container (main content area, never the left rail).
        candidates.sort((a, b) => b.clientWidth - a.clientWidth);
        const target =
          candidates[0] ?? (document.scrollingElement as HTMLElement);
        const startTop = target.scrollTop;
        const maxTop = Math.max(0, target.scrollHeight - target.clientHeight);
        const endTop = Math.max(0, Math.min(maxTop, startTop + dy));
        const t0 = performance.now();
        const ease = (p: number) =>
          p < 0.5 ? 4 * p * p * p : 1 - (-2 * p + 2) ** 3 / 2;
        function step(now: number) {
          const raw = Math.min(1, (now - t0) / Math.max(16, dur));
          target.scrollTop = startTop + (endTop - startTop) * ease(raw);
          if (raw < 1) requestAnimationFrame(step);
          else resolve();
        }
        requestAnimationFrame(step);
      }),
    { dy: deltaY, dur: durationMs },
  );
}

/**
 * Slides a realistic dark terminal card over the bottom-right of `/agents`
 * to show pasting the copied one-line prompt and seeing `zack prime` connect.
 */
export async function showPluginTerminalOverlay(
  page: Page,
  copy: { title: string; pastedLine: string; steps: string[] },
  compact = false,
  onDone?: () => Promise<void>,
  stepIntervalMs = 620,
) {
  await page.evaluate(
    ({
      data,
      isCompact,
    }: {
      data: { title: string; pastedLine: string; steps: string[] };
      isCompact: boolean;
    }) => {
      document.getElementById("__zack_plugin_term")?.remove();
      const box = document.createElement("div");
      box.id = "__zack_plugin_term";
      box.style.cssText = isCompact
        ? "position:fixed;left:14px;right:14px;bottom:78px;z-index:2147483000;border-radius:18px;background:rgba(10,13,24,0.96);border:1px solid rgba(127,231,255,0.34);box-shadow:0 32px 80px rgba(0,0,0,0.85),0 0 0 1px rgba(255,255,255,0.06) inset;font-family:'Geist Mono Variable',monospace;color:#f6f8fc;overflow:hidden;transform:translateY(36px) scale(0.97);opacity:0;transition:transform 420ms cubic-bezier(0.22,1,0.36,1),opacity 320ms ease-out;"
        : "position:fixed;right:48px;bottom:190px;width:700px;z-index:2147483000;border-radius:20px;background:rgba(10,13,24,0.96);border:1px solid rgba(127,231,255,0.34);box-shadow:0 40px 90px rgba(0,0,0,0.85),0 0 42px rgba(111,157,255,0.16),0 0 0 1px rgba(255,255,255,0.06) inset;font-family:'Geist Mono Variable',monospace;color:#f6f8fc;overflow:hidden;transform:translateY(40px) scale(0.97);opacity:0;transition:transform 460ms cubic-bezier(0.22,1,0.36,1),opacity 340ms ease-out;";

      const pad = isCompact ? "12px 14px" : "18px 22px";
      const fs = isCompact ? "11.5px" : "15px";
      const lh = isCompact ? "18px" : "25px";
      box.innerHTML = `
        <div style="display:flex;align-items:center;gap:8px;padding:${isCompact ? "9px 14px" : "12px 18px"};background:rgba(255,255,255,0.04);border-bottom:1px solid rgba(255,255,255,0.08);font-family:'Instrument Sans Variable',sans-serif;font-size:${isCompact ? "12px" : "13.5px"};color:rgba(230,236,255,0.74);">
          <span style="width:9px;height:9px;border-radius:999px;background:#62e6b4;box-shadow:0 0 10px #62e6b4;"></span>
          <span style="font-weight:550;color:#f6f8fc;">${data.title}</span>
          <span style="margin-left:auto;font-family:'Geist Mono Variable',monospace;font-size:11.5px;color:#7fe7ff;">Ctrl+V</span>
        </div>
        <div style="padding:${pad};font-size:${fs};line-height:${lh};">
          <div id="__zack_term_cmd" style="color:#f6f8fc;opacity:0;transform:translateY(6px);transition:opacity 220ms ease-out,transform 220ms ease-out;">
            <span style="color:#6f9dff;margin-right:8px;">›</span><span>${data.pastedLine}</span>
          </div>
          <div id="__zack_term_out" style="margin-top:${isCompact ? "8px" : "12px"};display:flex;flex-direction:column;gap:${isCompact ? "4px" : "6px"};"></div>
        </div>
      `;
      document.body.appendChild(box);
      requestAnimationFrame(() => {
        box.style.transform = "translateY(0) scale(1)";
        box.style.opacity = "1";
      });
    },
    { data: copy, isCompact: compact },
  );

  // One-beat paste flash, then structured output streaming in line by line.
  await page.waitForTimeout(450);
  await page.evaluate(() => {
    const cmd = document.getElementById("__zack_term_cmd");
    if (cmd) {
      cmd.style.opacity = "1";
      cmd.style.transform = "translateY(0)";
    }
  });
  for (let i = 0; i < copy.steps.length; i++) {
    await page.waitForTimeout(
      i === 0
        ? Math.max(550, Math.round(stepIntervalMs * 0.85))
        : stepIntervalMs,
    );
    await page.evaluate(
      ({
        line,
        idx,
        interval,
        last,
      }: {
        line: string;
        idx: number;
        interval: number;
        last: boolean;
      }) => {
        const out = document.getElementById("__zack_term_out");
        if (!out) return;
        const row = document.createElement("div");
        // The last line is the finale: brighter, heavier, and it lands whole.
        row.style.cssText = `color:${last ? "#f6f8fc" : idx === 0 ? "#62e6b4" : "rgba(230,236,255,0.82)"};font-weight:${last ? "550" : "450"};opacity:0;transform:translateY(6px);transition:opacity 240ms ease-out,transform 240ms cubic-bezier(0.22,1,0.36,1);`;
        row.textContent = line;
        out.appendChild(row);
        if (!last && interval > 1000) {
          row.animate(
            [{ clipPath: "inset(0 100% 0 0)" }, { clipPath: "inset(0)" }],
            { duration: interval * 0.8, easing: "linear" },
          );
        }
        requestAnimationFrame(() => {
          row.style.opacity = "1";
          row.style.transform = "translateY(0)";
        });
      },
      {
        line: copy.steps[i],
        idx: i,
        interval: stepIntervalMs,
        last: i === copy.steps.length - 1,
      },
    );
    if (i === copy.steps.length - 1) await onDone?.();
  }
}
