// Draws apps/web/public/favicon.ico from favicon.svg: the browser renders the
// vector at 16, 32 and 48 px, and each size is kept as a PNG stream in one icon.
// Usage: PW=/path/to/node_modules/playwright node docs/brand/favicon.cjs
const { chromium } = require(process.env.PW);
const fs = require('fs');
const path = require('path');
const R = path.join(__dirname, '../..');
const sizes = [16, 32, 48];
(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 200, height: 100 } });
  const svg = 'file://' + path.join(R, 'apps/web/public/favicon.svg');
  const sheet = path.join(fs.mkdtempSync(path.join(require('os').tmpdir(), 'favicon-')), 'sheet.html');
  fs.writeFileSync(sheet, '<body style="margin:0">' + sizes.map((s) => `<img id="s${s}" src="${svg}" width="${s}" height="${s}" style="display:block">`).join(''));
  await page.goto('file://' + sheet);
  await page.evaluate(() => Promise.all([...document.images].map((i) => i.decode())));
  const pngs = [];
  for (const s of sizes) pngs.push(await page.locator(`#s${s}`).screenshot({ omitBackground: true }));
  await browser.close();
  fs.rmSync(path.dirname(sheet), { recursive: true });
  const head = Buffer.alloc(6 + 16 * sizes.length);
  head.writeUInt16LE(1, 2); // icon
  head.writeUInt16LE(sizes.length, 4);
  let offset = head.length;
  sizes.forEach((s, i) => {
    const at = 6 + 16 * i;
    head.writeUInt8(s, at);
    head.writeUInt8(s, at + 1);
    head.writeUInt16LE(1, at + 4); // planes
    head.writeUInt16LE(32, at + 6); // bits per pixel
    head.writeUInt32LE(pngs[i].length, at + 8);
    head.writeUInt32LE(offset, at + 12);
    offset += pngs[i].length;
  });
  fs.writeFileSync(path.join(R, 'apps/web/public/favicon.ico'), Buffer.concat([head, ...pngs]));
  console.log('✓ apps/web/public/favicon.ico');
})();
