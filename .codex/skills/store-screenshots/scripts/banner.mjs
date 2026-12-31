#!/usr/bin/env node

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

// pin the original frame layout even after social.png is refreshed
const original =
  "07e09f046f8382ed3623fa1f4ea37c773ab9d3e8:client/static/images/social.png";
const originalHash =
  "19dbaeb700abc1fab90cd5c4102f5ef764b128573a15a5ba39a0af901b0dd495";
const { values } = parseArgs({
  options: {
    check: { type: "boolean" },
    output: { type: "string" },
    template: { type: "string" },
    manifest: {
      type: "string",
      default: "store-metadata/apple/screenshot-manifest.json"
    }
  }
});
assert(
  Boolean(values.check) !== Boolean(values.output),
  "Choose --check or --output NEW-DIRECTORY"
);
const master = values.template
  ? readFileSync(values.template)
  : execFileSync("git", ["show", original], { maxBuffer: 4_000_000 });
// verify the actual template and selected native captures before opening chromium
const hash = (bytes) => createHash("sha256").update(bytes).digest("hex");
assert.equal(hash(master), originalHash, "Unexpected phone frame template");
const manifest = JSON.parse(readFileSync(values.manifest, "utf8"));
assert.equal(manifest.locale, "en-US");
assert(
  manifest.build && /^[a-f0-9]{40}$/u.test(manifest.sourceRef),
  "Missing capture build or source reference"
);
const root = resolve(values.manifest, "..");
// measure each rotated screen from the inside of the original black bezel
const frames = [
  { shot: "03-cameras", x: 450, y: 78, width: 218, height: 499, angle: -4 },
  { shot: "02-map", x: 941, y: 69, width: 217, height: 483, angle: 3.8 },
  { shot: "01-schedule", x: 688, y: 54, width: 231, height: 521, angle: 0 }
];
const screens = [];
const sourceFiles = [];
// reject stale checksums, duplicate selectors and mismatched form factors
for (const frame of frames) {
  const matches = manifest.shots.filter(
    // identify the exact reviewed iphone scene
    (shot) => shot.profile === "iphone" && shot.shot === frame.shot
  );
  assert.equal(matches.length, 1, frame.shot);
  const [entry] = matches;
  assert.equal(entry.file, `en-US/screenshots/iphone/${frame.shot}.jpg`);
  assert(
    entry.jpegVisuallyReviewed === true && entry.rawVisuallyReviewed === true
  );
  assert(entry.width === 1179 && entry.height === 2556);
  const bytes = readFileSync(join(root, entry.file));
  assert.equal(hash(bytes), entry.jpegSha256, entry.file);
  sourceFiles.push({
    file: entry.file,
    sha256: entry.jpegSha256,
    capturedAt: entry.capturedAt,
    sourceRun: entry.sourceRun ?? manifest.runId
  });
  screens.push({ ...frame, jpeg: bytes.toString("base64") });
}

// keep all phones and copy inside the universal header and search art zone
const safe = { x: 1921, y: 660, width: 1402, height: 962 };
const apple = { x: 1942, y: 784, width: 1360, height: 714 };
assert(apple.x >= safe.x && apple.y >= safe.y);
assert(apple.x + apple.width <= safe.x + safe.width);
assert(apple.y + apple.height <= safe.y + safe.height);
assert.equal(apple.width * 630, apple.height * 1200);

// keep the default inspection path free of rendering and writes
if (values.check) {
  console.log(
    "Verified original banner, three reviewed iPhone JPEG hashes and Apple safe-area bounds."
  );
  process.exit(0);
}

// reuse the repo's pinned favicon encoder for opaque rgb png and jpeg output
const require = createRequire(import.meta.url);
const sharp = createRequire(require.resolve("favicons"))("sharp");
const { chromium } = await import("@playwright/test");
const { output } = values;
mkdirSync(output, { recursive: true });
const browser = await chromium.launch();
try {
  const page = await browser.newPage();
  const rendered = await page.evaluate(
    // insert native pixels in back-to-front order on the flattened template
    async ({ template, screens, apple }) => {
      // decode local bytes without contacting the network
      const decode = async (uri) => {
        const image = new Image();
        image.src = uri;
        await image.decode();
        return image;
      };
      const artwork = await decode(`data:image/png;base64,${template}`);
      const canvas = document.createElement("canvas");
      canvas.width = 1200;
      canvas.height = 630;
      const ctx = canvas.getContext("2d", { alpha: false });
      ctx.drawImage(artwork, 0, 0);
      ctx.imageSmoothingQuality = "high";
      // keep the foreground phone's original rim over both tilted screens
      for (const { shot, x, y, width, height, angle, jpeg } of screens) {
        const image = await decode(`data:image/jpeg;base64,${jpeg}`);
        // confirm decoded dimensions before fitting the entire capture
        if (image.width !== 1179 || image.height !== 2556)
          throw new Error(shot);
        ctx.save();
        // shield the central metal frame from the rear screens
        if (angle) {
          ctx.beginPath();
          ctx.rect(0, 0, 1200, 630);
          ctx.roundRect(681, 46, 245, 537, 39);
          ctx.clip("evenodd");
        }
        ctx.translate(x, y);
        ctx.rotate((angle * Math.PI) / 180);
        ctx.beginPath();
        ctx.roundRect(0, 0, width, height, 29);
        ctx.clip();
        const h = (width * image.height) / image.width;
        // continue the status and navigation background into the taller frame
        const gap = (height - h) / 2;
        ctx.drawImage(
          image,
          200,
          2,
          image.width - 400,
          1,
          0,
          0,
          width,
          height / 2
        );
        ctx.drawImage(
          image,
          200,
          image.height - 3,
          image.width - 400,
          1,
          0,
          height / 2,
          width,
          height / 2
        );
        ctx.beginPath();
        ctx.roundRect(0, gap, width, h, width * 0.16);
        ctx.clip();
        ctx.drawImage(image, 0, gap, width, h);
        ctx.restore();
      }
      const universal = document.createElement("canvas");
      universal.width = 5244;
      universal.height = 2950;
      const context = universal.getContext("2d", { alpha: false });
      // carry the original open-water contours across the whole apple canvas
      context.drawImage(
        artwork,
        0,
        0,
        425,
        111,
        0,
        0,
        universal.width,
        universal.height
      );
      const depth = context.createLinearGradient(0, 0, 0, universal.height);
      depth.addColorStop(0, "rgba(0, 61, 66, 0.05)");
      depth.addColorStop(1, "rgba(0, 41, 51, 0.93)");
      context.fillStyle = depth;
      context.fillRect(0, 0, universal.width, universal.height);
      const layer = document.createElement("canvas");
      layer.width = canvas.width;
      layer.height = canvas.height;
      const overlay = layer.getContext("2d");
      const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height);
      // extract the white mark and lettering from the original teal background
      for (let y = 0; y < canvas.height; y++) {
        // preserve solid letter centers and their antialiased edges
        for (let x = 0; x < canvas.width; x++) {
          const offset = (y * canvas.width + x) * 4;
          pixels.data[offset + 3] =
            x < 440 ? Math.max(0, (pixels.data[offset] - 18) * 2) : 0;
        }
      }
      overlay.putImageData(pixels, 0, 0);
      // preserve each original phone shell and its native inserts as one layer
      for (const { x, y, angle, width, height } of screens) {
        overlay.save();
        overlay.translate(x, y);
        overlay.rotate((angle * Math.PI) / 180);
        overlay.beginPath();
        overlay.roundRect(-7, -8, width + 14, height + 16, 37);
        overlay.setTransform(1, 0, 0, 1, 0, 0);
        overlay.clip();
        overlay.drawImage(canvas, 0, 0);
        overlay.restore();
      }
      context.shadowColor = "rgba(0, 25, 28, 0.5)";
      context.shadowBlur = 22;
      context.shadowOffsetY = 10;
      context.drawImage(layer, apple.x, apple.y, apple.width, apple.height);
      return [
        canvas.toDataURL().split(",")[1],
        universal.toDataURL().split(",")[1]
      ];
    },
    { template: master.toString("base64"), screens, apple }
  );
  const [social, universal] = rendered.map(
    // flatten every output before encoding it
    (data) => sharp(Buffer.from(data, "base64")).removeAlpha()
  );
  const exports = [
    ["social.png", social.clone().png(), 1200, 630, "png"],
    [
      "featureGraphic.jpg",
      social
        .resize(1024, 500, { fit: "cover" })
        .jpeg({ quality: 95, chromaSubsampling: "4:4:4" }),
      1024,
      500,
      "jpeg"
    ],
    ["banner.png", universal.png(), 5244, 2950, "png"]
  ];
  const results = [];
  // verify the actual encoded bytes and retain hashes for store readback
  for (const [file, encoder, width, height, format] of exports) {
    const bytes = await encoder.toBuffer();
    const meta = await sharp(bytes).metadata();
    assert.deepEqual(
      [meta.width, meta.height, meta.format, meta.channels, meta.hasAlpha],
      [width, height, format, 3, false]
    );
    // keep google exports under the play size limit
    if (format === "jpeg") assert(bytes.length < 8_000_000);
    writeFileSync(join(output, file), bytes, { flag: "wx" });
    results.push({
      file,
      width,
      height,
      format,
      sha256: hash(bytes),
      bytes: bytes.length
    });
  }
  const receipt = {
    originalHash,
    sourceFiles,
    profile: "iphone",
    locale: manifest.locale,
    sourceRef: manifest.sourceRef,
    build: manifest.build,
    frames,
    safe,
    apple,
    results
  };
  writeFileSync(
    join(output, "banner.json"),
    JSON.stringify(receipt, null, 2) + "\n",
    { flag: "wx" }
  );
} finally {
  await browser.close();
}
