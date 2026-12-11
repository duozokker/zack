/**
 * Readers for the binary files the public tree ships: images, WAV sound and
 * TrueType fonts. Each reader returns the text the file carries outside its
 * pixels or samples, so the audit can scan it, and says whether the file
 * carries metadata at all. `stripImage` removes image metadata; the
 * `publish:strip-images` command applies it to every tracked image.
 *
 * Kept on purpose: PNG colour and layout chunks (sRGB, gAMA, cHRM, pHYs, tRNS,
 * bKGD, sBIT) and animation chunks, the JPEG JFIF and Adobe segments, and the
 * WebP animation chunks. None of them holds text.
 */
import { inflateSync } from "node:zlib";

export type Metadata = {
  /** Chunk or segment names that carry metadata, e.g. "tEXt", "APP1", "COM". */
  kinds: string[];
  /** Printable text found in them, for the name and host checks. */
  text: string;
};

const pngSafe = new Set([
  "IHDR",
  "PLTE",
  "IDAT",
  "IEND",
  "tRNS",
  "sRGB",
  "gAMA",
  "cHRM",
  "pHYs",
  "bKGD",
  "sBIT",
  "acTL",
  "fcTL",
  "fdAT",
]);
const webpSafe = new Set(["VP8 ", "VP8L", "VP8X", "ALPH", "ANIM", "ANMF"]);
const gifAnimation = new Set(["NETSCAPE2.0", "ANIMEXTS1.0"]);

/** Readable runs in a byte string: UTF-8, Latin-1 and UTF-16 text alike. */
export function printable(data: Buffer) {
  const runs = new Set<string>();
  for (const decoded of [
    data.toString("utf8"),
    data.toString("latin1"),
    data.toString("utf16le"),
    data.length > 1 ? data.subarray(1).toString("utf16le") : "",
  ])
    for (const run of decoded.match(/[\p{L}\p{N}\p{P}\p{S} ]{4,}/gu) ?? [])
      runs.add(run.trim());
  return [...runs].join("\n");
}

function inflated(data: Buffer) {
  try {
    return inflateSync(data);
  } catch {
    return Buffer.alloc(0);
  }
}

export type ImageFormat = "png" | "jpeg" | "webp" | "gif" | "ico" | "other";

export function imageFormat(data: Buffer): ImageFormat {
  if (data.length >= 8 && data.readUInt32BE(0) === 0x89504e47) return "png";
  if (data[0] === 0xff && data[1] === 0xd8) return "jpeg";
  if (
    data.toString("latin1", 0, 4) === "RIFF" &&
    data.toString("latin1", 8, 12) === "WEBP"
  )
    return "webp";
  if (data.toString("latin1", 0, 4) === "GIF8") return "gif";
  if (data.length >= 6 && data.readUInt32LE(0) === 0x00010000) return "ico";
  return "other";
}

type Piece = { kind: string; start: number; end: number; body: Buffer };

function pngChunks(data: Buffer): Piece[] {
  const pieces: Piece[] = [];
  for (let at = 8; at + 12 <= data.length; ) {
    const size = data.readUInt32BE(at);
    const kind = data.toString("latin1", at + 4, at + 8);
    const end = at + 12 + size;
    pieces.push({
      kind,
      start: at,
      end,
      body: data.subarray(at + 8, at + 8 + size),
    });
    at = end;
    if (kind === "IEND") break;
  }
  return pieces;
}

/** JPEG marker segments, including those between progressive scans. */
function jpegSegments(data: Buffer): Piece[] {
  const pieces: Piece[] = [];
  let at = 2;
  while (at + 4 <= data.length) {
    if (data[at] !== 0xff) {
      at++;
      continue;
    }
    const marker = data[at + 1];
    if (marker === 0xff) {
      at++;
      continue;
    }
    if (marker === 0xd9) break;
    if (marker === 0x00 || (marker >= 0xd0 && marker <= 0xd7)) {
      at += 2;
      continue;
    }
    const size = data.readUInt16BE(at + 2);
    const end = at + 2 + size;
    const kind =
      marker === 0xfe
        ? "COM"
        : marker >= 0xe0 && marker <= 0xef
          ? `APP${marker - 0xe0}`
          : `M${marker.toString(16)}`;
    pieces.push({ kind, start: at, end, body: data.subarray(at + 4, end) });
    at = end;
    if (marker === 0xda) {
      // Entropy-coded data runs until the next marker that is not a stuffed byte or a restart.
      while (
        at + 1 < data.length &&
        !(
          data[at] === 0xff &&
          data[at + 1] !== 0x00 &&
          !(data[at + 1] >= 0xd0 && data[at + 1] <= 0xd7)
        )
      )
        at++;
    }
  }
  return pieces;
}

function webpChunks(data: Buffer): Piece[] {
  const pieces: Piece[] = [];
  for (let at = 12; at + 8 <= data.length; ) {
    const kind = data.toString("latin1", at, at + 4);
    const size = data.readUInt32LE(at + 4);
    const end = Math.min(data.length, at + 8 + size + (size & 1));
    pieces.push({
      kind,
      start: at,
      end,
      body: data.subarray(at + 8, at + 8 + size),
    });
    at = end;
  }
  return pieces;
}

function jpegKeeps(p: Piece) {
  if (p.kind === "APP0") return p.body.toString("latin1", 0, 5) === "JFIF\0";
  if (p.kind === "APP14") return p.body.toString("latin1", 0, 5) === "Adobe";
  return !p.kind.startsWith("APP") && p.kind !== "COM";
}

function gifScan(data: Buffer): Metadata & { images: number } {
  let images = 0;
  const kinds: string[] = [];
  const texts: Buffer[] = [];
  // Header, logical screen descriptor and global colour table.
  let at = 13;
  if (data[10] & 0x80) at += 3 * 2 ** ((data[10] & 7) + 1);
  const blocks = () => {
    const parts: Buffer[] = [];
    while (at < data.length && data[at] !== 0) {
      parts.push(data.subarray(at + 1, at + 1 + data[at]));
      at += 1 + data[at];
    }
    at++;
    return Buffer.concat(parts);
  };
  while (at < data.length) {
    const kind = data[at];
    if (kind === 0x3b) break;
    if (kind === 0x21) {
      const label = data[at + 1];
      at += 2;
      if (label === 0xf9) blocks();
      else if (label === 0xff) {
        const app = data.toString("latin1", at + 1, at + 12);
        const body = blocks();
        if (!gifAnimation.has(app)) {
          kinds.push(`application ${app.trim()}`);
          texts.push(body);
        }
      } else {
        kinds.push(label === 0xfe ? "comment" : `extension ${label}`);
        texts.push(blocks());
      }
    } else if (kind === 0x2c) {
      images++;
      const packed = data[at + 9];
      at += 10;
      if (packed & 0x80) at += 3 * 2 ** ((packed & 7) + 1);
      at++; // LZW minimum code size
      blocks();
    } else break;
  }
  return { kinds, text: texts.map(printable).join("\n"), images };
}

/** The metadata an image carries; `kinds` is empty for a clean image. */
export function imageMetadata(data: Buffer): Metadata {
  const format = imageFormat(data);
  const kinds: string[] = [];
  const texts: string[] = [];
  if (format === "png")
    for (const c of pngChunks(data)) {
      if (pngSafe.has(c.kind)) continue;
      kinds.push(c.kind);
      if (c.kind === "zTXt") {
        const zero = c.body.indexOf(0);
        texts.push(c.body.toString("latin1", 0, zero));
        texts.push(printable(inflated(c.body.subarray(zero + 2))));
      } else if (c.kind === "iTXt") {
        const zero = c.body.indexOf(0);
        const compressed = c.body[zero + 1] === 1;
        let rest = zero + 3;
        rest = c.body.indexOf(0, rest) + 1; // language tag
        rest = c.body.indexOf(0, rest) + 1; // translated keyword
        texts.push(c.body.toString("utf8", 0, rest));
        const value = c.body.subarray(rest);
        texts.push(printable(compressed ? inflated(value) : value));
      } else if (c.kind === "iCCP") {
        const zero = c.body.indexOf(0);
        texts.push(c.body.toString("latin1", 0, zero));
        texts.push(printable(inflated(c.body.subarray(zero + 2))));
      } else texts.push(printable(c.body));
    }
  else if (format === "jpeg")
    for (const s of jpegSegments(data)) {
      if (jpegKeeps(s)) continue;
      kinds.push(s.kind);
      texts.push(printable(s.body));
    }
  else if (format === "webp")
    for (const c of webpChunks(data)) {
      if (webpSafe.has(c.kind)) continue;
      kinds.push(c.kind.trim());
      texts.push(printable(c.body));
    }
  else if (format === "gif") {
    const { kinds: gifKinds, text } = gifScan(data);
    return { kinds: gifKinds, text };
  } else if (format === "ico") {
    const count = data.readUInt16LE(4);
    for (let i = 0; i < count; i++) {
      const size = data.readUInt32LE(6 + 16 * i + 8);
      const offset = data.readUInt32LE(6 + 16 * i + 12);
      const image = data.subarray(offset, offset + size);
      if (imageFormat(image) === "png") {
        const inner = imageMetadata(image);
        kinds.push(...inner.kinds.map((k) => `icon ${i + 1} ${k}`));
        texts.push(inner.text);
      }
    }
  }
  return { kinds, text: texts.filter(Boolean).join("\n") };
}

/** The image without metadata. Pixel data and colour chunks stay byte for byte. */
export function stripImage(data: Buffer): Buffer {
  const format = imageFormat(data);
  if (format === "png")
    return Buffer.concat([
      data.subarray(0, 8),
      ...pngChunks(data)
        .filter((c) => pngSafe.has(c.kind))
        .map((c) => data.subarray(c.start, c.end)),
    ]);
  if (format === "jpeg") {
    const parts: Buffer[] = [data.subarray(0, 2)];
    let last = 2;
    for (const s of jpegSegments(data)) {
      parts.push(data.subarray(last, s.start));
      if (jpegKeeps(s)) parts.push(data.subarray(s.start, s.end));
      last = s.end;
    }
    parts.push(data.subarray(last));
    return Buffer.concat(parts);
  }
  if (format === "webp") {
    const kept = webpChunks(data).filter((c) => webpSafe.has(c.kind));
    const body = Buffer.concat(
      kept.map((c) => Buffer.from(data.subarray(c.start, c.end))),
    );
    const vp8x = kept.findIndex((c) => c.kind === "VP8X");
    if (vp8x >= 0) {
      // Clear the ICC, EXIF and XMP flags of the extended header.
      const offset = kept
        .slice(0, vp8x)
        .reduce((n, c) => n + (c.end - c.start), 0);
      body[offset + 8] &= ~(0x20 | 0x08 | 0x04);
    }
    const header = Buffer.alloc(12);
    header.write("RIFF", 0, "latin1");
    header.writeUInt32LE(body.length + 4, 4);
    header.write("WEBP", 8, "latin1");
    return Buffer.concat([header, body]);
  }
  if (imageMetadata(data).kinds.length > 0)
    throw new Error(`Stripping ${format} metadata is not supported.`);
  return data;
}

/** One frame of an animated WebP: where it sits on the canvas, how it is drawn, and the frame as a still WebP file. */
export type WebpFrame = {
  x: number;
  y: number;
  width: number;
  height: number;
  /** Alpha-blend onto the canvas (otherwise the rectangle is replaced). */
  blend: boolean;
  /** Clear the rectangle to transparent before the next frame. */
  dispose: boolean;
  still: Buffer;
};

/** The canvas and the frames of an animated WebP, or undefined for a still one. */
export function webpAnimation(
  data: Buffer,
): { width: number; height: number; frames: WebpFrame[] } | undefined {
  if (imageFormat(data) !== "webp") return undefined;
  const chunks = webpChunks(data);
  const header = chunks.find((c) => c.kind === "VP8X")?.body;
  const frames: WebpFrame[] = [];
  for (const c of chunks) {
    if (c.kind !== "ANMF") continue;
    const body = c.body;
    if (body.length < 16) throw new Error("an animation frame is cut off");
    const width = body.readUIntLE(6, 3) + 1;
    const height = body.readUIntLE(9, 3) + 1;
    const flags = body[15];
    const image = body.subarray(16);
    const alpha = image.toString("latin1", 0, 4) === "ALPH";
    const vp8x = Buffer.alloc(18);
    vp8x.write("VP8X", 0, "latin1");
    vp8x.writeUInt32LE(10, 4);
    vp8x[8] = alpha ? 0x10 : 0;
    vp8x.writeUIntLE(width - 1, 12, 3);
    vp8x.writeUIntLE(height - 1, 15, 3);
    const payload = Buffer.concat([Buffer.from("WEBP", "latin1"), vp8x, image]);
    const riff = Buffer.alloc(8);
    riff.write("RIFF", 0, "latin1");
    riff.writeUInt32LE(payload.length, 4);
    frames.push({
      x: body.readUIntLE(0, 3) * 2,
      y: body.readUIntLE(3, 3) * 2,
      width,
      height,
      blend: (flags & 0x02) === 0,
      dispose: (flags & 0x01) === 1,
      still: Buffer.concat([riff, payload]),
    });
  }
  if (!header || frames.length === 0) return undefined;
  return {
    width: header.readUIntLE(4, 3) + 1,
    height: header.readUIntLE(7, 3) + 1,
    frames,
  };
}

/**
 * The frames of an animated WebP as a viewer shows them: each frame drawn at
 * its offset onto what the earlier frames left, blended or replacing as the
 * frame says, and cleared afterwards when it asks to be disposed. `decode`
 * turns a still WebP into RGBA of its size; each result is RGBA of the canvas.
 */
export function* composedWebpFrames(
  data: Buffer,
  decode: (still: Buffer, width: number, height: number) => Buffer,
): Generator<Buffer> {
  const animation = webpAnimation(data);
  if (!animation) return;
  const { width, frames } = animation;
  const canvas = Buffer.alloc(width * animation.height * 4);
  const clear = (f: WebpFrame) => {
    for (let row = f.y; row < Math.min(f.y + f.height, animation.height); row++)
      canvas.fill(
        0,
        (row * width + f.x) * 4,
        (row * width + Math.min(f.x + f.width, width)) * 4,
      );
  };
  let previous: WebpFrame | undefined;
  for (const f of frames) {
    if (previous?.dispose) clear(previous);
    const pixels = decode(f.still, f.width, f.height);
    for (let row = 0; row < f.height && f.y + row < animation.height; row++)
      for (let col = 0; col < f.width && f.x + col < width; col++) {
        const s = (row * f.width + col) * 4;
        const d = ((f.y + row) * width + f.x + col) * 4;
        const sa = pixels[s + 3] / 255;
        if (!f.blend || sa === 1) {
          pixels.copy(canvas, d, s, s + 4);
          continue;
        }
        const da = canvas[d + 3] / 255;
        const oa = sa + da * (1 - sa);
        for (let k = 0; k < 3; k++)
          canvas[d + k] =
            oa === 0
              ? 0
              : Math.round(
                  (pixels[s + k] * sa + canvas[d + k] * da * (1 - sa)) / oa,
                );
        canvas[d + 3] = Math.round(oa * 255);
      }
    yield Buffer.from(canvas);
    previous = f;
  }
}

/**
 * Every image stream in an icon file (ICO or CUR), each as a file of its own:
 * PNG streams as they are, bitmap streams as a BMP with its file header. An
 * entry that cannot be read is returned with the reason instead.
 */
export function iconStreams(
  data: Buffer,
): ({ ext: ".png" | ".bmp"; data: Buffer } | { problem: string })[] {
  if (
    data.length < 6 ||
    data.readUInt16LE(0) !== 0 ||
    ![1, 2].includes(data.readUInt16LE(2))
  )
    return [];
  const count = data.readUInt16LE(4);
  const streams: ReturnType<typeof iconStreams> = [];
  for (let i = 0; i < count; i++) {
    const at = 6 + 16 * i;
    const entry = `icon entry ${i + 1}/${count}`;
    if (at + 16 > data.length) {
      streams.push({ problem: `${entry} is cut off` });
      continue;
    }
    const size = data.readUInt32LE(at + 8);
    const offset = data.readUInt32LE(at + 12);
    if (size === 0 || offset + size > data.length) {
      streams.push({ problem: `${entry} points outside the file` });
      continue;
    }
    const stream = data.subarray(offset, offset + size);
    if (stream.subarray(0, 8).equals(Buffer.from("89504e470d0a1a0a", "hex"))) {
      streams.push({ ext: ".png", data: Buffer.from(stream) });
      continue;
    }
    // A bitmap stream is a DIB whose height counts the colour and the mask rows.
    const dib = Buffer.from(stream);
    if (dib.length < 40 || dib.readUInt32LE(0) < 40) {
      streams.push({ problem: `${entry} has no complete bitmap header` });
      continue;
    }
    dib.writeInt32LE(dib.readInt32LE(8) / 2, 8);
    const bits = dib.readUInt16LE(14);
    const colours = bits <= 8 ? dib.readUInt32LE(32) || 1 << bits : 0;
    const file = Buffer.alloc(14);
    file.write("BM", 0, "latin1");
    file.writeUInt32LE(14 + dib.length, 2);
    file.writeUInt32LE(14 + dib.readUInt32LE(0) + colours * 4, 10);
    streams.push({ ext: ".bmp", data: Buffer.concat([file, dib]) });
  }
  return streams;
}

/**
 * True for an animated PNG, a GIF with more than one image, and a WebP whose
 * header declares an animation or that holds an animation frame.
 */
export function isAnimated(data: Buffer) {
  const format = imageFormat(data);
  if (format === "png") return pngChunks(data).some((c) => c.kind === "acTL");
  if (format === "gif") return gifScan(data).images > 1;
  return (
    format === "webp" &&
    webpChunks(data).some(
      (c) =>
        c.kind === "ANMF" || (c.kind === "VP8X" && (c.body[0] & 0x02) !== 0),
    )
  );
}

/** WAV: anything besides the format, the samples and their timing is metadata. */
export function wavMetadata(data: Buffer): Metadata | undefined {
  if (
    data.toString("latin1", 0, 4) !== "RIFF" ||
    data.toString("latin1", 8, 12) !== "WAVE"
  )
    return undefined;
  const kinds: string[] = [];
  const texts: string[] = [];
  for (const c of webpChunks(data)) {
    if (["fmt ", "data", "fact"].includes(c.kind)) continue;
    kinds.push(c.kind.trim());
    texts.push(printable(c.body));
  }
  return { kinds, text: texts.join("\n") };
}

/** TrueType and OpenType: the strings of the `name` table (family, designer, licence, URLs). */
export function fontStrings(data: Buffer): string | undefined {
  const tag = data.toString("latin1", 0, 4);
  if (tag !== "\0\x01\0\0" && tag !== "OTTO" && tag !== "true")
    return undefined;
  const tables = data.readUInt16BE(4);
  for (let i = 0; i < tables; i++) {
    const record = 12 + 16 * i;
    if (data.toString("latin1", record, record + 4) !== "name") continue;
    const table = data.readUInt32BE(record + 8);
    const count = data.readUInt16BE(table + 2);
    const storage = table + data.readUInt16BE(table + 4);
    const strings = new Set<string>();
    for (let n = 0; n < count; n++) {
      const at = table + 6 + 12 * n;
      const platform = data.readUInt16BE(at);
      const length = data.readUInt16BE(at + 8);
      const offset = data.readUInt16BE(at + 10);
      const raw = data.subarray(storage + offset, storage + offset + length);
      strings.add(
        platform === 1
          ? raw.toString("latin1")
          : Buffer.from(raw).swap16().toString("utf16le"),
      );
    }
    return [...strings].join("\n");
  }
  return "";
}
