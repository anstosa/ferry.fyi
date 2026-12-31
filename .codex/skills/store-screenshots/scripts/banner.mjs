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

// compose each placement independently using the measured foreground bounds
const apple = [
  {
    file: "header.png",
    width: 3840,
    height: 1646,
    brandX: 192,
    brandScale: 3.4,
    phonesX: 1630,
    phonesScale: 2.78,
    safe: [1097, 493, 1646, 661]
  },
  {
    file: "search.png",
    width: 3840,
    height: 2560,
    brandX: 130,
    brandScale: 2.64,
    phonesX: 1180,
    phonesScale: 3.5,
    safe: [836, 765, 2168, 1030]
  }
];
// reject padded compositions and edge-clipped devices before rendering
for (const layout of apple) {
  const { width, height, brandX, brandScale, phonesX, phonesScale } = layout;
  assert.equal(width, 3840);
  assert.equal(height, layout.file === "header.png" ? 1646 : 2560);
  const right = phonesX + 722 * phonesScale;
  const phoneHeight = 537 * phonesScale;
  assert(brandX > 0 && brandX + 370 * brandScale < phonesX && right < width);
  assert((right - brandX) / width >= 0.85 && (right - brandX) / width <= 0.95);
  assert(phoneHeight / height >= 0.72 && phoneHeight < height);
}

// keep the default inspection path free of rendering and writes
if (values.check) {
  console.log(
    "Verified original banner, three reviewed iPhone JPEG hashes and full-frame Apple layouts."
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
      const photos = [];
      // decode the full-resolution source once per scene
      for (const { shot, jpeg } of screens) {
        const image = await decode(`data:image/jpeg;base64,${jpeg}`);
        // confirm decoded dimensions before fitting the entire capture
        if (image.width !== 1179 || image.height !== 2556)
          throw new Error(shot);
        photos.push(image);
      }
      // render directly from native captures at each output resolution
      const insertScreens = (ctx) => {
        // keep the foreground phone rim over both tilted screens
        for (const [
          index,
          { x, y, width, height, angle }
        ] of screens.entries()) {
          const image = photos[index];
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
      };
      insertScreens(ctx);

      // separate the original white mark and lettering from the teal water
      const brand = document.createElement("canvas");
      brand.width = 440;
      brand.height = 630;
      const pixels = ctx.getImageData(0, 0, brand.width, brand.height);
      // retain the antialiased contours of each letter
      for (let offset = 0; offset < pixels.data.length; offset += 4) {
        pixels.data[offset + 3] = Math.max(0, (pixels.data[offset] - 18) * 2);
      }
      brand.getContext("2d").putImageData(pixels, 0, 0);
      // redraw the original device shells at the target scale
      const shells = new Path2D();
      // combine the tilted outlines with the central phone
      for (const { x, y, angle, width, height } of screens) {
        const rim = new Path2D();
        rim.roundRect(-7, -8, width + 14, height + 16, 37);
        shells.addPath(rim, new DOMMatrix().translate(x, y).rotate(angle));
      }
      const outputs = [canvas.toDataURL().split(",")[1]];
      // frame copy and phones independently on each full-bleed canvas
      for (const {
        width,
        height,
        brandX,
        brandScale,
        phonesX,
        phonesScale
      } of apple) {
        const surface = document.createElement("canvas");
        surface.width = width;
        surface.height = height;
        const context = surface.getContext("2d", { alpha: false });
        context.imageSmoothingQuality = "high";
        context.drawImage(artwork, 0, 0, 425, 111, 0, 0, width, height);
        const depth = context.createLinearGradient(0, 0, 0, height);
        depth.addColorStop(0, "rgba(0, 61, 66, 0.05)");
        depth.addColorStop(1, "rgba(0, 41, 51, 0.93)");
        context.fillStyle = depth;
        context.fillRect(0, 0, width, height);
        context.shadowColor = "rgba(0, 25, 28, 0.5)";
        context.shadowBlur = 28;
        context.shadowOffsetY = 14;
        context.drawImage(
          brand,
          brandX - 53 * brandScale,
          height / 2 - 283 * brandScale,
          brand.width * brandScale,
          brand.height * brandScale
        );
        context.translate(
          phonesX - 443 * phonesScale,
          height / 2 - 314.5 * phonesScale
        );
        context.scale(phonesScale, phonesScale);
        context.fillStyle = "black";
        context.fill(shells);
        context.shadowColor = "transparent";
        context.clip(shells);
        context.drawImage(artwork, 0, 0);
        insertScreens(context);
        outputs.push(surface.toDataURL().split(",")[1]);
      }
      return outputs;
    },
    { template: master.toString("base64"), screens, apple }
  );
  const [social, ...placements] = rendered.map(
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
    ...apple.map(
      // encode each placement as rgb without alpha
      ({ file, width, height }, index) => [
        file,
        placements[index].png(),
        width,
        height,
        "png"
      ]
    )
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
