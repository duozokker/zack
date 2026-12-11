/* Zack mockup helpers: icon sprite, pixel-block wordmark, liquid-glass lens. */
(function () {
  const P = {
    sun: '<circle cx="12" cy="12" r="3.6"/><path d="M12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6 7 7M17 17l1.4 1.4M18.4 5.6 17 7M7 17l-1.4 1.4"/>',
    inbox: '<path d="M3.5 13 6.2 5.6A1 1 0 0 1 7.1 5h9.8a1 1 0 0 1 .9.6L20.5 13v5a1 1 0 0 1-1 1h-15a1 1 0 0 1-1-1z"/><path d="M3.5 13H8l1.2 2.6h5.6L16 13h4.5"/>',
    layers: '<path d="m12 3.5 8.5 4.5L12 12.5 3.5 8z"/><path d="m3.5 12.5 8.5 4.5 8.5-4.5"/><path d="m3.5 16.5 8.5 4.5 8.5-4.5" opacity=".55"/>',
    list: '<path d="M8.5 6h12M8.5 12h12M8.5 18h12M4 6h.01M4 12h.01M4 18h.01"/>',
    users: '<circle cx="9.5" cy="8" r="3.3"/><path d="M3.5 19.5v-.8a4.2 4.2 0 0 1 4.2-4.2h3.6a4.2 4.2 0 0 1 4.2 4.2v.8M16 4.9a3.3 3.3 0 0 1 0 6.2M20.5 19.5v-.8a4.2 4.2 0 0 0-2.8-3.95"/>',
    book: '<path d="M5 5a2 2 0 0 1 2-2h12v14H7a2 2 0 0 0-2 2z"/><path d="M5 19a2 2 0 0 0 2 2h12v-4M9 7.5h6"/>',
    history: '<path d="M3.5 12a8.5 8.5 0 1 0 2.7-6.2L3.5 8.3"/><path d="M3.5 3.8v4.5H8M12 7.8V12l2.8 1.8"/>',
    spark: '<path class="f" d="M12 2.5c.75 5.4 3.15 8.25 9.5 9.5-6.35 1.25-8.75 4.1-9.5 9.5-.75-5.4-3.15-8.25-9.5-9.5C8.85 10.75 11.25 7.9 12 2.5z"/>',
    plus: '<path d="M12 5v14M5 12h14"/>',
    search: '<circle cx="11" cy="11" r="6.5"/><path d="m20 20-4.3-4.3"/>',
    mic: '<rect x="9" y="3" width="6" height="11.5" rx="3"/><path d="M5.5 11.5a6.5 6.5 0 0 0 13 0M12 18v3"/>',
    check: '<path d="m5 12.8 4.3 4.2L19 7.5"/>',
    x: '<path d="M6.5 6.5 17.5 17.5M17.5 6.5 6.5 17.5"/>',
    clock: '<circle cx="12" cy="12" r="8.5"/><path d="M12 7.5V12l3 2"/>',
    doc: '<path d="M13.5 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8.5z"/><path d="M13.5 3v5.5H19M9 13h6M9 17h4"/>',
    more: '<path d="M6 12h.01M12 12h.01M18 12h.01" stroke-width="2.6"/>',
    up: '<path d="M12 19V5.5M6 11.5l6-6 6 6"/>',
    stop: '<circle cx="12" cy="12" r="8.5"/><path d="M6.2 6.2 17.8 17.8"/>',
    flag: '<path d="M5.5 21V4.5M5.5 5h11.5l-2.5 4 2.5 4H5.5"/>',
    cal: '<rect x="4" y="5" width="16" height="15.5" rx="2.5"/><path d="M4 10h16M8.5 3v4M15.5 3v4"/>',
    weight: '<path d="M5 19v-4M10 19V11M15 19V7.5M20 19V4"/>',
    link: '<path d="M10 14a4 4 0 0 0 5.7 0l3.3-3.3a4 4 0 0 0-5.7-5.7L12.4 6M14 10a4 4 0 0 0-5.7 0L5 13.3a4 4 0 0 0 5.7 5.7l.9-.9"/>',
    enter: '<path d="M19 5.5v6a3 3 0 0 1-3 3H5.5M9 10.5l-4 4 4 4"/>',
    chev: '<path d="m9.5 6 6 6-6 6"/>',
    back: '<path d="m14.5 6-6 6 6 6"/>',
    copy: '<rect x="8.5" y="8.5" width="11.5" height="11.5" rx="2.5"/><path d="M15.5 5.5A2 2 0 0 0 13.5 4h-7.5a2 2 0 0 0-2 2v7.5a2 2 0 0 0 1.5 1.94"/>',
    wave: '<path d="M4 10.5v3M8 7.5v9M12 4.5v15M16 8v8M20 10.5v3"/>',
    dots: '<circle cx="5.5" cy="12" r="1.6" class="f"/><circle cx="12" cy="12" r="1.6" class="f"/><circle cx="18.5" cy="12" r="1.6" class="f"/>',
  };
  const sprite = '<svg width="0" height="0" style="position:absolute" aria-hidden="true"><defs><style>.f{fill:currentColor;stroke:none}</style>' +
    Object.entries(P).map(([k, v]) => `<symbol id="i-${k}" viewBox="0 0 24 24">${v}</symbol>`).join('') + '</defs></svg>';
  document.body.insertAdjacentHTML('afterbegin', sprite);

  // ── Pixel-block letters, 7 × 7, strokes two blocks thick ───────────────
  const G = {
    Z: ['#######', '#######', '....###', '..###..', '###....', '#######', '#######'],
    A: ['..###..', '.#####.', '##...##', '##...##', '#######', '##...##', '##...##'],
    C: ['.######', '#######', '##.....', '##.....', '##.....', '#######', '.######'],
    K: ['##...##', '##..##.', '##.##..', '####...', '##.##..', '##..##.', '##...##'],
    z: ['#####', '...#.', '..#..', '.#...', '#####'], // optical size for 32 px and below
  };
  function rnd(a) { return function () { a |= 0; a = a + 0x6D2B79F5 | 0; let t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; }; }
  function buildWord(el) {
    const word = el.dataset.word || 'ZACK', s = +el.dataset.size || 20;
    const gap = el.dataset.gap != null ? +el.dataset.gap : Math.max(1, Math.round(s * .1));
    const kern = el.dataset.kern != null ? +el.dataset.kern : 1.1; // blocks between letters
    const R = rnd(+el.dataset.seed || 11), pitch = s + gap;
    let x0 = 0, i = 0, html = '', rows = 0;
    const texW = s * 46, texH = texW / 2; // one environment, shared by all blocks
    for (const ch of word) {
      const g = G[ch]; rows = g.length;
      g.forEach((row, r) => [...row].forEach((c, col) => {
        if (c !== '#') return;
        const x = x0 + col * pitch, y = r * pitch;
        // each block is tilted a little differently, so it shows another piece of the same room
        const jx = (R() - .5) * s * 2.6, jy = (R() - .5) * s * 2.2, l = (.9 + R() * .26).toFixed(2);
        const sx = (R() * s * 5).toFixed(1), sy = (R() * s * 2.5).toFixed(1);
        html += `<i style="left:${x}px;top:${y}px;--i:${i++};background-size:${s * 7}px ${s * 3.5}px,${texW}px ${texH}px;background-position:${-sx}px ${-sy}px,${-(x * .5 + s * 5 + jx).toFixed(1)}px ${-(y * .5 + s * 7.4 + jy).toFixed(1)}px;filter:brightness(${l}) saturate(.55)"></i>`;
      }));
      x0 += g[0].length * pitch + kern * pitch;
    }
    el.style.setProperty('--s', s + 'px');
    el.style.width = (x0 - kern * pitch - gap) + 'px';
    el.style.height = (rows * pitch - gap) + 'px';
    el.innerHTML = html;
  }
  document.querySelectorAll('.zk').forEach(buildWord);

  // ── Liquid-glass lens: the edge of a floating control bends what is behind it.
  // Chromium only (backdrop-filter with an SVG filter); everything else keeps the plain blur.
  const canLens = !!window.chrome && CSS.supports('backdrop-filter', 'url(#a)') && !matchMedia('(prefers-reduced-transparency: reduce)').matches;
  let lensId = 0;
  function lens(el) {
    if (!canLens) return;
    const w = Math.round(el.offsetWidth), h = Math.round(el.offsetHeight); if (!w || !h) return;
    const r = Math.min(parseFloat(getComputedStyle(el).borderTopLeftRadius) || 0, w / 2, h / 2);
    const band = +el.dataset.lens || 22, scale = +el.dataset.lensScale || 46, blur = el.dataset.lensBlur || 6;
    const c = document.createElement('canvas'); c.width = w; c.height = h; const ctx = c.getContext('2d'); const im = ctx.createImageData(w, h); const d = im.data;
    for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
      // signed distance to the rounded rect, and the inward normal
      const qx = Math.abs(x + .5 - w / 2) - (w / 2 - r), qy = Math.abs(y + .5 - h / 2) - (h / 2 - r);
      const ox = Math.max(qx, 0), oy = Math.max(qy, 0), len = Math.hypot(ox, oy);
      const dist = -(Math.min(Math.max(qx, qy), 0) + len - r); // > 0 inside
      let nx = 0, ny = 0;
      if (len > 0) { nx = ox / len; ny = oy / len; } else if (qx > qy) nx = 1; else ny = 1;
      nx *= Math.sign(x + .5 - w / 2) || 1; ny *= Math.sign(y + .5 - h / 2) || 1;
      let k = Math.max(0, 1 - dist / band); k = k * k * k; // strong at the rim, gone inside
      const i = (y * w + x) * 4; d[i] = 128 + nx * k * 127; d[i + 1] = 128 + ny * k * 127; d[i + 2] = 128; d[i + 3] = 255;
    }
    ctx.putImageData(im, 0, 0);
    const id = 'lens' + (++lensId);
    let host = document.getElementById('lens-host');
    if (!host) { document.body.insertAdjacentHTML('beforeend', '<svg id="lens-host" width="0" height="0" style="position:absolute" aria-hidden="true"></svg>'); host = document.getElementById('lens-host'); }
    host.insertAdjacentHTML('beforeend', `<filter id="${id}" x="0" y="0" width="${w}" height="${h}" filterUnits="userSpaceOnUse" primitiveUnits="userSpaceOnUse" color-interpolation-filters="sRGB"><feImage href="${c.toDataURL()}" x="0" y="0" width="${w}" height="${h}" result="map" preserveAspectRatio="none"/><feGaussianBlur in="SourceGraphic" stdDeviation="${blur}" result="b"/><feDisplacementMap in="b" in2="map" scale="${-scale}" xChannelSelector="R" yChannelSelector="G"/><feColorMatrix type="saturate" values="1.9"/></filter>`);
    el.style.backdropFilter = `url(#${id})`;
    el.classList.add('has-lens');
  }
  window.Zack = { buildWord, lens, canLens };
  requestAnimationFrame(() => document.querySelectorAll('[data-lens]').forEach(lens));
})();
