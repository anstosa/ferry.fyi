import type { BrowserMultiFormatReader } from "@zxing/browser";
import type { BarcodeFormat, DecodeHintType } from "@zxing/library";
import type jsQR from "jsqr";
import type { TicketCodeFormat } from "shared/contracts/tickets";

export interface ImageTicketCode {
  code: string;
  codeFormat: TicketCodeFormat;
}

export interface ImageTicketScan {
  codes: ImageTicketCode[];
  partial: boolean;
}

interface Scanner {
  BarcodeFormat: { QR_CODE: BarcodeFormat };
  DecodeHintType: { TRY_HARDER: DecodeHintType };
  decodeQr: typeof jsQR;
}

export interface TicketImageRegion {
  x: number;
  y: number;
  width: number;
  height: number;
}

type Reader = Pick<BrowserMultiFormatReader, "decodeFromCanvas" | "hints">;
type Detector = new (options: { formats: string[] }) => {
  detect: (
    bitmap: ImageBitmap
  ) => Promise<Array<{ rawValue?: string; format?: string }>>;
};
const MAX_CODES = 50;
const MAX_REGIONS = 72;
const MAX_CANVAS = 1600;
const MAX_SCAN_MS = 12000;
const MAX_PIXELS = 64_000_000;
const TILE_STRIDE = 1200;
const MAX_IMAGE_BYTES = 20 * 1024 * 1024;

// preserve code identity while rejecting values the wallet cannot store
const validCode = (value: string): string | undefined => {
  const code = value.trim();
  // never carry control characters or unbounded decoded data into saved tickets
  if (
    !code ||
    code.length > 2048 ||
    [...code].some(
      (character) =>
        character.charCodeAt(0) < 32 || character.charCodeAt(0) === 127
    )
  ) {
    return undefined;
  }
  return code;
};

// cover edges as well as the center without eagerly allocating crop canvases
export const ticketImageRegions = (
  width: number,
  height: number
): { regions: TicketImageRegion[]; partial: boolean } => {
  const regions: TicketImageRegion[] = [{ x: 0, y: 0, width, height }];
  const tileWidth = Math.min(width, MAX_CANVAS);
  const tileHeight = Math.min(height, MAX_CANVAS);
  const columns = Math.ceil((width - tileWidth) / TILE_STRIDE) + 1;
  const rows = Math.ceil((height - tileHeight) / TILE_STRIDE) + 1;
  const tileCount = columns * rows;
  // preserve narrow modules at native resolution before scanning downscaled crops
  for (
    let index = 0;
    tileCount > 1 && index < Math.min(tileCount, MAX_REGIONS - 1);
    index += 1
  ) {
    const tile = Math.round(
      (index * (tileCount - 1)) / (Math.min(tileCount, MAX_REGIONS - 1) - 1)
    );
    const column = tile % columns;
    const row = Math.floor(tile / columns);
    regions.push({
      x: Math.round((column * (width - tileWidth)) / Math.max(1, columns - 1)),
      y: Math.round((row * (height - tileHeight)) / Math.max(1, rows - 1)),
      width: tileWidth,
      height: tileHeight,
    });
  }
  // overlapping horizontal and vertical bands isolate both stacked and side-by-side tickets
  for (const horizontal of [true, false]) {
    const length = horizontal ? height : width;
    const cross = horizontal ? width : height;
    const count = Math.min(18, Math.max(2, Math.ceil(length / (cross * 0.5))));
    const size = Math.min(length, (length / count) * 1.4);
    // distribute bands across the complete image including both outer edges
    for (let index = 0; index < count; index += 1) {
      const offset = ((length - size) * index) / (count - 1);
      regions.push(
        horizontal
          ? { x: 0, y: offset, width, height: size }
          : { x: offset, y: 0, width: size, height }
      );
    }
  }
  // overlapping grids recover codes that are small relative to a full screenshot
  for (const divisions of [2, 3]) {
    const cropWidth = width * (divisions === 2 ? 0.7 : 0.5);
    const cropHeight = height * (divisions === 2 ? 0.7 : 0.5);
    // scan each row without favoring the center of the image
    for (let row = 0; row < divisions; row += 1) {
      // scan each column at the same scale as its neighboring region
      for (let column = 0; column < divisions; column += 1) {
        regions.push({
          x: ((width - cropWidth) * column) / (divisions - 1),
          y: ((height - cropHeight) * row) / (divisions - 1),
          width: cropWidth,
          height: cropHeight,
        });
      }
    }
  }
  // retain close central passes for photographs with one small printed ticket
  for (const scale of [0.24, 0.42, 0.74]) {
    const size = Math.min(width, height) * scale;
    // use full-height coverage instead of restricting every pass to the ticket center
    for (const y of [0.2, 0.5, 0.8]) {
      regions.push({
        x: (width - size) / 2,
        y: Math.min(height - size, Math.max(0, height * y - size / 2)),
        width: size,
        height: size,
      });
    }
  }
  const seen = new Set<string>();
  const unique = regions
    // align source pixels to avoid fractional sampling on native-scale crops
    .map((region) => ({
      x: Math.round(region.x),
      y: Math.round(region.y),
      width: Math.round(region.x + region.width) - Math.round(region.x),
      height: Math.round(region.y + region.height) - Math.round(region.y),
    }))
    .filter((region) => {
      const key = [region.x, region.y, region.width, region.height]
        .map(Math.round)
        .join(":");
      // avoid decoding the same rounded crop twice
      if (!region.width || !region.height || seen.has(key)) {
        return false;
      }
      seen.add(key);
      return true;
    });
  return {
    regions: unique.slice(0, MAX_REGIONS),
    partial: unique.length > MAX_REGIONS || tileCount >= MAX_REGIONS,
  };
};

// keep every browser-native result instead of silently selecting the first barcode
const nativeCodes = async (file: File): Promise<ImageTicketCode[]> => {
  const Constructor = (window as Window & { BarcodeDetector?: Detector })
    .BarcodeDetector;
  // safari and older webviews use the same local javascript fallback
  if (!Constructor || typeof createImageBitmap !== "function") {
    return [];
  }
  let bitmap: ImageBitmap | undefined;
  try {
    bitmap = await createImageBitmap(file);
    // avoid scanning a decoded image that exceeds local pixel bounds
    if (bitmap.width * bitmap.height > MAX_PIXELS) {
      return [];
    }
    const results = await new Constructor({
      formats: ["code_128", "qr_code"],
    }).detect(bitmap);
    return results.flatMap((result) => {
      const code = validCode(result.rawValue ?? "");
      return code
        ? [
            {
              code,
              codeFormat:
                result.format === "qr_code"
                  ? ("qr" as const)
                  : ("barcode" as const),
            },
          ]
        : [];
    });
  } catch {
    return [];
  } finally {
    bitmap?.close();
  }
};

// load only the selected local image and release its object url in either outcome
const loadImage = (file: File): Promise<HTMLImageElement> =>
  new Promise((resolve, reject) => {
    const url = URL.createObjectURL(file);
    const image = new Image();
    // retain decoded pixels without retaining a readable object url
    image.onload = () => {
      URL.revokeObjectURL(url);
      resolve(image);
    };
    // keep file names and image contents out of diagnostics
    image.onerror = () => {
      URL.revokeObjectURL(url);
      reject(new Error("Unable to read the ticket image"));
    };
    image.src = url;
  });

interface PixelPoint {
  x: number;
  y: number;
}

// clear only the recovered footprint so neighboring pixels are still available
const mask = (
  pixels: ImageData,
  left: number,
  top: number,
  right: number,
  bottom: number
): boolean => {
  // degenerate result coordinates must end the current rescan
  if (!(left < right && top < bottom)) {
    return false;
  }
  // whiten one contiguous rgba span for every affected row
  for (let y = top; y < bottom; y += 1) {
    pixels.data.fill(
      255,
      (y * pixels.width + left) * 4,
      (y * pixels.width + right) * 4
    );
  }
  return true;
};

// mask qr corners and a small quiet margin before searching for another code
const maskCorners = (pixels: ImageData, points: PixelPoint[]): boolean => {
  // a missing or degenerate point set is not a safe footprint to erase
  if (
    points.length < 3 ||
    points.some(({ x, y }) => !Number.isFinite(x) || !Number.isFinite(y))
  ) {
    return false;
  }
  return mask(
    pixels,
    Math.max(0, Math.floor(Math.min(...points.map(({ x }) => x))) - 8),
    Math.max(0, Math.floor(Math.min(...points.map(({ y }) => y))) - 8),
    Math.min(
      pixels.width,
      Math.ceil(Math.max(...points.map(({ x }) => x))) + 8
    ),
    Math.min(
      pixels.height,
      Math.ceil(Math.max(...points.map(({ y }) => y))) + 8
    )
  );
};

// infer the linear symbol height by matching its bar pattern on adjacent scanlines
const maskBarcode = (pixels: ImageData, points: PixelPoint[]): boolean => {
  const [first, last] = points;
  // zxing reports the start and stop centers on a single scanline
  if (
    !first ||
    !last ||
    ![first.x, first.y, last.x, last.y].every(Number.isFinite)
  ) {
    return false;
  }
  const vertical = Math.abs(last.y - first.y) > Math.abs(last.x - first.x);
  const span = vertical ? pixels.height : pixels.width;
  const depth = vertical ? pixels.width : pixels.height;
  const from = Math.max(
    0,
    Math.floor(
      Math.min(vertical ? first.y : first.x, vertical ? last.y : last.x)
    )
  );
  const to = Math.min(
    span,
    Math.ceil(
      Math.max(vertical ? first.y : first.x, vertical ? last.y : last.x)
    ) + 1
  );
  const center = Math.round(vertical ? first.x : first.y);
  // refuse to erase pixels when the points do not identify a valid line
  if (to - from < 8 || center < 0 || center >= depth) {
    return false;
  }
  // compare a bounded sample of high-contrast bars and spaces on parallel lines
  const read = (across: number, line: number): number => {
    const offset =
      (vertical ? across * pixels.width + line : line * pixels.width + across) *
      4;
    return pixels.data[offset + 3] === 0
      ? 255
      : (pixels.data[offset] +
          2 * pixels.data[offset + 1] +
          pixels.data[offset + 2]) /
          4;
  };
  const stride = Math.max(1, Math.floor((to - from) / 128));
  const samples: Array<{ offset: number; value: number }> = [];
  let darkest = 255;
  let lightest = 0;
  // pick a local threshold so a photographed ticket need not have white stock
  for (let offset = from; offset < to; offset += stride) {
    const value = read(offset, center);
    samples.push({ offset, value });
    darkest = Math.min(darkest, value);
    lightest = Math.max(lightest, value);
  }
  const threshold = (darkest + lightest) / 2;
  const dark = samples.filter(({ value }) => value < threshold);
  const light = samples.filter(({ value }) => value >= threshold);
  // fail closed if the selected pixels do not contain a usable barcode pattern
  if (lightest - darkest < 12 || dark.length < 4 || light.length < 4) {
    return false;
  }

  // matching dark and light samples separately stops at blank space between stacked codes
  const matches = (line: number): boolean =>
    dark.filter(({ offset }) => read(offset, line) < threshold).length >=
      dark.length * 0.8 &&
    light.filter(({ offset }) => read(offset, line) >= threshold).length >=
      light.length * 0.8;

  let start = center;
  let end = center + 1;
  // include contiguous matching rows without touching adjacent symbols
  while (start > 0 && matches(start - 1)) {
    start -= 1;
  }
  // stop at the first row that is not part of this barcode
  while (end < depth && matches(end)) {
    end += 1;
  }

  let longestSpace = 0;
  let space = 0;
  // estimate the normal inter-bar spacing to find the quieter region outside the symbol
  for (let offset = from; offset < to; offset += 1) {
    space = read(offset, center) >= threshold ? space + 1 : 0;
    longestSpace = Math.max(longestSpace, space);
  }

  // zxing coordinates can bisect the start and stop patterns, so include their outer bars
  const edge = (offset: number, step: -1 | 1): number => {
    let exterior = offset;
    let blank = 0;
    // stop before a quiet area to avoid masking any side-by-side barcode
    for (let pixel = offset + step; pixel >= 0 && pixel < span; pixel += step) {
      // follow each outer bar until the quiet area is wider than an internal space
      if (read(pixel, center) < threshold) {
        exterior = pixel;
        blank = 0;
      } else if (++blank > longestSpace) {
        break;
      }
    }
    return exterior;
  };
  const left = edge(from, -1);
  const right = edge(to - 1, 1) + 1;
  return vertical
    ? mask(pixels, start, left, end, right)
    : mask(pixels, left, start, right, end);
};

// decode each bounded region without retaining image bytes or reporting expected misses
export const scanTicketImage = async (
  scanner: Scanner,
  reader: Reader,
  file: File
): Promise<ImageTicketScan> => {
  // reject files outside the local image decoder budget before opening a bitmap
  if (!file.size || file.size > MAX_IMAGE_BYTES) {
    throw new Error("Upload an image under 20 MB.");
  }
  const found = new Map<string, ImageTicketCode>();
  // preserve every distinct code regardless of how often overlapping crops find it
  const remember = (result: ImageTicketCode): void => {
    const code = validCode(result.code);
    // keep only supported bounded wallet values and avoid duplicate state changes
    if (code && found.size < MAX_CODES && !found.has(code)) {
      found.set(code, { ...result, code });
    }
  };
  const deadline = Date.now() + MAX_SCAN_MS;
  const detected = await nativeCodes(file);
  detected.forEach(remember);
  // native hits are useful seeds but do not prove that every ticket was detected
  if (found.size >= MAX_CODES) {
    return { codes: [...found.values()], partial: true };
  }
  const image = await loadImage(file).catch((error: unknown) => {
    // retain usable native hits if the independent canvas path cannot open this image
    if (found.size) {
      return undefined;
    }
    throw error;
  });
  // surface incomplete fallback coverage rather than discarding native results
  if (!image) {
    return { codes: [...found.values()], partial: true };
  }
  const width = image.naturalWidth || image.width;
  const height = image.naturalHeight || image.height;
  // avoid disproportionate decoded pixel allocations from pathological image dimensions
  if (!width || !height || width * height > MAX_PIXELS) {
    image.src = "";
    throw new Error(
      "This image is too large to scan. Crop it into smaller ticket images."
    );
  }
  const plan = ticketImageRegions(width, height);
  let { partial } = plan;
  reader.hints.set(scanner.DecodeHintType.TRY_HARDER, true);
  try {
    // allocate and release one crop at a time so large images do not multiply memory use
    for (const region of plan.regions) {
      // yield between regions and stop before blocking the page indefinitely
      if (Date.now() >= deadline || found.size >= MAX_CODES) {
        partial = true;
        break;
      }
      await new Promise<void>((resolve) => setTimeout(resolve, 0));
      const canvas = document.createElement("canvas");
      const largestSide = Math.max(region.width, region.height);
      const fit = MAX_CANVAS / largestSide;
      const scale = fit < 1 ? fit : Math.min(2, Math.floor(fit));
      canvas.width = Math.max(1, Math.round(region.width * scale));
      canvas.height = Math.max(1, Math.round(region.height * scale));
      try {
        const context = canvas.getContext("2d", { willReadFrequently: true });
        // fail clearly instead of silently losing image tickets on unsupported browsers
        if (!context) {
          throw new Error("Image scanning is unavailable in this browser.");
        }
        context.imageSmoothingEnabled = false;
        context.drawImage(
          image,
          region.x,
          region.y,
          region.width,
          region.height,
          0,
          0,
          canvas.width,
          canvas.height
        );
        const pixels = context.getImageData(0, 0, canvas.width, canvas.height);
        let changed = false;
        // jsqr returns one hit so mask each recovered footprint before looking again
        for (
          let attempt = 0;
          attempt < MAX_CODES && Date.now() < deadline;
          attempt += 1
        ) {
          const qr = scanner.decodeQr(
            pixels.data,
            pixels.width,
            pixels.height,
            { inversionAttempts: "attemptBoth" }
          );
          // no remaining qr code in this region is an ordinary decoder miss
          if (!qr?.data) {
            break;
          }
          remember({ code: qr.data, codeFormat: "qr" });
          const {
            topLeftCorner,
            topRightCorner,
            bottomLeftCorner,
            bottomRightCorner,
          } = qr.location;
          // stop rescanning when a decoder hit cannot be masked safely
          if (
            !maskCorners(pixels, [
              topLeftCorner,
              topRightCorner,
              bottomLeftCorner,
              bottomRightCorner,
            ])
          ) {
            break;
          }
          changed = true;
          // cap compact ticket expansion before attempting another pixel pass
          if (found.size >= MAX_CODES) {
            partial = true;
            break;
          }
        }
        // apply qr masks before scanning for linear symbols and other qr hits
        if (changed) {
          context.putImageData(pixels, 0, 0);
        }
        // a decoded barcode points to another bounded pass over the remaining crop
        for (
          let attempt = 0;
          attempt < MAX_CODES &&
          Date.now() < deadline &&
          found.size < MAX_CODES;
          attempt += 1
        ) {
          try {
            const result = reader.decodeFromCanvas(canvas);
            const qr =
              result.getBarcodeFormat() === scanner.BarcodeFormat.QR_CODE;
            remember({
              code: result.getText(),
              codeFormat: qr ? "qr" : "barcode",
            });
            const points =
              result
                .getResultPoints?.()
                ?.map((point) => ({ x: point.getX(), y: point.getY() })) ?? [];
            // if a decoder does not supply usable corners or a line keep its first hit only
            if (
              !(qr ? maskCorners(pixels, points) : maskBarcode(pixels, points))
            ) {
              break;
            }
            context.putImageData(pixels, 0, 0);
          } catch {
            // an ordinary miss ends only this crop
            break;
          }
        }
      } finally {
        canvas.width = 0;
        canvas.height = 0;
      }
    }
  } finally {
    image.src = "";
  }
  return {
    codes: [...found.values()],
    partial: partial || Date.now() >= deadline || found.size >= MAX_CODES,
  };
};
