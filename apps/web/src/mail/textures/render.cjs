// Captures the e-mail textures from render.html into apps/web/public/mail.
// Usage: PW=/path/to/node_modules/playwright node apps/web/src/mail/textures/render.cjs
const { chromium } = require(process.env.PW);
const path = require("node:path");
const out = path.join(__dirname, "../../../public/mail");
const jobs = [
  ["#mark", "mark.png", { type: "png", omitBackground: true }],
  ["#button", "button.jpg", { type: "jpeg", quality: 82 }],
  ["#glow", "glow.jpg", { type: "jpeg", quality: 74 }],
];
(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({
    deviceScaleFactor: 2,
    viewport: { width: 1000, height: 1200 },
  });
  await page.goto(`file://${path.join(__dirname, "render.html")}`);
  await page.waitForLoadState("load");
  await page.waitForTimeout(400);
  for (const [selector, file, options] of jobs) {
    // Clip to whole pixels inside the element, so no neighbouring row bleeds in.
    const box = await page.locator(selector).boundingBox();
    const clip = {
      x: Math.ceil(box.x),
      y: Math.ceil(box.y),
      width: Math.floor(box.width),
      height: Math.floor(box.height),
    };
    await page.screenshot({ path: path.join(out, file), clip, ...options });
    console.log("✓", file);
  }
  await browser.close();
})();
