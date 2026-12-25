// @vitest-environment jsdom

import type { BrowserMultiFormatReader } from "@zxing/browser";
import {
  BarcodeFormat,
  BinaryBitmap,
  Code128Reader,
  DecodeHintType,
  HybridBinarizer,
  RGBLuminanceSource,
} from "@zxing/library";
import JsBarcode from "jsbarcode";
import type jsQR from "jsqr";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  scanTicketImage,
  ticketImageRegions,
} from "../../client/views/Tickets/imageScan";

const FIRST = "1110002223334445556667";
const SECOND = "1110002223334445556668";
const QR = "https://example.test/synthetic-reservation";
const decodeQr = vi.fn<typeof jsQR>(() => null);
const close = vi.fn();
const decodeFromCanvas = vi.fn();
const reader = {
  hints: new Map(),
  decodeFromCanvas,
} as unknown as BrowserMultiFormatReader;
const scanner = { BarcodeFormat, DecodeHintType, decodeQr };
const file = new File(["synthetic pixels"], "tickets.png", {
  type: "image/png",
});

// report only synthetic decoder output without needing browser canvas implementations
const result = (code: string) => ({
  getText: () => code,
  getBarcodeFormat: () => BarcodeFormat.CODE_128,
});

// model a qr footprint whose pixels can be removed without changing its neighbor
const qr = (
  data: string,
  left: number
): NonNullable<ReturnType<typeof jsQR>> => ({
  data,
  binaryData: [],
  chunks: [],
  version: 1,
  location: {
    topLeftCorner: { x: left, y: 10 },
    topRightCorner: { x: left + 4, y: 10 },
    bottomLeftCorner: { x: left, y: 14 },
    bottomRightCorner: { x: left + 4, y: 14 },
    topLeftFinderPattern: { x: left, y: 10 },
    topRightFinderPattern: { x: left + 4, y: 10 },
    bottomLeftFinderPattern: { x: left, y: 14 },
  },
});

// give every decoder test an isolated image and a bounded scratch pixel buffer
beforeEach(() => {
  decodeQr.mockReset().mockReturnValue(null);
  decodeFromCanvas.mockReset().mockImplementation(() => {
    throw new Error("no code in this crop");
  });
  close.mockReset();
  reader.hints.clear();
  vi.stubGlobal("BarcodeDetector", undefined);
  vi.stubGlobal("createImageBitmap", vi.fn().mockResolvedValue({ close }));
  const OriginalURL = URL;
  vi.stubGlobal(
    "URL",
    class extends OriginalURL {
      // expose no image bytes through the fixture url
      static createObjectURL = vi.fn(() => "blob:synthetic-ticket-image");
      static revokeObjectURL = vi.fn();
    }
  );
  vi.stubGlobal(
    "Image",
    class {
      naturalWidth = 1200;
      naturalHeight = 1600;
      onload?: () => void;
      onerror?: () => void;
      // deliver the synthetic image asynchronously like a browser decode
      set src(value: string) {
        if (value) queueMicrotask(() => this.onload?.());
      }
    }
  );
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockImplementation(
    () =>
      ({
        drawImage: vi.fn(),
        putImageData: vi.fn(),
        imageSmoothingEnabled: false,
        getImageData: () => ({
          width: 64,
          height: 32,
          data: new Uint8ClampedArray(64 * 32 * 4),
        }),
      }) as unknown as CanvasRenderingContext2D
  );
});

interface PrintedBarcode {
  code: string;
  x: number;
  y: number;
  module: number;
  height: number;
}

// exercise real code128 decoding without depending on jsdom canvas support
const printBarcodes = (
  imageWidth: number,
  imageHeight: number,
  barcodes: PrintedBarcode[]
): void => {
  const patterns = barcodes.map((barcode) => {
    const target: { encodings?: Array<{ data: string }> } = {};
    JsBarcode(target, barcode.code, { format: "CODE128", displayValue: false });
    return { ...barcode, bars: target.encodings?.[0]?.data ?? "" };
  });
  vi.stubGlobal(
    "Image",
    class {
      naturalWidth = imageWidth;
      naturalHeight = imageHeight;
      onload?: () => void;
      // finish opening the fixture after both load handlers are installed
      set src(value: string) {
        // ignore disposal of the fixture
        if (value) {
          queueMicrotask(() => this.onload?.());
        }
      }
    }
  );
  const buffers = new WeakMap<HTMLCanvasElement, ImageData>();
  // implement native-scale scratch copies and let zxing decode the resulting pixels
  vi.mocked(HTMLCanvasElement.prototype.getContext).mockImplementation(
    function (this: HTMLCanvasElement) {
      const canvas = this;
      let raster: ImageData;
      return {
        // rasterize only native-scale crops containing a full barcode
        drawImage(
          _image: HTMLImageElement,
          x: number,
          y: number,
          width: number,
          height: number,
          _dx: number,
          _dy: number,
          outputWidth: number,
          outputHeight: number
        ) {
          const native = width === outputWidth && height === outputHeight;
          const visible = patterns.filter(
            (barcode) =>
              native &&
              barcode.x >= x &&
              barcode.y >= y &&
              barcode.x + barcode.bars.length * barcode.module <= x + width &&
              barcode.y + barcode.height <= y + height
          );
          // leave irrelevant canvases blank while exercising full-size decoding on the target crops
          const w = visible.length ? width : 32;
          const h = visible.length ? height : 32;
          const data = new Uint8ClampedArray(w * h * 4).fill(255);
          // preserve every adjacent bar and white quiet zone at native resolution
          for (const barcode of visible) {
            // paint the same pattern on each row of the symbol
            for (let line = 0; line < barcode.height; line += 1) {
              // draw exact-width black modules on the scratch image
              for (let column = 0; column < barcode.bars.length; column += 1) {
                // leave spaces and alpha channels intact
                if (barcode.bars[column] === "1") {
                  const offset =
                    ((barcode.y - y + line) * w +
                      barcode.x -
                      x +
                      column * barcode.module) *
                    4;
                  // preserve opaque alpha while painting the module black
                  for (
                    let pixel = offset;
                    pixel < offset + barcode.module * 4;
                    pixel += 4
                  ) {
                    data.fill(0, pixel, pixel + 3);
                  }
                }
              }
            }
          }
          raster = { width: w, height: h, data, colorSpace: "srgb" };
          buffers.set(canvas, raster);
        },
        // mirror canvas pixel copies so masks only take effect when written back
        getImageData: () => ({ ...raster, data: raster.data.slice() }),
        putImageData: (image: ImageData) => buffers.set(canvas, image),
      } as unknown as CanvasRenderingContext2D;
    }
  );
  decodeFromCanvas.mockImplementation((canvas: HTMLCanvasElement) => {
    const source = buffers.get(canvas);
    // require a drawn image before accessing its synthetic luminance
    if (!source) {
      throw new Error("missing scratch image");
    }
    const luminance = new Uint8ClampedArray(source.width * source.height);
    // zxing consumes the grayscale view of our black and white synthetic pixels
    for (let index = 0; index < luminance.length; index += 1) {
      luminance[index] = source.data[index * 4];
    }
    return new Code128Reader().decode(
      new BinaryBitmap(
        new HybridBinarizer(
          new RGBLuminanceSource(luminance, source.width, source.height)
        )
      ),
      reader.hints
    );
  });
};

// restore web APIs and clocks before another wallet test uses them
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("multiple ticket image decoding", () => {
  // native barcode detector returns an array which must not be truncated to its first hit
  it("retains every native result with its format and closes the bitmap", async () => {
    vi.stubGlobal(
      "BarcodeDetector",
      class {
        // include a repeated crop hit to verify identity-based deduplication
        async detect() {
          return [
            { rawValue: FIRST, format: "code_128" },
            { rawValue: QR, format: "qr_code" },
            { rawValue: FIRST, format: "code_128" },
          ];
        }
      }
    );
    expect(await scanTicketImage(scanner, reader, file)).toEqual({
      codes: [
        { code: FIRST, codeFormat: "barcode" },
        { code: QR, codeFormat: "qr" },
      ],
      partial: false,
    });
    expect(close).toHaveBeenCalledOnce();
    expect(decodeFromCanvas).toHaveBeenCalled();
  });

  // duplicate native reports must not be mistaken for a truncated image scan
  it("does not report duplicates as a scan limit", async () => {
    vi.stubGlobal(
      "BarcodeDetector",
      class {
        // model many repeated detections of one ticket
        async detect() {
          return Array.from({ length: 60 }, () => ({
            rawValue: FIRST,
            format: "code_128",
          }));
        }
      }
    );
    expect(await scanTicketImage(scanner, reader, file)).toEqual({
      codes: [{ code: FIRST, codeFormat: "barcode" }],
      partial: false,
    });
  });

  // resource bounds remain explicit rather than silently discarding extra tickets
  it("limits large native result sets and reports partial recovery", async () => {
    vi.stubGlobal(
      "BarcodeDetector",
      class {
        // generate only synthetic identifiers for the bounded result contract
        async detect() {
          return Array.from({ length: 51 }, (_, index) => ({
            rawValue: `synthetic-${index}`,
            format: "qr_code",
          }));
        }
      }
    );
    const result = await scanTicketImage(scanner, reader, file);
    expect(result.codes).toHaveLength(50);
    expect(result.partial).toBe(true);
  });

  // overlapping image passes must continue after a hit and merge repeated values
  it("finds separate barcode tickets with the javascript fallback", async () => {
    decodeFromCanvas
      .mockReturnValueOnce(result(FIRST))
      .mockReturnValueOnce(result(SECOND))
      .mockReturnValueOnce(result(FIRST));
    expect((await scanTicketImage(scanner, reader, file)).codes).toEqual([
      { code: FIRST, codeFormat: "barcode" },
      { code: SECOND, codeFormat: "barcode" },
    ]);
    expect(decodeFromCanvas.mock.calls.length).toBeGreaterThan(3);
    expect(URL.revokeObjectURL).toHaveBeenCalledOnce();
  });

  // add a harder locally decoded code even when the native detector finds an easier neighbor
  it("supplements an incomplete native detection", async () => {
    vi.stubGlobal(
      "BarcodeDetector",
      class {
        // report only one of two valid detected codes
        async detect() {
          return [{ rawValue: FIRST, format: "code_128" }];
        }
      }
    );
    decodeFromCanvas.mockReturnValueOnce(result(SECOND));
    expect((await scanTicketImage(scanner, reader, file)).codes).toEqual([
      { code: FIRST, codeFormat: "barcode" },
      { code: SECOND, codeFormat: "barcode" },
    ]);
  });

  // dense stacked codes cannot rely on fixed crop centers to give every symbol a scanline
  it("reads three closely stacked real code128s and leaves a neighboring symbol intact", async () => {
    const codes = [
      "111000222333444555666700",
      "111000222333444555666800",
      "111000222333444555666900",
      "4444444444444444444444",
    ];
    printBarcodes(1200, 1600, [
      { code: codes[0], x: 235, y: 140, module: 5, height: 22 },
      { code: codes[1], x: 235, y: 175, module: 5, height: 22 },
      { code: codes[2], x: 235, y: 210, module: 5, height: 22 },
      { code: codes[3], x: 20, y: 210, module: 1, height: 22 },
    ]);
    const scanned = await scanTicketImage(scanner, reader, file);
    expect(scanned.codes.map(({ code }) => code).sort()).toEqual(codes.sort());
    expect(scanned.partial).toBe(false);
  });

  // shrink-to-fit must not erase one-pixel barcode modules in large screenshots
  it("recovers a real one-pixel-module code from a native-scale tile", async () => {
    printBarcodes(5400, 4200, [
      { code: FIRST, x: 125, y: 650, module: 1, height: 95 },
    ]);
    const scanned = await scanTicketImage(scanner, reader, file);
    expect(scanned.codes).toEqual([{ code: FIRST, codeFormat: "barcode" }]);
  });

  // masking a recovered qr code allows a second qr and a barcode to coexist
  it("collects multiple qr codes and a barcode in a single image", async () => {
    decodeQr.mockReturnValueOnce(qr(QR, 2)).mockImplementationOnce((pixels) => {
      expect(pixels[(12 * 64 + 4) * 4]).toBe(255);
      expect(pixels[(12 * 64 + 45) * 4]).toBe(0);
      return qr(SECOND, 44);
    });
    decodeFromCanvas.mockReturnValueOnce(result(FIRST));
    const scanned = await scanTicketImage(scanner, reader, file);
    expect(scanned.codes).toEqual([
      { code: QR, codeFormat: "qr" },
      { code: SECOND, codeFormat: "qr" },
      { code: FIRST, codeFormat: "barcode" },
    ]);
  });

  // an unsupported native detector must not disable the local javascript path
  it("falls back when native detection fails and still releases its bitmap", async () => {
    vi.stubGlobal(
      "BarcodeDetector",
      class {
        // simulate a browser that advertises an unavailable native backend
        async detect() {
          throw new Error("unsupported native detector");
        }
      }
    );
    decodeFromCanvas.mockReturnValueOnce(result(FIRST));
    expect((await scanTicketImage(scanner, reader, file)).codes).toHaveLength(
      1
    );
    expect(close).toHaveBeenCalledOnce();
  });

  // an all-white or unreadable image must not invent or persist a code
  it("returns no tickets for ordinary decode misses", async () => {
    expect(await scanTicketImage(scanner, reader, file)).toEqual({
      codes: [],
      partial: false,
    });
  });

  // exhaustive crops must not lock up a ticket wallet indefinitely
  it("reports a bounded partial scan when its time budget is exhausted", async () => {
    vi.spyOn(Date, "now").mockReturnValueOnce(0).mockReturnValue(13000);
    expect(await scanTicketImage(scanner, reader, file)).toEqual({
      codes: [],
      partial: true,
    });
    expect(decodeFromCanvas).not.toHaveBeenCalled();
  });

  // avoid opening large user images before rejecting their file budget
  it("rejects oversized uploads before native decoding", async () => {
    const large = new File(["synthetic pixels"], "large.png");
    Object.defineProperty(large, "size", { value: 20 * 1024 * 1024 + 1 });
    await expect(scanTicketImage(scanner, reader, large)).rejects.toThrow(
      "under 20 MB"
    );
    expect(createImageBitmap).not.toHaveBeenCalled();
  });

  // cover the complete image rather than assuming every ticket lies in the center
  it("keeps edge coverage and bounds crop dimensions and count", () => {
    for (const [width, height] of [
      [600, 6000],
      [6000, 600],
    ]) {
      const { regions } = ticketImageRegions(width, height);
      expect(regions.length).toBeLessThanOrEqual(72);
      expect(regions.some((region) => region.x === 0 && region.y === 0)).toBe(
        true
      );
      expect(
        regions.some(
          (region) =>
            region.x + region.width === width &&
            region.y + region.height === height
        )
      ).toBe(true);
      expect(
        regions.every(
          (region) =>
            region.x >= 0 &&
            region.y >= 0 &&
            region.x + region.width <= width &&
            region.y + region.height <= height
        )
      ).toBe(true);
    }
  });
});
