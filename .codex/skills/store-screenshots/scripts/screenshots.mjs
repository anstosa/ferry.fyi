#!/usr/bin/env node

import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { parseArgs } from "node:util";

let recipe = JSON.parse(
  fs.readFileSync(new URL("./recipe.json", import.meta.url), "utf8")
);
const defaults = [
  "iphone",
  "ipad",
  "android-phone",
  "android-tablet-7",
  "android-tablet-10"
];
const help = `Usage (from repo root):
  node .codex/skills/store-screenshots/scripts/screenshots.mjs list
  node .codex/skills/store-screenshots/scripts/screenshots.mjs capture \\
    --profile NAME --device ID --shot ID --build LABEL --output DIRECTORY
  node .codex/skills/store-screenshots/scripts/screenshots.mjs verify \\
    --output DIRECTORY [--profile NAME ...]

capture: first navigate the native app to the shot; this only captures the screen.
  --input FILE   Import an existing native PNG instead of calling adb/xcrun.
  --recipe FILE  Use a task-specific copy of recipe.json (also pass to verify).
  --locale TAG   Locale destination; defaults to en-US (also pass to verify).
verify: defaults to all five profiles (iphone, ipad, phone, 7-inch and 10-inch tablets).
  --provenance FILE  Native evidence index for imports and Android devices.
                     Defaults to OUTPUT/provenance.json when it exists.
  Android-only: --profile android-phone --profile android-tablet-7 --profile android-tablet-10
  Explicit profiles replace defaults; fewer profiles prove only partial coverage.
Outputs: <directory>/<apple|google>/<locale>/<profile>/{raw/*.png,*.jpg,*.json}
Existing files are never replaced. Use list for profiles and scene instructions.
`;

// produce compact artifact checksums
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

// distinguish original png captures from mislabeled image files
const isPng = (bytes) =>
  bytes.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]));

// reject incomplete or inconsistent artifacts
const requireValue = (condition, message) => {
  // keep failures actionable
  if (!condition) throw new Error(message);
};

// resolve only checked-in device profiles
const getProfile = (name) => {
  requireValue(
    Object.hasOwn(recipe.profiles, name),
    `Unknown profile: ${name}`
  );
  const profile = recipe.profiles[name];
  const minimum =
    profile.store === "apple" ? 1 : name.startsWith("android-tablet") ? 4 : 2;
  const maximum = profile.store === "apple" ? 10 : 8;
  requireValue(
    recipe.shots.length >= minimum && recipe.shots.length <= maximum,
    `${name}: recipe requires ${minimum}–${maximum} scenes`
  );
  return profile;
};

// select the store and locale destination
const profileDirectory = (output, name, locale) =>
  path.join(path.resolve(output), getProfile(name).store, locale, name);

// export or compare the decoded capture without scaling it
const inspectImage = async (page, bytes, exported) =>
  page.evaluate(
    async ({ raw, jpeg }) => {
      // decode in the same browser used by the jpeg exporter
      const decode = async (base64) => {
        const response = await fetch(
          `data:application/octet-stream;base64,${base64}`
        );
        return createImageBitmap(await response.blob());
      };
      const image = await decode(raw);
      const { width, height } = image;
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = height;
      const context = canvas.getContext("2d", { alpha: false });
      context.fillStyle = "#ffffff";
      context.fillRect(0, 0, width, height);
      context.drawImage(image, 0, 0);
      image.close();
      // use the same white background for the original and its export
      if (!jpeg)
        return {
          width,
          height,
          jpeg: canvas.toDataURL("image/jpeg", 0.97).split(",")[1]
        };
      const decoded = await decode(jpeg);
      const jpegSize = { width: decoded.width, height: decoded.height };
      // do not compare a stretched or partially overlapping image
      if (jpegSize.width !== width || jpegSize.height !== height) {
        decoded.close();
        return { width, height, jpegSize };
      }
      const original = context.getImageData(0, 0, width, height).data;
      context.drawImage(decoded, 0, 0);
      decoded.close();
      const actual = context.getImageData(0, 0, width, height).data;
      let error = 0;
      let outliers = 0;
      // keep the full pixel arrays inside the browser
      for (let i = 0; i < original.length; i += 4) {
        const red = Math.abs(original[i] - actual[i]);
        const green = Math.abs(original[i + 1] - actual[i + 1]);
        const blue = Math.abs(original[i + 2] - actual[i + 2]);
        error += red + green + blue;
        // allow localized loss around sharp edges
        if (Math.max(red, green, blue) > 48) outliers++;
      }
      const pixels = width * height;
      return {
        width,
        height,
        jpegSize,
        meanError: error / (pixels * 3),
        outlierFraction: outliers / pixels
      };
    },
    { raw: bytes.toString("base64"), jpeg: exported?.toString("base64") }
  );

// fail instead of resizing a mismatched device capture
const checkDimensions = (image, profile, label) => {
  requireValue(
    image.width === profile.width && image.height === profile.height,
    `${label}: expected ${profile.width}x${profile.height}, got ${image.width}x${image.height}`
  );
};

// collect one native png without shell interpolation
const nativeCapture = (profile, device) => {
  // target only the explicitly selected android device
  if (profile.platform === "android") {
    return execFileSync("adb", ["-s", device, "exec-out", "screencap", "-p"], {
      maxBuffer: 64 * 1024 * 1024,
      timeout: 30_000
    });
  }
  const temporary = fs.mkdtempSync(path.join(os.tmpdir(), "ferry-store-"));
  try {
    const file = path.join(temporary, "capture.png");
    execFileSync(
      "xcrun",
      ["simctl", "io", device, "screenshot", "--type=png", file],
      { timeout: 30_000, stdio: ["ignore", "ignore", "pipe"] }
    );
    return fs.readFileSync(file);
  } finally {
    fs.rmSync(temporary, { recursive: true, force: true });
  }
};

// capture and export one scene with a provenance receipt
const capture = async (page, options) => {
  requireValue(
    options.profile?.length === 1,
    "capture requires exactly one --profile"
  );
  // require explicit provenance instead of guessing an installed build
  for (const key of ["device", "shot", "build", "output"]) {
    requireValue(options[key]?.trim(), `capture requires --${key}`);
  }
  requireValue(
    recipe.shots.some((shot) => shot.id === options.shot),
    `Unknown shot: ${options.shot}`
  );
  const name = options.profile[0];
  const profile = getProfile(name);
  const directory = profileDirectory(options.output, name, options.locale);
  const rawFile = path.join(directory, "raw", `${options.shot}.png`);
  const jpegFile = path.join(directory, `${options.shot}.jpg`);
  const receiptFile = path.join(directory, `${options.shot}.json`);
  // preserve prior or interrupted runs
  for (const file of [rawFile, jpegFile, receiptFile]) {
    requireValue(
      !fs.existsSync(file),
      `Already exists: ${file}; use a fresh run directory`
    );
  }
  const capturedAt = options.input ? null : new Date().toISOString();
  const png = options.input
    ? fs.readFileSync(options.input)
    : nativeCapture(profile, options.device);
  requireValue(isPng(png), "Capture is not a PNG");
  const image = await inspectImage(page, png);
  checkDimensions(image, profile, options.shot);
  const jpeg = Buffer.from(image.jpeg, "base64");
  requireValue(
    jpeg.length <= 8_000_000,
    "JPEG exceeds this workflow's 8 MB limit"
  );
  fs.mkdirSync(path.dirname(rawFile), { recursive: true });
  fs.writeFileSync(rawFile, png, { flag: "wx" });
  fs.writeFileSync(jpegFile, jpeg, { flag: "wx" });
  const receipt = {
    schema: 1,
    profile: name,
    locale: options.locale,
    shot: options.shot,
    build: options.build,
    device: options.device,
    source: options.input
      ? "import"
      : profile.platform === "ios"
        ? "simctl"
        : "adb",
    capturedAt,
    exportedAt: new Date().toISOString(),
    width: image.width,
    height: image.height,
    rawSha256: sha256(png),
    jpegSha256: sha256(jpeg)
  };
  fs.writeFileSync(receiptFile, `${JSON.stringify(receipt, null, 2)}\n`, {
    flag: "wx"
  });
  console.log(`Captured ${name}/${options.shot}: ${jpegFile}`);
};

// require a recorded capture time with its time zone
const isCaptureTime = (value) =>
  typeof value === "string" &&
  /^\d{4}-\d{2}-\d{2}T.+(?:Z|[+-]\d{2}:\d{2})$/.test(value) &&
  Number.isFinite(Date.parse(value));

// confirm an imported image matches its retained native capture
const verifyImport = (source, receipt, platform, evidenceDirectory, label) => {
  requireValue(
    typeof source?.file === "string" &&
      source.file.length > 0 &&
      isCaptureTime(source.capturedAt) &&
      source.sha256 === receipt.rawSha256 &&
      source.device === receipt.device &&
      source.build === receipt.build,
    `${label}: missing or mismatched native import evidence`
  );
  requireValue(
    typeof source.captureRecord === "string" && source.captureRecord.length > 0,
    `${label}: missing original native capture record`
  );
  const original = fs.readFileSync(
    path.resolve(evidenceDirectory, source.file)
  );
  requireValue(
    sha256(original) === receipt.rawSha256,
    `${label}: original native import checksum mismatch`
  );
  let records;
  // require readable original capture evidence alongside the imported png
  try {
    records = JSON.parse(
      fs.readFileSync(
        path.resolve(evidenceDirectory, source.captureRecord),
        "utf8"
      )
    );
  } catch {
    throw new Error(`${label}: could not read original native capture record`);
  }
  const fileName = path.win32.basename(source.file);
  // preserve observed device and build claims when recorded at capture
  const matchesDeviceAndBuild = (record) =>
    (record.device === undefined || record.device === receipt.device) &&
    (record.build === undefined || record.build === receipt.build);
  const mismatch = `${label}: original native capture record mismatch`;
  // match one exact scene in a windows capture manifest
  if (platform === "android") {
    const matches = Array.isArray(records)
      ? records.filter(
          (record) =>
            record?.profile === receipt.profile && record.shot === receipt.shot
        )
      : [];
    const [record] = matches;
    requireValue(
      matches.length === 1 &&
        record.rawSha256 === receipt.rawSha256 &&
        matchesDeviceAndBuild(record) &&
        Array.isArray(record.nativeCaptureEvidence) &&
        record.nativeCaptureEvidence.some(
          (entry) =>
            typeof entry?.path === "string" &&
            path.win32.basename(entry.path) === fileName &&
            entry.capturedAt === source.capturedAt
        ),
      mismatch
    );
    return;
  }
  // old mac records identify the scene in the original png filename
  const scene = receipt.shot.slice(3);
  const stem = `-${fileName.slice(0, -4)}-`;
  const matchesShot =
    records?.shot === undefined
      ? stem.includes(`-${receipt.shot}-`) ||
        (!/-\d{2}-/.test(stem) &&
          recipe.shots.filter(({ id }) => id.slice(3) === scene).length === 1 &&
          stem.includes(`-${scene}-`))
      : records.shot === receipt.shot;
  const remoteFile =
    typeof records?.remotePath === "string"
      ? path.win32.basename(records.remotePath)
      : "";
  requireValue(
    records?.sha256 === receipt.rawSha256 &&
      records.capturedAt === source.capturedAt &&
      matchesShot &&
      (records.profile === undefined || records.profile === receipt.profile) &&
      matchesDeviceAndBuild(records) &&
      (remoteFile === fileName || remoteFile === `review-${fileName}`),
    mismatch
  );
};

// validate the observed windows emulator geometry and hardware
const readAndroidDevice = (device, profile, name, evidenceDirectory) => {
  requireValue(
    device?.captureHost === "windows" &&
      /^emulator-\d+$/.test(device.serial ?? "") &&
      /^[\w.-]+$/.test(device.avd ?? "") &&
      typeof device.build === "string" &&
      device.build.trim(),
    `${name}: missing Windows AVD, serial or installed build evidence`
  );
  const physicalSize = /^Physical size: (\d+)x(\d+)\s*$/m.exec(device.wmSize);
  const physicalDensity = /^Physical density: (\d+)\s*$/m.exec(
    device.wmDensity
  );
  const overrideSize = /^Override size: (\d+)x(\d+)\s*$/m.exec(device.wmSize);
  const overrideDensity = /^Override density: (\d+)\s*$/m.exec(
    device.wmDensity
  );
  const [width, height] =
    (overrideSize ?? physicalSize)?.slice(1).map(Number) ?? [];
  const density = Number((overrideDensity ?? physicalDensity)?.[1]);
  requireValue(
    physicalSize &&
      physicalDensity &&
      density > 0 &&
      Math.min(width, height) === profile.width &&
      Math.max(width, height) === profile.height,
    `${name}: Android native size or density does not match the recipe`
  );
  const tablet = name.startsWith("android-tablet");
  const nominalWidth = (profile.width * 160) / density;
  const observedWidth = /(?:^|-)sw(\d+)dp(?=-|\s|$)/m.exec(
    device.configuration
  );
  const observedDevice = {
    avd: device.avd,
    serial: device.serial,
    build: device.build
  };
  // check the phone layout even when the source run recorded only wm output
  if (!tablet) {
    const smallestWidth = observedWidth
      ? Number(observedWidth[1])
      : nominalWidth;
    requireValue(
      smallestWidth < 600,
      `${name}: expected a phone configuration`
    );
    return observedDevice;
  }
  requireValue(
    observedWidth &&
      Number(observedWidth[1]) >= 600 &&
      Number(observedWidth[1]) <= Math.ceil(nominalWidth) &&
      /(?:^|-)port(?=-|\s|$)/m.test(device.configuration),
    `${name}: expected a portrait tablet configuration with at least 600 dp`
  );
  requireValue(
    typeof device.hardwareFile === "string" && device.hardwareFile.length > 0,
    `${name}: missing tablet AVD hardware configuration`
  );
  const config = fs.readFileSync(
    path.resolve(evidenceDirectory, device.hardwareFile),
    "utf8"
  );
  const hardware = Object.fromEntries(
    [
      ...config.matchAll(
        /^hw\.(device\.name|lcd\.(?:width|height|density))=([^\r\n]+)$/gm
      )
    ].map(([, key, value]) => [key, value.trim()])
  );
  requireValue(
    hardware["device.name"] &&
      Number(hardware["lcd.width"]) === Number(physicalSize[1]) &&
      Number(hardware["lcd.height"]) === Number(physicalSize[2]) &&
      Number(hardware["lcd.density"]) === Number(physicalDensity[1]),
    `${name}: tablet AVD hardware does not match the native display evidence`
  );
  const nativeSize = physicalSize.slice(1).map(Number);
  return {
    ...observedDevice,
    hardwareIdentity: [
      hardware["device.name"].toLowerCase(),
      Math.min(...nativeSize),
      Math.max(...nativeSize),
      Number(physicalDensity[1])
    ].join("/")
  };
};

// verify coverage and file integrity independently of visual review
const verify = async (page, options) => {
  requireValue(options.output?.trim(), "verify requires --output");
  const names = options.profile ?? defaults;
  requireValue(
    new Set(names).size === names.length,
    "Duplicate verify profile"
  );
  const evidencePath = path.resolve(
    options.provenance ?? path.join(options.output, "provenance.json")
  );
  const evidence =
    options.provenance || fs.existsSync(evidencePath)
      ? JSON.parse(fs.readFileSync(evidencePath, "utf8"))
      : {};
  const evidenceDirectory = path.dirname(evidencePath);
  const rawHashes = new Set();
  const jpegHashes = new Set();
  const avds = new Set();
  const tabletHardware = new Set();
  let androidBuild;
  // check every requested device slot
  for (const name of names) {
    const profile = getProfile(name);
    const directory = profileDirectory(options.output, name, options.locale);
    const builds = new Set();
    const devices = new Set();
    let androidDevice;
    // compare the avd and hardware rather than transient emulator serials
    if (profile.platform === "android") {
      androidDevice = readAndroidDevice(
        evidence.android?.[name],
        profile,
        name,
        evidenceDirectory
      );
      requireValue(!avds.has(androidDevice.avd), `${name}: reused Android AVD`);
      avds.add(androidDevice.avd);
      // enforce separate tablet hardware for each selected size
      if (androidDevice.hardwareIdentity) {
        requireValue(
          !tabletHardware.has(androidDevice.hardwareIdentity),
          `${name}: reused Android tablet hardware`
        );
        tabletHardware.add(androidDevice.hardwareIdentity);
      }
      androidBuild ??= androidDevice.build;
      requireValue(
        androidDevice.build === androidBuild,
        `${name}: mixed Android builds across profiles`
      );
    }
    // require all scenes in recipe order
    for (const shot of recipe.shots) {
      const prefix = path.join(directory, shot.id);
      const receipt = JSON.parse(fs.readFileSync(`${prefix}.json`, "utf8"));
      const raw = fs.readFileSync(
        path.join(directory, "raw", `${shot.id}.png`)
      );
      const jpeg = fs.readFileSync(`${prefix}.jpg`);
      requireValue(
        receipt.schema === 1 &&
          receipt.locale === options.locale &&
          receipt.profile === name &&
          receipt.shot === shot.id,
        `${prefix}: receipt identity mismatch`
      );
      requireValue(
        receipt.build?.trim() && receipt.device?.trim(),
        `${prefix}: missing provenance`
      );
      // bind the Android receipt to the observed build and emulator
      if (androidDevice) {
        const deviceParts = receipt.device.split(/\s+/);
        requireValue(
          receipt.build === androidDevice.build &&
            deviceParts.includes(androidDevice.serial) &&
            (receipt.device === androidDevice.serial ||
              deviceParts.includes(androidDevice.avd)),
          `${prefix}: Android receipt does not match the native device or build`
        );
      }
      requireValue(
        sha256(raw) === receipt.rawSha256 &&
          sha256(jpeg) === receipt.jpegSha256,
        `${prefix}: checksum mismatch`
      );
      requireValue(isPng(raw), `${prefix}: expected original PNG`);
      requireValue(
        jpeg[0] === 255 && jpeg[1] === 216,
        `${prefix}: expected opaque JPEG`
      );
      requireValue(jpeg.length <= 8_000_000, `${prefix}: JPEG exceeds 8 MB`);
      requireValue(
        !rawHashes.has(receipt.rawSha256) &&
          !jpegHashes.has(receipt.jpegSha256),
        `${prefix}: duplicate native capture or JPEG`
      );
      // use the original capture evidence for imports and the direct receipt otherwise
      if (receipt.source === "import") {
        verifyImport(
          evidence.imports?.[name]?.[shot.id],
          receipt,
          profile.platform,
          evidenceDirectory,
          prefix
        );
      } else {
        requireValue(
          receipt.source === (androidDevice ? "adb" : "simctl") &&
            isCaptureTime(receipt.capturedAt),
          `${prefix}: missing direct native capture provenance`
        );
      }
      const image = await inspectImage(page, raw, jpeg);
      checkDimensions(image, profile, `${prefix} raw`);
      checkDimensions(image.jpegSize, profile, `${prefix} JPEG`);
      // accept normal jpeg loss while rejecting a different native frame
      requireValue(
        image.meanError <= 3 && image.outlierFraction <= 0.005,
        `${prefix}: JPEG differs from its PNG (mean ${image.meanError.toFixed(2)}, outliers ${(image.outlierFraction * 100).toFixed(2)}%)`
      );
      rawHashes.add(receipt.rawSha256);
      jpegHashes.add(receipt.jpegSha256);
      builds.add(receipt.build);
      devices.add(receipt.device);
    }
    requireValue(
      builds.size === 1 && devices.size === 1,
      `${name}: mixed builds or devices`
    );
    console.log(
      `Verified ${name}: ${recipe.shots.length} scenes, ${[...builds][0]}`
    );
  }
  console.log(
    "File and native evidence checks passed. Visual review and operator attestation are still required."
  );
};

// expose a small cli backed by the repository's existing browser dependency
const main = async () => {
  const { values, positionals } = parseArgs({
    allowPositionals: true,
    options: {
      profile: { type: "string", multiple: true },
      device: { type: "string" },
      shot: { type: "string" },
      build: { type: "string" },
      output: { type: "string" },
      input: { type: "string" },
      recipe: { type: "string" },
      provenance: { type: "string" },
      locale: { type: "string", default: "en-US" },
      help: { type: "boolean" }
    }
  });
  // keep discovery independent of browser and native tooling
  if (values.help || positionals.length === 0) {
    console.log(help);
    return;
  }
  requireValue(positionals.length === 1, help);
  const [command] = positionals;
  requireValue(/^[a-zA-Z0-9-]+$/.test(values.locale), "Invalid --locale");
  values.locale = Intl.getCanonicalLocales(values.locale)[0];
  // permit campaign-specific scenes without changing the shared default recipe
  if (values.recipe)
    recipe = JSON.parse(fs.readFileSync(values.recipe, "utf8"));
  // keep custom recipe identifiers inside their output directory
  for (const [name, profile] of Object.entries(recipe.profiles)) {
    requireValue(/^[a-z0-9-]+$/.test(name), `Invalid profile name: ${name}`);
    requireValue(
      ["apple", "google"].includes(profile.store),
      `Invalid store: ${name}`
    );
    requireValue(
      ["ios", "android"].includes(profile.platform),
      `Invalid platform: ${name}`
    );
    requireValue(
      Number.isInteger(profile.width) &&
        profile.width > 0 &&
        Number.isInteger(profile.height) &&
        profile.height > 0,
      `Invalid dimensions: ${name}`
    );
  }
  // reject duplicate or unsafe scene names before writing files
  for (const shot of recipe.shots) {
    requireValue(
      /^\d{2}-[a-z0-9-]+$/.test(shot.id),
      `Invalid shot ID: ${shot.id}`
    );
  }
  requireValue(
    recipe.shots.length >= 1 &&
      recipe.shots.length <= 10 &&
      new Set(recipe.shots.map((shot) => shot.id)).size === recipe.shots.length,
    "Recipe requires 1–10 unique scenes"
  );
  // expose the same recipe used by capture and verification
  if (command === "list") {
    console.log(JSON.stringify(recipe, null, 2));
    return;
  }
  requireValue(command === "capture" || command === "verify", help);
  const { chromium } = await import("@playwright/test");
  const browser = await chromium.launch();
  try {
    const page = await browser.newPage();
    // share a decoder while checking a complete run
    if (command === "capture") await capture(page, values);
    else await verify(page, values);
  } finally {
    await browser.close();
  }
};

// surface a concise failure with a nonzero status
main().catch((error) => {
  console.error(error.message);
  process.exitCode = 1;
});
