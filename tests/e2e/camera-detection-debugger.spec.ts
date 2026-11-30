import fs from "node:fs";
import path from "node:path";

import { expect, type Page, type Route, test } from "@playwright/test";

import {
  CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY,
  CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY,
  CAMERA_DETECTION_DEBUGGER_TOKEN_KEY,
} from "../../client/lib/cameraDetectionDebugger";

const repositoryRoot = process.cwd();
const benchmarkDraftStorageKey =
  "ferry-fyi-dev-camera-detection-benchmark-draft";
const benchmarkRoot = path.join(repositoryRoot, "benchmarks/camera-detection");
const cameraConfig = fs.readFileSync(
  path.join(repositoryRoot, "shared/data/camera-detection-areas.json")
);
const cameraOverrides = fs.readFileSync(
  path.join(repositoryRoot, "shared/data/cameras.json")
);
const cameraDetectionAreas = JSON.parse(cameraConfig.toString("utf8")) as {
  cameras: Record<
    string,
    {
      allowedAreas: Array<{ id: string }>;
      frameSize: { height: number; width: number };
    }
  >;
};
const benchmarkManifest = JSON.parse(
  fs.readFileSync(path.join(benchmarkRoot, "manifest.json"), "utf8")
) as {
  frames: Array<{
    cameraId: string;
    file: string;
    frameId: string;
    role: "control" | "test";
  }>;
};

type SavedLabels = {
  frames?: Record<
    string,
    { areaStates?: Record<string, string>; cameraId?: string; notes?: string }
  >;
};

type CaptureRunRequest = {
  cameraIds?: string[];
  durationSeconds?: number;
  imageLimit?: number;
  intervalSeconds?: number;
};

type SaveControl = {
  authorizationDenialsRemaining?: number;
  authorizationFailuresRemaining?: number;
  delayMs?: number;
  failuresRemaining: number;
};

type DebuggerRecoveryContext = {
  createdAt: number;
  mode: "ai" | "benchmarks" | "capture" | "editor";
  nonce: string;
  pendingSave?: { body: string; path: string };
  returnPath: string;
  version: number;
  workspace: Record<string, unknown>;
};

type RecoveryBridgeObservation = {
  requestUrls: string[];
  storageKey: string;
};

type PolygonFixtureArea = {
  id: string;
  label: string;
  polygon: number[][];
  type: string;
};

type EditorCanvasMetrics = {
  arcs: Array<{ radius: number }>;
  fills: Array<{
    arcRadius: number | null;
    fillStyle: string;
  }>;
  labels: Array<{
    fillStyle: string;
    text: string;
  }>;
  labelMetrics: Array<{
    font: string;
    kind: "fill" | "stroke";
    lineWidth: number;
    text: string;
    width: number;
  }>;
  magnifierStrokes: Array<{
    lineWidth: number;
    strokeStyle: string;
  }>;
  numericText: Array<{
    font: string;
    kind: "fill" | "stroke";
    lineWidth: number;
    text: string;
    x: number;
    y: number;
  }>;
  revision: number;
  scale: number;
  strokes: Array<{
    arcRadius: number | null;
    lineWidth: number;
    strokeStyle: string;
  }>;
};

const polygonDraftStorageKey = "ferry-fyi-manual-camera-polygons-v2";
const debuggerRecoveryStorageKey = "ferry-fyi-dev-camera-detection-recovery";
const debuggerRecoveryEvidenceStorageKey =
  "ferry-fyi-dev-camera-detection-recovery-test-evidence";
const polygonFixtureCameraId = "9048";
const polygonFixtureImage = Buffer.from(`
  <svg xmlns="http://www.w3.org/2000/svg" width="400" height="245" viewBox="0 0 400 245">
    <rect width="400" height="245" fill="rgb(45,90,150)"/>
    <path d="M0 40H400M0 120H400M0 200H400" stroke="rgb(70,115,175)" stroke-width="2"/>
  </svg>
`);

// emulate the authenticated app recovery bridge
const installDebuggerRecoveryBridge = async (
  page: Page,
  mode: DebuggerRecoveryContext["mode"],
  token: string
): Promise<RecoveryBridgeObservation> => {
  const observation: RecoveryBridgeObservation = {
    requestUrls: [],
    storageKey: debuggerRecoveryEvidenceStorageKey,
  };
  const fallbackPath = `/dev/camera-detection/${mode}`;
  await page.route(
    `**/?authorizeCameraDetectionDebugger=${mode}`,
    async (route) => {
      observation.requestUrls.push(route.request().url());
      await route.fulfill({
        body: `<script>
          const rawContext = sessionStorage.getItem(${JSON.stringify(debuggerRecoveryStorageKey)});
          sessionStorage.setItem(${JSON.stringify(debuggerRecoveryEvidenceStorageKey)}, rawContext || "");
          let context = null;
          try { context = rawContext ? JSON.parse(rawContext) : null; } catch {}
          const validContext = context
            && context.version === 1
            && context.mode === ${JSON.stringify(mode)}
            && typeof context.nonce === "string"
            && typeof context.returnPath === "string"
            && Number.isFinite(context.createdAt)
            && context.createdAt <= Date.now()
            && Date.now() - context.createdAt <= 15 * 60 * 1000;
          sessionStorage.setItem(${JSON.stringify(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY)}, ${JSON.stringify(token)});
          sessionStorage.setItem(
            ${JSON.stringify(CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY)},
            validContext ? context.nonce : "true"
          );
          window.location.replace(validContext ? context.returnPath : ${JSON.stringify(fallbackPath)});
        </script>`,
        contentType: "text/html",
        status: 200,
      });
    }
  );
  return observation;
};

// read the recovery context captured by the bridge
const capturedRecoveryContext = (
  page: Page,
  observation: RecoveryBridgeObservation
): Promise<DebuggerRecoveryContext | null> =>
  page.evaluate((storageKey) => {
    const rawContext = sessionStorage.getItem(storageKey);
    return rawContext ? JSON.parse(rawContext) : null;
  }, observation.storageKey);

// build one deterministic polygon
const polygonFixtureArea = (
  id: string,
  polygon: number[][],
  type = "queue_lane"
): PolygonFixtureArea => ({
  id,
  label: id,
  polygon,
  type,
});

// replace one camera's saved polygons
const polygonFixtureConfig = (
  allowedAreas: PolygonFixtureArea[],
  excludedAreas: PolygonFixtureArea[]
): Buffer => {
  const config = JSON.parse(cameraConfig.toString("utf8")) as {
    cameras: Record<string, Record<string, unknown>>;
  };
  config.cameras[polygonFixtureCameraId] = {
    ...config.cameras[polygonFixtureCameraId],
    allowedAreas,
    excludedAreas,
    frameSize: { height: 245, width: 400 },
  };
  return Buffer.from(JSON.stringify(config));
};

// install one editor polygon fixture
const installPolygonEditorFixture = async (
  page: Page,
  allowedAreas: PolygonFixtureArea[],
  excludedAreas: PolygonFixtureArea[],
  loadImage = false
): Promise<void> => {
  await installDebuggerFixtures(page, [], []);
  await page.route(
    "**/api/debug/camera-detection/camera-detection-areas.json*",
    async (route) => {
      await route.fulfill({
        body: polygonFixtureConfig(allowedAreas, excludedAreas),
        contentType: "application/json",
        status: 200,
      });
    }
  );
  // same-origin image fixture branch
  if (loadImage) {
    await page.addInitScript(
      // replace only remote camera image sources
      ({ cameraPrefix, fixtureUrl }) => {
        const trackedWindow = window as typeof window & {
          __polygonFixtureImageAssignments?: number;
        };
        trackedWindow.__polygonFixtureImageAssignments = 0;
        const descriptor = Object.getOwnPropertyDescriptor(
          HTMLImageElement.prototype,
          "src"
        );
        // native descriptor guard
        if (!descriptor?.get || !descriptor.set) {
          return;
        }
        Object.defineProperty(HTMLImageElement.prototype, "src", {
          configurable: descriptor.configurable,
          enumerable: descriptor.enumerable,
          get: descriptor.get,
          set(value: string) {
            // track camera image assignments
            if (value.startsWith(cameraPrefix)) {
              trackedWindow.__polygonFixtureImageAssignments =
                (trackedWindow.__polygonFixtureImageAssignments ?? 0) + 1;
            }
            descriptor.set!.call(
              this,
              value.startsWith(cameraPrefix) ? fixtureUrl : value
            );
          },
        });
      },
      {
        cameraPrefix: "https://images.wsdot.wa.gov/",
        fixtureUrl: `data:image/svg+xml;base64,${polygonFixtureImage.toString("base64")}`,
      }
    );
    return;
  }
  await page.route("https://images.wsdot.wa.gov/**", (route) => route.abort());
};

// build deterministic URL-state annotations
const editorUrlFixtureConfig = (annotateEveryCamera = false): Buffer => {
  const config = JSON.parse(cameraConfig.toString("utf8")) as {
    cameras: Record<string, Record<string, unknown>>;
  };
  // isolate filter membership from repository annotations
  for (const [cameraId, camera] of Object.entries(config.cameras)) {
    const annotated =
      annotateEveryCamera || ["9048", "9047"].includes(cameraId);
    config.cameras[cameraId] = {
      ...camera,
      allowedAreas: annotated
        ? [
            polygonFixtureArea(`url-area-${cameraId}`, [
              [0.1, 0.1],
              [0.3, 0.1],
              [0.3, 0.3],
              [0.1, 0.3],
            ]),
          ]
        : [],
      excludedAreas: [],
      reviewed: cameraId === "9048" || cameraId === "9047",
    };
  }
  return Buffer.from(JSON.stringify(config));
};

// install editor URL-state fixtures
const installEditorUrlFixture = async (
  page: Page,
  annotateEveryCamera = false
): Promise<void> => {
  await installDebuggerFixtures(page, [], []);
  await page.addInitScript(() => {
    const trackedWindow = window as typeof window & {
      __editorCameraImageAssignments?: string[];
    };
    trackedWindow.__editorCameraImageAssignments = [];
    const descriptor = Object.getOwnPropertyDescriptor(
      HTMLImageElement.prototype,
      "src"
    );
    // native descriptor guard
    if (!descriptor?.get || !descriptor.set) {
      return;
    }
    Object.defineProperty(HTMLImageElement.prototype, "src", {
      configurable: descriptor.configurable,
      enumerable: descriptor.enumerable,
      get: descriptor.get,
      set(value: string) {
        // track only catalog image assignments
        if (value.startsWith("https://images.wsdot.wa.gov/")) {
          trackedWindow.__editorCameraImageAssignments?.push(value);
        }
        descriptor.set!.call(this, value);
      },
    });
  });
  await page.route(
    "**/api/debug/camera-detection/camera-detection-areas.json*",
    async (route) => {
      // expose premature URL restoration
      await new Promise((resolve) => setTimeout(resolve, 40));
      await route.fulfill({
        body: editorUrlFixtureConfig(annotateEveryCamera),
        contentType: "application/json",
        status: 200,
      });
    }
  );
  await page.route("https://images.wsdot.wa.gov/**", async (route) => {
    await route.fulfill({
      body: polygonFixtureImage,
      contentType: "image/svg+xml",
      status: 200,
    });
  });
};

// count catalog image assignments
const editorCameraImageAssignmentCount = (page: Page): Promise<number> =>
  page.evaluate(
    () =>
      (
        window as typeof window & {
          __editorCameraImageAssignments?: string[];
        }
      ).__editorCameraImageAssignments?.length ?? 0
  );

// map image pixels onto the rendered canvas
const editorCanvasClientPoint = (
  page: Page,
  imagePoint: [number, number]
): Promise<[number, number]> =>
  page.locator("#canvas").evaluate((canvas, [imageX, imageY]) => {
    const rect = canvas.getBoundingClientRect();
    return [
      rect.left + (imageX / 400) * rect.width,
      rect.top + (imageY / 245) * rect.height,
    ];
  }, imagePoint);

// read one saved polygon vertex
const savedPolygonVertex = (
  page: Page,
  collection: "allowedAreas" | "excludedAreas",
  areaIndex: number,
  vertexIndex = 0
): Promise<number[]> =>
  page.evaluate(
    ([storageKey, cameraId, areaCollection, polygonIndex, pointIndex]) => {
      const draft = JSON.parse(localStorage.getItem(storageKey) || "{}");
      return draft.annotations[cameraId][areaCollection][polygonIndex].polygon[
        pointIndex
      ];
    },
    [
      polygonDraftStorageKey,
      polygonFixtureCameraId,
      collection,
      areaIndex,
      vertexIndex,
    ] as const
  );

// wait for the synthetic editor image
const expectPolygonFixtureImage = async (page: Page): Promise<void> => {
  await expect
    .poll(
      // read one untouched source pixel
      () =>
        page.locator("#canvas").evaluate((canvas) => {
          const context = canvas.getContext("2d");
          return context ? [...context.getImageData(2, 2, 1, 1).data] : [];
        })
    )
    .toEqual([45, 90, 150, 255]);
};

// track one main-canvas render frame
const trackEditorCanvasMetrics = async (page: Page): Promise<void> => {
  await page.addInitScript(() => {
    type TrackedFrame = Omit<EditorCanvasMetrics, "scale">;
    const trackedWindow = window as typeof window & {
      __editorCanvasFrame?: TrackedFrame;
    };
    const context = CanvasRenderingContext2D.prototype;
    const originalArc = context.arc;
    const originalBeginPath = context.beginPath;
    const originalClearRect = context.clearRect;
    const originalFill = context.fill;
    const originalFillText = context.fillText;
    const originalStroke = context.stroke;
    const originalStrokeText = context.strokeText;
    let currentArcRadius: number | null = null;
    let revision = 0;
    const emptyFrame = (): TrackedFrame => ({
      arcs: [],
      fills: [],
      labels: [],
      labelMetrics: [],
      magnifierStrokes: [],
      numericText: [],
      revision,
      strokes: [],
    });
    trackedWindow.__editorCanvasFrame = emptyFrame();
    context.clearRect = function (...args) {
      // main canvas frame boundary
      if (this.canvas.id === "canvas") {
        revision += 1;
        trackedWindow.__editorCanvasFrame = emptyFrame();
      }
      return Reflect.apply(originalClearRect, this, args);
    };
    context.beginPath = function (...args) {
      // reset path classification
      if (this.canvas.id === "canvas") {
        currentArcRadius = null;
      }
      return Reflect.apply(originalBeginPath, this, args);
    };
    context.arc = function (
      x,
      y,
      radius,
      startAngle,
      endAngle,
      counterclockwise
    ) {
      // record main canvas radii
      if (this.canvas.id === "canvas") {
        currentArcRadius = radius;
        trackedWindow.__editorCanvasFrame?.arcs.push({ radius });
      }
      return Reflect.apply(originalArc, this, [
        x,
        y,
        radius,
        startAngle,
        endAngle,
        counterclockwise,
      ]);
    };
    context.stroke = function (...args) {
      // record main canvas strokes
      if (this.canvas.id === "canvas") {
        trackedWindow.__editorCanvasFrame?.strokes.push({
          arcRadius: currentArcRadius,
          lineWidth: this.lineWidth,
          strokeStyle: String(this.strokeStyle),
        });
      }
      // record magnifier boundary context
      if (this.canvas.id === "vertexMagnifierCanvas") {
        trackedWindow.__editorCanvasFrame?.magnifierStrokes.push({
          lineWidth: this.lineWidth,
          strokeStyle: String(this.strokeStyle),
        });
      }
      return Reflect.apply(originalStroke, this, args);
    };
    context.fill = function (...args) {
      // record main canvas fills
      if (this.canvas.id === "canvas") {
        trackedWindow.__editorCanvasFrame?.fills.push({
          arcRadius: currentArcRadius,
          fillStyle: String(this.fillStyle),
        });
      }
      return Reflect.apply(originalFill, this, args);
    } as CanvasRenderingContext2D["fill"];
    context.fillText = function (text, x, y, maxWidth) {
      // record polygon label fills
      if (this.canvas.id === "canvas" && !/^\d+$/.test(String(text))) {
        trackedWindow.__editorCanvasFrame?.labels.push({
          fillStyle: String(this.fillStyle),
          text: String(text),
        });
        trackedWindow.__editorCanvasFrame?.labelMetrics.push({
          font: this.font,
          kind: "fill",
          lineWidth: this.lineWidth,
          text: String(text),
          width: this.measureText(String(text)).width,
        });
      }
      // record numeric handle labels
      if (this.canvas.id === "canvas" && /^\d+$/.test(String(text))) {
        trackedWindow.__editorCanvasFrame?.numericText.push({
          font: this.font,
          kind: "fill",
          lineWidth: this.lineWidth,
          text: String(text),
          x,
          y,
        });
      }
      return Reflect.apply(originalFillText, this, [text, x, y, maxWidth]);
    };
    context.strokeText = function (text, x, y, maxWidth) {
      // record polygon label halos
      if (this.canvas.id === "canvas" && !/^\d+$/.test(String(text))) {
        trackedWindow.__editorCanvasFrame?.labelMetrics.push({
          font: this.font,
          kind: "stroke",
          lineWidth: this.lineWidth,
          text: String(text),
          width: this.measureText(String(text)).width,
        });
      }
      // record numeric handle halos
      if (this.canvas.id === "canvas" && /^\d+$/.test(String(text))) {
        trackedWindow.__editorCanvasFrame?.numericText.push({
          font: this.font,
          kind: "stroke",
          lineWidth: this.lineWidth,
          text: String(text),
          x,
          y,
        });
      }
      return Reflect.apply(originalStrokeText, this, [text, x, y, maxWidth]);
    };
  });
};

// read screen-adjusted canvas operations
const editorCanvasMetrics = (page: Page): Promise<EditorCanvasMetrics> =>
  page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>("#canvas");
    const frame = (
      window as typeof window & {
        __editorCanvasFrame?: Omit<EditorCanvasMetrics, "scale">;
      }
    ).__editorCanvasFrame;
    // rendered frame guard
    if (!canvas || !frame) {
      throw new Error("Editor canvas metrics are unavailable");
    }
    return {
      ...structuredClone(frame),
      scale:
        canvas.getContext("2d")!.getTransform().a *
        (canvas.getBoundingClientRect().width / canvas.width),
    };
  });

type CanvasViewState = {
  expectedFit: number;
  horizontalOverflow: number;
  panLeft: number;
  panTop: number;
  scale: number;
  verticalOverflow: number;
};

type RootScrollState = {
  bodyOverflow: number;
  documentOverflow: number;
  windowScrollX: number;
  windowScrollY: number;
};

// read top-level scrolling without confusing internal workspaces
const rootScrollState = (page: Page): Promise<RootScrollState> =>
  page.evaluate(() => ({
    bodyOverflow: Math.max(
      0,
      document.body.scrollHeight - document.body.clientHeight
    ),
    documentOverflow: Math.max(
      0,
      document.documentElement.scrollHeight -
        document.documentElement.clientHeight
    ),
    windowScrollX: window.scrollX,
    windowScrollY: window.scrollY,
  }));

// read the active image view and its fit target
const canvasViewState = (page: Page): Promise<CanvasViewState> =>
  page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>("#canvas");
    const viewport = document.querySelector<HTMLElement>(".canvas-viewport");
    // rendered view guard
    if (!canvas || !viewport) {
      throw new Error("Canvas view is unavailable");
    }
    const context = canvas.getContext("2d");
    const wrap = canvas.parentElement;
    // render context guard
    if (!context || !wrap) {
      throw new Error("Canvas render context is unavailable");
    }
    const scale =
      context.getTransform().a *
      (canvas.getBoundingClientRect().width / canvas.width);
    const canvasRect = canvas.getBoundingClientRect();
    const viewportStyle = getComputedStyle(viewport);
    const wrapStyle = getComputedStyle(wrap);
    const horizontalChrome =
      Number.parseFloat(viewportStyle.paddingLeft) +
      Number.parseFloat(viewportStyle.paddingRight) +
      Number.parseFloat(wrapStyle.borderLeftWidth) +
      Number.parseFloat(wrapStyle.borderRightWidth);
    const verticalChrome =
      Number.parseFloat(viewportStyle.paddingTop) +
      Number.parseFloat(viewportStyle.paddingBottom) +
      Number.parseFloat(wrapStyle.borderTopWidth) +
      Number.parseFloat(wrapStyle.borderBottomWidth) +
      Number.parseFloat(wrapStyle.marginTop) +
      Number.parseFloat(wrapStyle.marginBottom);
    const availableWidth = Math.max(
      1,
      viewport.clientWidth - horizontalChrome - 2
    );
    const availableHeight = Math.max(
      1,
      viewport.clientHeight - verticalChrome - 2
    );
    const frameWidth = canvasRect.width / scale;
    const frameHeight = canvasRect.height / scale;
    const expectedFit = Math.max(
      Number.EPSILON,
      Math.min(4, availableWidth / frameWidth, availableHeight / frameHeight)
    );
    return {
      expectedFit,
      horizontalOverflow: Math.max(
        0,
        viewport.scrollWidth - viewport.clientWidth
      ),
      panLeft: viewport.scrollLeft,
      panTop: viewport.scrollTop,
      scale,
      verticalOverflow: Math.max(
        0,
        viewport.scrollHeight - viewport.clientHeight
      ),
    };
  });

// assert normal include and exclusion screen sizes
const expectNormalPolygonScreenMetrics = (
  metrics: EditorCanvasMetrics
): void => {
  for (const color of ["#22c55e", "#ef4444"]) {
    const edge = metrics.strokes.find(
      (stroke) => stroke.arcRadius === null && stroke.strokeStyle === color
    );
    expect(edge, `${color} polygon edge`).toBeDefined();
    expect(edge!.lineWidth * metrics.scale).toBeCloseTo(1.5, 2);
  }
  const normalDots = metrics.arcs.filter(
    (arc) => Math.abs(arc.radius * metrics.scale - 2.5) < 0.01
  );
  expect(normalDots).toHaveLength(8);
  const dotOutlines = metrics.strokes.filter(
    (stroke) =>
      stroke.arcRadius !== null &&
      Math.abs(stroke.arcRadius * metrics.scale - 2.5) < 0.01
  );
  expect(dotOutlines).toHaveLength(8);
  for (const outline of dotOutlines) {
    expect(outline.lineWidth * metrics.scale).toBeCloseTo(1, 2);
  }
};

// read each label's rendered screen width
const polygonLabelScreenWidths = (
  metrics: EditorCanvasMetrics
): Record<string, number> =>
  Object.fromEntries(
    metrics.labelMetrics
      .filter((label) => label.kind === "fill")
      .map((label) => [label.text, label.width * metrics.scale])
  );

// assert fixed screen-size polygon label rendering
const expectPolygonLabelScreenMetrics = (
  metrics: EditorCanvasMetrics,
  expectedWidths: Record<string, number>
): void => {
  const fills = metrics.labelMetrics.filter((label) => label.kind === "fill");
  const halos = metrics.labelMetrics.filter((label) => label.kind === "stroke");
  expect(fills).not.toHaveLength(0);
  expect(new Set(fills.map((label) => label.text)).size).toBe(fills.length);
  expect(halos.map((label) => label.text)).toEqual(
    fills.map((label) => label.text)
  );
  for (const label of fills) {
    const fontSize = Number.parseFloat(
      label.font.match(/([\d.]+)px/)?.[1] ?? "0"
    );
    expect(Math.abs(fontSize * metrics.scale - 10)).toBeLessThan(0.05);
    expect(
      Math.abs(label.width * metrics.scale - expectedWidths[label.text])
    ).toBeLessThan(0.75);
  }
  for (const halo of halos) {
    expect(Math.abs(halo.lineWidth * metrics.scale - 1)).toBeLessThan(0.02);
  }
};

// read camera image fixture assignments
const polygonFixtureImageAssignmentCount = (page: Page): Promise<number> =>
  page.evaluate(
    () =>
      (
        window as typeof window & {
          __polygonFixtureImageAssignments?: number;
        }
      ).__polygonFixtureImageAssignments ?? 0
  );

// build completed labels for one frame role
const completedLabelsForRole = (role: "control" | "test"): SavedLabels => {
  const frames: NonNullable<SavedLabels["frames"]> = {};
  // selected role pass
  for (const frame of benchmarkManifest.frames.filter(
    (candidate) => candidate.role === role
  )) {
    const areas =
      cameraDetectionAreas.cameras[frame.cameraId]?.allowedAreas ?? [];
    const areaStates: Record<string, string> = {};
    // completed area pass
    for (const area of areas) {
      areaStates[area.id] = "empty";
    }
    frames[frame.frameId] = {
      areaStates,
      cameraId: frame.cameraId,
      notes: "",
    };
  }
  return { frames };
};

// install deterministic debugger routes
const installDebuggerFixtures = async (
  page: Page,
  savedPayloads: SavedLabels[],
  captureRequests: CaptureRunRequest[],
  saveControl: SaveControl = { failuresRemaining: 0 },
  initialLabels: SavedLabels = { frames: {} }
): Promise<void> => {
  await page.route(
    "**/api/debug/camera-detection/camera-detection-areas.json*",
    async (route) => {
      await route.fulfill({
        body: cameraConfig,
        contentType: "application/json",
        status: 200,
      });
    }
  );
  await page.route(
    "**/api/debug/camera-detection/camera-display-overrides.json*",
    async (route) => {
      await route.fulfill({
        body: cameraOverrides,
        contentType: "application/json",
        status: 200,
      });
    }
  );
  await page.route(
    "**/api/debug/camera-detection/camera-benchmark.json*",
    async (route) => {
      await route.fulfill({
        body: JSON.stringify(benchmarkManifest),
        contentType: "application/json",
        status: 200,
      });
    }
  );
  await page.route(
    "**/api/debug/camera-detection/camera-benchmark-labels.json*",
    async (route) => {
      await route.fulfill({
        body: JSON.stringify(initialLabels),
        contentType: "application/json",
        status: 200,
      });
    }
  );
  await page.route(
    "**/api/debug/camera-detection/camera-benchmark-frame/*",
    async (route) => {
      const fileName = path.basename(new URL(route.request().url()).pathname);
      const frame = benchmarkManifest.frames.find(
        (candidate) => path.basename(candidate.file) === fileName
      );
      // known frame guard
      if (!frame) {
        await route.fulfill({ status: 404 });
        return;
      }
      await route.fulfill({
        body: fs.readFileSync(path.join(benchmarkRoot, frame.file)),
        contentType: fileName.endsWith(".png") ? "image/png" : "image/jpeg",
        status: 200,
      });
    }
  );
  await page.route(
    "**/api/debug/camera-detection/capture-runs*",
    async (route) => {
      await route.fulfill({
        body: "[]",
        contentType: "application/json",
        status: 200,
      });
    }
  );
  await page.route(
    "**/api/admin/camera-detection/capture-runs",
    async (route) => {
      captureRequests.push(route.request().postDataJSON() as CaptureRunRequest);
      await route.fulfill({
        body: JSON.stringify({ sessionId: "capture-browser-test" }),
        contentType: "application/json",
        status: 202,
      });
    }
  );
  await page.route(
    "**/api/admin/camera-detection/save-benchmark-labels",
    async (route) => {
      savedPayloads.push(route.request().postDataJSON() as SavedLabels);
      // requested response delay
      if (saveControl.delayMs) {
        await new Promise((resolve) =>
          setTimeout(resolve, saveControl.delayMs)
        );
      }
      const authorizationFailures =
        saveControl.authorizationFailuresRemaining ?? 0;
      const authorizationDenials =
        saveControl.authorizationDenialsRemaining ?? 0;
      // requested owner denial
      if (authorizationDenials > 0) {
        saveControl.authorizationDenialsRemaining = authorizationDenials - 1;
        await route.fulfill({
          body: JSON.stringify({
            body: { error: "Administrator access required" },
            wsfStatus: { offline: false },
          }),
          contentType: "application/json",
          status: 403,
        });
        return;
      }
      // requested authorization failure
      if (authorizationFailures > 0) {
        saveControl.authorizationFailuresRemaining = authorizationFailures - 1;
        await route.fulfill({
          body: JSON.stringify({
            body: { error: "unauthorized" },
            wsfStatus: { offline: false },
          }),
          contentType: "application/json",
          status: 401,
        });
        return;
      }
      // requested save failure
      if (saveControl.failuresRemaining > 0) {
        saveControl.failuresRemaining -= 1;
        await route.fulfill({
          body: JSON.stringify({ error: "Fixture save failed" }),
          contentType: "application/json",
          status: 500,
        });
        return;
      }
      await route.fulfill({
        body: JSON.stringify({ ok: true }),
        contentType: "application/json",
        status: 200,
      });
    }
  );
};

// track labeling canvas output
const trackLabelingCanvasOutput = async (page: Page): Promise<void> => {
  // install before application scripts
  await page.addInitScript(() => {
    const context = CanvasRenderingContext2D.prototype;
    const originalBeginPath = context.beginPath;
    const originalClosePath = context.closePath;
    const originalFill = context.fill;
    const originalFillText = context.fillText;
    const originalLineTo = context.lineTo;
    const trackedWindow = window as typeof window & {
      __canvasLabelCount?: number;
      __closedPolygonFillCount?: number;
      __visiblePolygonStrokeColors?: string[];
    };
    let pathClosed = false;
    let pathHasLine = false;
    trackedWindow.__canvasLabelCount = 0;
    trackedWindow.__closedPolygonFillCount = 0;
    trackedWindow.__visiblePolygonStrokeColors = [];
    const originalClearRect = context.clearRect;
    const originalStroke = context.stroke;
    // reset visible polygon tracking
    context.clearRect = function (...args) {
      trackedWindow.__visiblePolygonStrokeColors = [];
      return Reflect.apply(originalClearRect, this, args);
    };
    // reset path tracking
    context.beginPath = function () {
      pathClosed = false;
      pathHasLine = false;
      return originalBeginPath.call(this);
    };
    // track polygon edges
    context.lineTo = function (x, y) {
      pathHasLine = true;
      return originalLineTo.call(this, x, y);
    };
    // track closed paths
    context.closePath = function () {
      pathClosed = true;
      return originalClosePath.call(this);
    };
    // track visible polygon borders
    context.stroke = function (
      this: CanvasRenderingContext2D,
      ...args: [] | [Path2D]
    ) {
      trackedWindow.__visiblePolygonStrokeColors?.push(
        String(this.strokeStyle)
      );
      return Reflect.apply(originalStroke, this, args);
    } as CanvasRenderingContext2D["stroke"];
    // count shaded polygons
    context.fill = function (
      this: CanvasRenderingContext2D,
      ...args: [] | [Path2D, CanvasFillRule?]
    ) {
      // closed polygon guard
      if (pathClosed && pathHasLine) {
        trackedWindow.__closedPolygonFillCount =
          (trackedWindow.__closedPolygonFillCount ?? 0) + 1;
      }
      return Reflect.apply(originalFill, this, args);
    } as CanvasRenderingContext2D["fill"];
    // count canvas labels
    context.fillText = function (...args) {
      trackedWindow.__canvasLabelCount =
        (trackedWindow.__canvasLabelCount ?? 0) + 1;
      return Reflect.apply(originalFillText, this, args);
    };
  });
};

// default debugger route contract
test("opens benchmark labels by default and preserves the editor route", async ({
  page,
}) => {
  await installDebuggerFixtures(page, [], []);

  await page.goto("/dev/camera-detection", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("body")).toHaveAttribute(
    "data-tool-mode",
    "benchmark"
  );
  await expect(page.locator('a[data-mode="editor"]')).toHaveAttribute(
    "href",
    "/dev/camera-detection/editor"
  );

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("body")).toHaveAttribute(
    "data-tool-mode",
    "editor"
  );
  await expect(
    page.locator("#zoomOriginalBtn + #zoomOutBtn + #zoomInBtn")
  ).toHaveCount(1);
  await expect(page.locator("#zoomOriginalBtn")).toHaveText("Original");
  await expect(page.locator("#zoomActualBtn")).toHaveCount(0);
  await expect(page.locator("#zoomStatus")).toHaveCount(0);
  await expect(page.locator("#panBtn")).toHaveCount(0);
  await expect(page.locator("#hidePolygonsBtn")).toHaveCount(0);
  await expect(page.locator("#polygonVisibilityBtn")).toBeHidden();
});

// editor fit and original-size contract
test("fits desktop editor images and restores Fit after camera loads", async ({
  page,
}) => {
  const area = polygonFixtureArea("fit-green", [
    [0.1, 0.1],
    [0.5, 0.1],
    [0.5, 0.5],
    [0.1, 0.5],
  ]);
  const mutationRequests: string[] = [];
  page.on("request", (request) => {
    // mutation request guard
    if (request.method() !== "GET") {
      mutationRequests.push(`${request.method()} ${request.url()}`);
    }
  });
  await installPolygonEditorFixture(page, [area], [], true);

  await page.goto(
    `/dev/camera-detection/editor?camera=${polygonFixtureCameraId}&filter=all`,
    { waitUntil: "domcontentloaded" }
  );
  await expectPolygonFixtureImage(page);
  const initialFit = await canvasViewState(page);
  expect(initialFit.scale).toBeCloseTo(initialFit.expectedFit, 5);
  expect(initialFit.scale).not.toBeCloseTo(1, 2);
  expect(initialFit).toMatchObject({ panLeft: 0, panTop: 0 });
  const geometryBefore = await page.evaluate(
    ([key, cameraId]) =>
      JSON.stringify(
        JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId]
      ),
    [polygonDraftStorageKey, polygonFixtureCameraId] as const
  );
  const assignmentsBefore = await polygonFixtureImageAssignmentCount(page);

  // create a panned non-original view
  for (let clickIndex = 0; clickIndex < 6; clickIndex += 1) {
    await page.locator("#zoomInBtn").click();
  }
  await page.locator(".canvas-viewport").evaluate((viewport) => {
    viewport.scrollLeft = 130;
    viewport.scrollTop = 90;
  });
  await expect
    .poll(() => canvasViewState(page))
    .toMatchObject({ panLeft: 130, panTop: 90, scale: 4 });

  await page.locator("#zoomOriginalBtn").click();
  const original = await canvasViewState(page);
  expect(original).toMatchObject({ panLeft: 0, panTop: 0, scale: 1 });
  expect(await polygonFixtureImageAssignmentCount(page)).toBe(
    assignmentsBefore
  );

  await page.locator("#zoomFitBtn").click();
  const fittedAgain = await canvasViewState(page);
  expect(fittedAgain.scale).toBeCloseTo(fittedAgain.expectedFit, 5);
  expect(fittedAgain).toMatchObject({ panLeft: 0, panTop: 0 });
  expect(await polygonFixtureImageAssignmentCount(page)).toBe(
    assignmentsBefore
  );

  // camera selection resets a per-frame original view
  await page.locator("#zoomOriginalBtn").click();
  const assignmentsBeforeCameraChange =
    await polygonFixtureImageAssignmentCount(page);
  await page.locator("#nextBtn").click();
  await expect
    .poll(() => polygonFixtureImageAssignmentCount(page))
    .toBeGreaterThan(assignmentsBeforeCameraChange);
  await expect
    .poll(async () => {
      const state = await canvasViewState(page);
      return {
        fit: Math.abs(state.scale - state.expectedFit) < 0.00001,
        panLeft: state.panLeft,
        panTop: state.panTop,
      };
    })
    .toEqual({ fit: true, panLeft: 0, panTop: 0 });

  // refresh resets a per-frame original view
  await page.locator("#zoomOriginalBtn").click();
  const assignmentsBeforeRefresh =
    await polygonFixtureImageAssignmentCount(page);
  await page.locator("#refreshImageBtn").click();
  await expect
    .poll(() => polygonFixtureImageAssignmentCount(page))
    .toBeGreaterThan(assignmentsBeforeRefresh);
  await expect
    .poll(async () => {
      const state = await canvasViewState(page);
      return {
        fit: Math.abs(state.scale - state.expectedFit) < 0.00001,
        panLeft: state.panLeft,
        panTop: state.panTop,
      };
    })
    .toEqual({ fit: true, panLeft: 0, panTop: 0 });
  expect(
    await page.evaluate(
      ([key, cameraId]) =>
        JSON.stringify(
          JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId]
        ),
      [polygonDraftStorageKey, polygonFixtureCameraId] as const
    )
  ).toBe(geometryBefore);
  expect(mutationRequests).toEqual([]);
});

// editor shell remains bounded by the browser viewport
test("keeps the desktop editor document from scrolling", async ({ page }) => {
  await page.setViewportSize({ height: 700, width: 1200 });
  const area = polygonFixtureArea("bounded-editor-green", [
    [0.1, 0.1],
    [0.5, 0.1],
    [0.5, 0.5],
    [0.1, 0.5],
  ]);
  await installPolygonEditorFixture(page, [area], [], true);

  await page.goto(
    `/dev/camera-detection/editor?camera=${polygonFixtureCameraId}&filter=all`,
    { waitUntil: "domcontentloaded" }
  );
  await expectPolygonFixtureImage(page);

  expect(await rootScrollState(page)).toEqual({
    bodyOverflow: 0,
    documentOverflow: 0,
    windowScrollX: 0,
    windowScrollY: 0,
  });
  const initialFit = await canvasViewState(page);
  expect(initialFit.scale).toBeCloseTo(initialFit.expectedFit, 5);
  const initialLayout = await page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>("#canvas")!;
    const viewport = document.querySelector<HTMLElement>(".canvas-viewport")!;
    const canvasRect = canvas.getBoundingClientRect();
    const viewportRect = viewport.getBoundingClientRect();
    return {
      aspectRatio: canvasRect.width / canvasRect.height,
      contained:
        canvasRect.left >= viewportRect.left - 1 &&
        canvasRect.right <= viewportRect.right + 1 &&
        canvasRect.top >= viewportRect.top - 1 &&
        canvasRect.bottom <= viewportRect.bottom + 1,
    };
  });
  expect(initialLayout.aspectRatio).toBeCloseTo(400 / 245, 3);
  expect(initialLayout.contained).toBe(true);

  // fit follows a shorter and narrower image area
  await page.setViewportSize({ height: 540, width: 900 });
  await expect
    .poll(async () => {
      const state = await canvasViewState(page);
      return Math.abs(state.scale - state.expectedFit);
    })
    .toBeLessThan(0.00001);
  expect(await rootScrollState(page)).toEqual({
    bodyOverflow: 0,
    documentOverflow: 0,
    windowScrollX: 0,
    windowScrollY: 0,
  });

  // original size remains a manual choice through later resizing
  await page.locator("#zoomOriginalBtn").click();
  await page.setViewportSize({ height: 650, width: 1050 });
  await page.waitForTimeout(100);
  expect((await canvasViewState(page)).scale).toBeCloseTo(1, 5);

  // zoom and pan stay inside the image viewport
  for (let clickIndex = 0; clickIndex < 4; clickIndex += 1) {
    await page.locator("#zoomInBtn").click();
  }
  await page.locator(".canvas-viewport").evaluate((viewport) => {
    viewport.scrollLeft = 90;
    viewport.scrollTop = 70;
  });
  const zoomed = await canvasViewState(page);
  expect(zoomed.horizontalOverflow).toBeGreaterThan(0);
  expect(zoomed.verticalOverflow).toBeGreaterThan(0);
  expect(zoomed.panLeft).toBeGreaterThan(0);
  expect(zoomed.panTop).toBeGreaterThan(0);
  expect(await rootScrollState(page)).toEqual({
    bodyOverflow: 0,
    documentOverflow: 0,
    windowScrollX: 0,
    windowScrollY: 0,
  });
});

// compact editor fit contract
test("fits mobile editor images and round trips through Original", async ({
  browser,
}) => {
  const context = await browser.newContext({
    baseURL: "http://127.0.0.1:4040",
    hasTouch: true,
    isMobile: true,
    viewport: { height: 844, width: 390 },
  });
  const page = await context.newPage();
  const area = polygonFixtureArea("mobile-fit-green", [
    [0.1, 0.1],
    [0.5, 0.1],
    [0.5, 0.5],
    [0.1, 0.5],
  ]);
  const mutationRequests: string[] = [];
  page.on("request", (request) => {
    // mutation request guard
    if (request.method() !== "GET") {
      mutationRequests.push(`${request.method()} ${request.url()}`);
    }
  });
  await installPolygonEditorFixture(page, [area], [], true);

  try {
    await page.goto(
      `/dev/camera-detection/editor?camera=${polygonFixtureCameraId}&filter=all`,
      { waitUntil: "domcontentloaded" }
    );
    await expectPolygonFixtureImage(page);
    const initialFit = await canvasViewState(page);
    expect(initialFit.scale).toBeCloseTo(initialFit.expectedFit, 5);
    expect(initialFit.scale).not.toBeCloseTo(1, 2);
    expect(initialFit).toMatchObject({ panLeft: 0, panTop: 0 });
    expect(await rootScrollState(page)).toEqual({
      bodyOverflow: 0,
      documentOverflow: 0,
      windowScrollX: 0,
      windowScrollY: 0,
    });
    const canvasAspectRatio = await page
      .locator("#canvas")
      .evaluate((canvas) => {
        const rect = canvas.getBoundingClientRect();
        return rect.width / rect.height;
      });
    expect(canvasAspectRatio).toBeCloseTo(400 / 245, 3);
    const geometryBefore = await page.evaluate(
      ([key, cameraId]) =>
        JSON.stringify(
          JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId]
        ),
      [polygonDraftStorageKey, polygonFixtureCameraId] as const
    );
    const assignmentsBefore = await polygonFixtureImageAssignmentCount(page);

    await page.locator("#zoomOriginalBtn").click();
    const original = await canvasViewState(page);
    expect(original).toMatchObject({ panLeft: 0, panTop: 0, scale: 1 });
    await page.locator("#zoomFitBtn").click();
    const fittedAgain = await canvasViewState(page);
    expect(fittedAgain.scale).toBeCloseTo(fittedAgain.expectedFit, 5);
    expect(fittedAgain).toMatchObject({ panLeft: 0, panTop: 0 });
    expect(await polygonFixtureImageAssignmentCount(page)).toBe(
      assignmentsBefore
    );
    expect(
      await page.evaluate(
        ([key, cameraId]) =>
          JSON.stringify(
            JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId]
          ),
        [polygonDraftStorageKey, polygonFixtureCameraId] as const
      )
    ).toBe(geometryBefore);
    expect(mutationRequests).toEqual([]);
  } finally {
    await context.close();
  }
});

// compact editor uses internal drawer and polygon scrolling
test("keeps short mobile editor controls accessible without page scrolling", async ({
  browser,
}) => {
  const context = await browser.newContext({
    baseURL: "http://127.0.0.1:4040",
    hasTouch: true,
    isMobile: true,
    viewport: { height: 390, width: 740 },
  });
  const page = await context.newPage();
  const manyAreas = Array.from({ length: 18 }, (_, index) =>
    polygonFixtureArea(`mobile-area-${index + 1}`, [
      [0.05 + index * 0.002, 0.1],
      [0.35 + index * 0.002, 0.1],
      [0.35 + index * 0.002, 0.3],
      [0.05 + index * 0.002, 0.3],
    ])
  );
  await installPolygonEditorFixture(page, manyAreas, [], true);

  try {
    await page.goto(
      `/dev/camera-detection/editor?camera=${polygonFixtureCameraId}&filter=all`,
      { waitUntil: "domcontentloaded" }
    );
    await expect
      .poll(() => polygonFixtureImageAssignmentCount(page))
      .toBeGreaterThan(0);
    expect(await rootScrollState(page)).toEqual({
      bodyOverflow: 0,
      documentOverflow: 0,
      windowScrollX: 0,
      windowScrollY: 0,
    });
    await expect
      .poll(async () => {
        const state = await canvasViewState(page);
        return Math.abs(state.scale - state.expectedFit);
      })
      .toBeLessThan(0.00001);
    const compactCanvas = await page.evaluate(() => {
      const canvas = document.querySelector<HTMLCanvasElement>("#canvas")!;
      const shell = document.querySelector<HTMLElement>(".canvas-shell")!;
      const viewport = document.querySelector<HTMLElement>(".canvas-viewport")!;
      const canvasRect = canvas.getBoundingClientRect();
      const shellRect = shell.getBoundingClientRect();
      return {
        canvasHeight: canvasRect.height,
        canvasWidth: canvasRect.width,
        shellHeight: shellRect.height,
        viewportHeight: viewport.clientHeight,
      };
    });
    expect(compactCanvas.canvasHeight).toBeGreaterThanOrEqual(80);
    expect(compactCanvas.canvasWidth).toBeGreaterThan(0);
    expect(compactCanvas.shellHeight).toBeGreaterThanOrEqual(120);
    expect(compactCanvas.viewportHeight).toBeGreaterThanOrEqual(80);
    const canvasAspectRatio = await page
      .locator("#canvas")
      .evaluate((canvas) => {
        const rect = canvas.getBoundingClientRect();
        return rect.width / rect.height;
      });
    expect(canvasAspectRatio).toBeCloseTo(400 / 245, 3);

    await page.locator("#inspectorMenuButton").click();
    await expect(page.locator("body")).toHaveAttribute(
      "data-inspector-open",
      "true"
    );
    const inspector = page.locator("#controlsPanel");
    const inspectorScroll = await inspector.evaluate((element) => ({
      bottom: element.getBoundingClientRect().bottom,
      clientHeight: element.clientHeight,
      scrollHeight: element.scrollHeight,
      top: element.getBoundingClientRect().top,
      viewportHeight: window.innerHeight,
    }));
    expect(inspectorScroll.top).toBeGreaterThanOrEqual(0);
    expect(inspectorScroll.bottom).toBeLessThanOrEqual(
      inspectorScroll.viewportHeight
    );
    expect(inspectorScroll.scrollHeight).toBeGreaterThan(
      inspectorScroll.clientHeight
    );
    await page
      .getByText("Data & recovery", { exact: true })
      .scrollIntoViewIfNeeded();
    await expect(
      page.getByText("Data & recovery", { exact: true })
    ).toBeVisible();
    expect(await rootScrollState(page)).toMatchObject({
      documentOverflow: 0,
      windowScrollY: 0,
    });
    await page.locator("#inspectorCloseButton").click();

    const polygonList = await page.locator("#polyList").evaluate((element) => ({
      clientHeight: element.clientHeight,
      overflowY: getComputedStyle(element).overflowY,
      scrollHeight: element.scrollHeight,
    }));
    expect(polygonList.clientHeight).toBeGreaterThan(0);
    expect(polygonList.scrollHeight).toBeGreaterThan(polygonList.clientHeight);
    expect(polygonList.overflowY).toBe("auto");
    expect(await rootScrollState(page)).toEqual({
      bodyOverflow: 0,
      documentOverflow: 0,
      windowScrollX: 0,
      windowScrollY: 0,
    });
  } finally {
    await context.close();
  }
});

// editor URL restoration contract
test("restores a filtered camera deep link after annotations load", async ({
  page,
}) => {
  await installEditorUrlFixture(page);

  await page.goto(
    "/dev/camera-detection/editor?camera=9047&filter=reviewed&keep=yes#workspace",
    { waitUntil: "domcontentloaded" }
  );

  await expect(page.locator("#filter")).toHaveValue("reviewed");
  await expect(page.locator("#camera")).toHaveValue("9047");
  await expect(page.locator("#filterControl .custom-select-value")).toHaveText(
    "Reviewed"
  );
  await expect(
    page.locator("#cameraControl .custom-select-value")
  ).toContainText("Anacortes");
  await expect(page.locator("#camera option")).toHaveCount(2);
  const url = new URL(page.url());
  expect(url.searchParams.get("camera")).toBe("9047");
  expect(url.searchParams.get("filter")).toBe("reviewed");
  expect(url.searchParams.get("keep")).toBe("yes");
  expect(url.hash).toBe("#workspace");
});

// editor URL interaction contract
test("syncs filter and camera controls through reload without history spam", async ({
  page,
}) => {
  await installEditorUrlFixture(page);

  await page.goto("/dev/camera-detection/editor?keep=yes#workspace", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#filter")).toHaveValue("all");
  await expect(page.locator("#camera")).toHaveValue("9048");
  await expect
    .poll(() => new URL(page.url()).searchParams.get("camera"))
    .toBe("9048");
  const historyLength = await page.evaluate(() => history.length);

  await page.locator("#filterControl").click();
  await page.locator('#filterMenu [data-value="reviewed"]').click();
  await expect(page.locator("#filter")).toHaveValue("reviewed");
  await expect
    .poll(() => new URL(page.url()).searchParams.get("filter"))
    .toBe("reviewed");

  await page.locator("#cameraControl").click();
  await page.locator('#cameraMenu [data-value="9047"]').click();
  await expect(page.locator("#camera")).toHaveValue("9047");
  await expect
    .poll(() => new URL(page.url()).searchParams.get("camera"))
    .toBe("9047");

  await page.locator("#nextBtn").click();
  await expect(page.locator("#camera")).toHaveValue("9048");
  await expect
    .poll(() => new URL(page.url()).searchParams.get("camera"))
    .toBe("9048");
  await page.locator("#prevBtn").click();
  await expect(page.locator("#camera")).toHaveValue("9047");
  await expect
    .poll(() => new URL(page.url()).searchParams.get("camera"))
    .toBe("9047");
  expect(await page.evaluate(() => history.length)).toBe(historyLength);

  await page.reload({ waitUntil: "domcontentloaded" });
  await expect(page.locator("#filter")).toHaveValue("reviewed");
  await expect(page.locator("#camera")).toHaveValue("9047");
  await expect(page.locator("#filterControl .custom-select-value")).toHaveText(
    "Reviewed"
  );
  await expect(
    page.locator("#cameraControl .custom-select-value")
  ).toContainText("Anacortes");
  const reloadedUrl = new URL(page.url());
  expect(reloadedUrl.searchParams.get("keep")).toBe("yes");
  expect(reloadedUrl.hash).toBe("#workspace");
});

// editor URL normalization contract
test("normalizes invalid and filtered-out camera URL values", async ({
  page,
}) => {
  await installEditorUrlFixture(page);

  await page.goto(
    "/dev/camera-detection/editor?camera=9049&filter=reviewed&keep=yes#workspace",
    { waitUntil: "domcontentloaded" }
  );
  await expect(page.locator("#filter")).toHaveValue("reviewed");
  await expect(page.locator("#camera")).toHaveValue("9048");
  await expect
    .poll(() => new URL(page.url()).searchParams.get("camera"))
    .toBe("9048");

  await page.evaluate(() => {
    history.pushState(
      null,
      "",
      "/dev/camera-detection/editor?camera=missing&filter=reviewed&keep=yes#workspace"
    );
    window.dispatchEvent(new PopStateEvent("popstate"));
  });
  await expect(page.locator("#camera")).toHaveValue("9048");
  await expect
    .poll(() => new URL(page.url()).searchParams.get("camera"))
    .toBe("9048");

  await page.evaluate(() => {
    history.pushState(
      null,
      "",
      "/dev/camera-detection/editor?camera=9047&filter=unknown&keep=yes#workspace"
    );
    window.dispatchEvent(new PopStateEvent("popstate"));
  });
  await expect(page.locator("#filter")).toHaveValue("all");
  await expect(page.locator("#camera")).toHaveValue("9047");
  const normalizedUrl = new URL(page.url());
  expect(normalizedUrl.searchParams.get("filter")).toBe("all");
  expect(normalizedUrl.searchParams.get("camera")).toBe("9047");
  expect(normalizedUrl.searchParams.get("keep")).toBe("yes");
  expect(normalizedUrl.hash).toBe("#workspace");
});

// editor popstate image-reload contract
test("restores popstate camera filters without reloading an unchanged source", async ({
  page,
}) => {
  await installEditorUrlFixture(page);

  await page.goto(
    "/dev/camera-detection/editor?camera=9048&filter=all&keep=yes#workspace",
    { waitUntil: "domcontentloaded" }
  );
  await expect(page.locator("#camera")).toHaveValue("9048");
  const initialAssignments = await editorCameraImageAssignmentCount(page);

  await page.evaluate(() => {
    history.pushState(
      null,
      "",
      "/dev/camera-detection/editor?camera=9047&filter=reviewed&keep=yes#workspace"
    );
    window.dispatchEvent(new PopStateEvent("popstate"));
  });
  await expect(page.locator("#camera")).toHaveValue("9047");
  await expect(page.locator("#filter")).toHaveValue("reviewed");
  const changedCameraAssignments = await editorCameraImageAssignmentCount(page);
  expect(changedCameraAssignments).toBeGreaterThan(initialAssignments);

  await page.evaluate(() => {
    history.pushState(
      null,
      "",
      "/dev/camera-detection/editor?camera=9047&filter=all&keep=yes#workspace"
    );
    window.dispatchEvent(new PopStateEvent("popstate"));
  });
  await expect(page.locator("#filter")).toHaveValue("all");
  await expect(page.locator("#camera")).toHaveValue("9047");
  expect(await editorCameraImageAssignmentCount(page)).toBe(
    changedCameraAssignments
  );
});

// editor empty-filter fallback contract
test("keeps the all-camera fallback for a valid filter with no matches", async ({
  page,
}) => {
  await installEditorUrlFixture(page, true);

  await page.goto(
    "/dev/camera-detection/editor?camera=9047&filter=todo&keep=yes#workspace",
    { waitUntil: "domcontentloaded" }
  );
  await expect(page.locator("#filter")).toHaveValue("todo");
  await expect(page.locator("#camera")).toHaveValue("9047");
  await expect(page.locator("#camera option")).toHaveCount(61);
  const url = new URL(page.url());
  expect(url.searchParams.get("filter")).toBe("todo");
  expect(url.searchParams.get("camera")).toBe("9047");
});

// non-editor URL isolation contract
test("leaves camera URL parameters untouched outside the editor", async ({
  page,
}) => {
  await installDebuggerFixtures(page, [], []);
  await page.route("**/api/admin/camera-detection/ai**", async (route) => {
    await route.fulfill({
      body: JSON.stringify({
        activeRunId: null,
        configured: false,
        generation: "url-isolation",
        missingConfiguration: [],
        nextCursor: null,
        runs: [],
        storageAvailable: true,
        storageBytes: 0,
        storageLimitBytes: 1024,
      }),
      contentType: "application/json",
      status: 200,
    });
  });
  await page.route("https://images.wsdot.wa.gov/**", (route) => route.abort());

  const routes = [
    ["benchmarks", "benchmark"],
    ["capture", "capture"],
    ["ai", "ai"],
  ] as const;
  // non-editor route pass
  for (const [pathName, mode] of routes) {
    const expectedPath = `/dev/camera-detection/${pathName}`;
    await page.goto(
      `${expectedPath}?camera=9047&filter=reviewed&keep=yes#workspace`,
      { waitUntil: "domcontentloaded" }
    );
    await expect(page.locator("body")).toHaveAttribute("data-tool-mode", mode);
    const url = new URL(page.url());
    expect(url.pathname).toBe(expectedPath);
    expect(url.search).toBe("?camera=9047&filter=reviewed&keep=yes");
    expect(url.hash).toBe("#workspace");
  }
});

// interactive annotation save controls
test("shows the ready server save control without the drawing guide", async ({
  page,
}) => {
  await installEditorUrlFixture(page);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });

  await expect(page.getByText("Drawing guide", { exact: true })).toHaveCount(0);
  const saveButton = page.getByRole("button", { name: "Save", exact: true });
  await expect(saveButton).toBeVisible();
  await expect(saveButton).toBeEnabled();
  await expect(saveButton).toHaveAttribute("data-state", "ready");
  await expect(page.locator("#saveStatus")).toBeVisible();
  await expect(page.locator("#saveStatus")).toHaveAttribute(
    "aria-live",
    "polite"
  );
  await page.locator("#zoomInBtn").click();
  await expect(saveButton).toHaveAttribute("data-state", "ready");
  await expect(saveButton).toBeEnabled();
  await page.locator("#nextBtn").click();
  await expect(saveButton).toHaveAttribute("data-state", "ready");
  await expect(saveButton).toBeEnabled();
});

// successful annotation save lifecycle
test("marks edits dirty and sends one authenticated full save payload", async ({
  page,
}) => {
  await installEditorUrlFixture(page);
  const saveRequests: Array<{
    authorization: string | null;
    payload: {
      cameraIds: string[];
      cameras: Record<
        string,
        { allowedAreas: PolygonFixtureArea[]; reviewed: boolean }
      >;
      reviewedCameraIds: string[];
      schemaVersion: number;
    };
  }> = [];
  let releaseSave: (() => void) | undefined;
  const saveGate = new Promise<void>((resolve) => {
    releaseSave = resolve;
  });
  await page.addInitScript(
    ([key, token]) => sessionStorage.setItem(key, token),
    [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, "annotation-save-token"] as const
  );
  await page.route(
    "**/api/admin/camera-detection/save-annotations",
    async (route) => {
      saveRequests.push({
        authorization: route.request().headers().authorization ?? null,
        payload: route.request().postDataJSON(),
      });
      await saveGate;
      await route.fulfill({
        body: JSON.stringify({ ok: true }),
        contentType: "application/json",
        status: 200,
      });
    }
  );

  try {
    await page.goto("/dev/camera-detection/editor", {
      waitUntil: "domcontentloaded",
    });
    const saveButton = page.getByRole("button", {
      name: "Save",
      exact: true,
    });
    await expect(saveButton).toHaveAttribute("data-state", "ready");
    await expect(page.locator("#reviewedInput")).toBeChecked();

    await page.locator("#reviewedInput").uncheck();
    await expect(saveButton).toHaveAttribute("data-state", "dirty");
    await expect(saveButton).toBeEnabled();
    await page.waitForTimeout(100);
    expect(saveRequests).toHaveLength(0);

    await saveButton.click();
    await expect.poll(() => saveRequests.length).toBe(1);
    await expect(
      page.getByRole("button", { name: "Saving…", exact: true })
    ).toBeDisabled();
    await expect(saveButton).toHaveCount(0);
    await page
      .locator("#saveBtn")
      .evaluate((button) => (button as HTMLButtonElement).click());
    expect(saveRequests).toHaveLength(1);
    expect(saveRequests[0].authorization).toBe("Bearer annotation-save-token");
    expect(saveRequests[0].payload.schemaVersion).toBe(2);
    expect(saveRequests[0].payload.cameraIds).toHaveLength(61);
    expect(Object.keys(saveRequests[0].payload.cameras)).toHaveLength(61);
    expect(saveRequests[0].payload.cameras["9048"].reviewed).toBe(false);
    expect(saveRequests[0].payload.reviewedCameraIds).not.toContain("9048");

    releaseSave?.();
    const savedButton = page.getByRole("button", {
      name: "Saved",
      exact: true,
    });
    await expect(savedButton).toBeDisabled();
    await expect(savedButton).toHaveAttribute("data-state", "saved");

    await page
      .locator('[data-collection="allowedAreas"][data-edit="0"]')
      .click();
    await page.locator("#areaLabel").fill("Edited after save");
    await page.locator("#updateDetailsBtn").click();
    const dirtyButton = page.getByRole("button", {
      name: "Save",
      exact: true,
    });
    await expect(dirtyButton).toHaveAttribute("data-state", "dirty");
    await expect(dirtyButton).toBeEnabled();
    await page.waitForTimeout(100);
    expect(saveRequests).toHaveLength(1);
  } finally {
    releaseSave?.();
  }
});

// expired annotation save recovery contract
test("redirects an expired annotation save through the editor token bridge", async ({
  page,
}) => {
  await installEditorUrlFixture(page);
  const saveRequests: Array<{
    authorization: string | null;
    body: string;
  }> = [];
  const publicDebugAuthorization: Array<string | null> = [];
  let releaseUnauthorized: (() => void) | undefined;
  const unauthorizedGate = new Promise<void>((resolve) => {
    releaseUnauthorized = resolve;
  });
  page.on("request", (request) => {
    // public debugger request boundary
    if (request.url().includes("/api/debug/camera-detection/")) {
      publicDebugAuthorization.push(request.headers().authorization ?? null);
    }
  });
  await page.addInitScript(
    ([key, token]) => {
      // preserve a token issued by the bridge
      if (!sessionStorage.getItem(key)) {
        sessionStorage.setItem(key, token);
      }
    },
    [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, "stale-editor-token"] as const
  );
  const bridge = await installDebuggerRecoveryBridge(
    page,
    "editor",
    "renewed-editor-token"
  );
  await page.route(
    "**/api/admin/camera-detection/save-annotations",
    async (route) => {
      saveRequests.push({
        authorization: route.request().headers().authorization ?? null,
        body: route.request().postData() ?? "",
      });
      // first expired request branch
      if (saveRequests.length === 1) {
        await unauthorizedGate;
        await route.fulfill({
          body: JSON.stringify({ error: "unauthorized" }),
          contentType: "application/json",
          status: 401,
        });
        return;
      }
      await route.fulfill({
        body: JSON.stringify({ ok: true }),
        contentType: "application/json",
        status: 200,
      });
    }
  );

  await page.goto(
    "/dev/camera-detection/editor?camera=9048&filter=all#workspace",
    { waitUntil: "domcontentloaded" }
  );
  await expect(
    page.getByRole("button", { name: "Save", exact: true })
  ).toBeEnabled();
  await expect(page.locator("#camera")).toHaveValue(polygonFixtureCameraId);
  await expect(page.locator("#reviewedInput")).toBeChecked();
  await page.locator("#reviewedInput").uncheck();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect.poll(() => saveRequests.length).toBe(1);
  // retain a newer edit while the submitted snapshot is pending
  await page.locator("#reviewedInput").check();
  releaseUnauthorized?.();

  await expect(page).toHaveURL(
    /\/dev\/camera-detection\/editor\?camera=9048&filter=all#workspace$/
  );
  await expect.poll(() => bridge.requestUrls.length).toBe(1);
  await expect.poll(() => saveRequests.length).toBe(2);
  expect(bridge.requestUrls[0]).toMatch(
    /\/?authorizeCameraDetectionDebugger=editor$/
  );
  expect(saveRequests.map((request) => request.authorization)).toEqual([
    "Bearer stale-editor-token",
    "Bearer renewed-editor-token",
  ]);
  expect(saveRequests[1].body).toBe(saveRequests[0].body);
  const recovery = await capturedRecoveryContext(page, bridge);
  expect(recovery).toMatchObject({
    mode: "editor",
    pendingSave: {
      body: saveRequests[0].body,
      path: "/save-annotations",
    },
    returnPath: "/dev/camera-detection/editor?camera=9048&filter=all#workspace",
    version: 1,
  });
  expect(recovery?.nonce).toEqual(expect.any(String));
  expect(recovery?.workspace).toEqual(expect.any(Object));
  await expect(page.locator("#reviewedInput")).toBeChecked();
  const replayPayload = JSON.parse(saveRequests[1].body) as {
    cameras: Record<string, { reviewed: boolean }>;
  };
  const recoveredDraft = recovery?.workspace.draft as {
    cameras: Record<string, { reviewed: boolean }>;
  };
  const finalBrowserState = await page.evaluate(
    ([storageKey, cameraId]) => {
      const exported = JSON.parse(
        (document.querySelector("#jsonOut") as HTMLTextAreaElement).value
      ) as { cameras: Record<string, { reviewed: boolean }> };
      const local = JSON.parse(localStorage.getItem(storageKey) || "{}") as {
        annotations?: Record<string, { reviewed: boolean }>;
      };
      return {
        exportedCameras: exported.cameras,
        exportedReviewed: exported.cameras[cameraId].reviewed,
        localReviewed: local.annotations?.[cameraId]?.reviewed,
        selectedCameraId: (
          document.querySelector("#camera") as HTMLSelectElement
        ).value,
      };
    },
    [polygonDraftStorageKey, polygonFixtureCameraId] as const
  );
  expect({
    currentDiffersFromReplay:
      JSON.stringify(finalBrowserState.exportedCameras) !==
      JSON.stringify(replayPayload.cameras),
    exportedReviewed: finalBrowserState.exportedReviewed,
    localReviewed: finalBrowserState.localReviewed,
    recoveredDraftReviewed:
      recoveredDraft?.cameras[polygonFixtureCameraId].reviewed,
    replayReviewed: replayPayload.cameras[polygonFixtureCameraId].reviewed,
    selectedCameraId: finalBrowserState.selectedCameraId,
  }).toEqual({
    currentDiffersFromReplay: true,
    exportedReviewed: true,
    localReviewed: true,
    recoveredDraftReviewed: true,
    replayReviewed: false,
    selectedCameraId: polygonFixtureCameraId,
  });
  await expect(
    page.getByRole("button", { name: "Save", exact: true })
  ).toBeEnabled();
  await expect(page.locator("#saveBtn")).toHaveAttribute("data-state", "dirty");
  expect(publicDebugAuthorization.length).toBeGreaterThan(0);
  expect(publicDebugAuthorization.every((header) => header === null)).toBe(
    true
  );
});

// unconfirmed recovery never replays a retained mutation
for (const recoveryKind of ["stale", "mismatched"] as const) {
  test(`restores a ${recoveryKind} editor recovery without replaying its save`, async ({
    page,
  }) => {
    await installEditorUrlFixture(page);
    const nonce = `${recoveryKind}-editor-recovery`;
    const recoveredDraft = JSON.parse(
      editorUrlFixtureConfig().toString("utf8")
    ) as { cameras: Record<string, { reviewed: boolean }> };
    recoveredDraft.cameras[polygonFixtureCameraId].reviewed = false;
    const pendingBody = JSON.stringify(recoveredDraft);
    const recovery: DebuggerRecoveryContext = {
      createdAt:
        recoveryKind === "stale" ? Date.now() - 15 * 60 * 1000 - 1 : Date.now(),
      mode: "editor",
      nonce,
      pendingSave: { body: pendingBody, path: "/save-annotations" },
      returnPath: `/dev/camera-detection/editor?camera=${polygonFixtureCameraId}&filter=all#${recoveryKind}`,
      version: 1,
      workspace: {
        currentPoints: [],
        draft: recoveredDraft,
        drawing: false,
        interruptedMutation: true,
      },
    };
    await page.addInitScript(
      ([recoveryKey, refreshedKey, savedRecovery, refreshedMarker]) => {
        sessionStorage.setItem(recoveryKey, JSON.stringify(savedRecovery));
        sessionStorage.setItem(refreshedKey, refreshedMarker);
      },
      [
        debuggerRecoveryStorageKey,
        CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY,
        recovery,
        recoveryKind === "stale" ? "true" : "different-nonce",
      ] as const
    );
    const saveBodies: string[] = [];
    await page.route(
      "**/api/admin/camera-detection/save-annotations",
      async (route) => {
        saveBodies.push(route.request().postData() ?? "");
        await route.fulfill({
          body: JSON.stringify({ ok: true }),
          contentType: "application/json",
          status: 200,
        });
      }
    );

    await page.goto(recovery.returnPath, { waitUntil: "domcontentloaded" });

    await expect(page.locator("#camera")).toHaveValue(polygonFixtureCameraId);
    await expect(page.locator("#reviewedInput")).not.toBeChecked();
    await expect(page.locator("#saveBtn")).toHaveAttribute(
      "data-state",
      "dirty"
    );
    await page.waitForTimeout(150);
    expect(saveBodies).toEqual([]);
    const retainedRecovery = await page.evaluate((storageKey) => {
      const rawRecovery = sessionStorage.getItem(storageKey);
      return rawRecovery ? JSON.parse(rawRecovery) : null;
    }, debuggerRecoveryStorageKey);
    expect(retainedRecovery).toMatchObject({
      createdAt: recovery.createdAt,
      nonce,
      pendingSave: { body: pendingBody, path: "/save-annotations" },
    });
  });
}

// non-expired annotation failure boundaries
for (const status of [403, 503] as const) {
  test(`does not refresh annotation authorization after HTTP ${status}`, async ({
    page,
  }) => {
    await installEditorUrlFixture(page);
    const bridge = await installDebuggerRecoveryBridge(
      page,
      "editor",
      `unused-${status}-token`
    );
    let saveRequests = 0;
    await page.route(
      "**/api/admin/camera-detection/save-annotations",
      async (route) => {
        saveRequests += 1;
        await route.fulfill({
          body: JSON.stringify({ error: `fixture ${status}` }),
          contentType: "application/json",
          status,
        });
      }
    );

    await page.goto(
      "/dev/camera-detection/editor?camera=9048&filter=all#failure",
      { waitUntil: "domcontentloaded" }
    );
    await page.locator("#reviewedInput").uncheck();
    await page.getByRole("button", { name: "Save", exact: true }).click();

    await expect(
      page.getByRole("button", { name: "Retry save", exact: true })
    ).toBeEnabled();
    await expect(page.locator("#saveStatus")).toContainText(
      "Changes are retained"
    );
    await expect(page).toHaveURL(
      /\/dev\/camera-detection\/editor\?camera=9048&filter=all#failure$/
    );
    expect(saveRequests).toBe(1);
    expect(bridge.requestUrls).toEqual([]);
  });
}

// unavailable recovery storage keeps the live browser draft
test("retains editor changes when recovery storage is unavailable", async ({
  page,
}) => {
  await installEditorUrlFixture(page);
  await page.addInitScript(
    ([tokenKey, recoveryKey]) => {
      sessionStorage.setItem(tokenKey, "stale-storage-token");
      const originalSetItem = Storage.prototype.setItem;
      Storage.prototype.setItem = function (key, value) {
        // fail only the recovery envelope write
        if (this === sessionStorage && key === recoveryKey) {
          throw new DOMException(
            "fixture storage failure",
            "QuotaExceededError"
          );
        }
        originalSetItem.call(this, key, value);
      };
    },
    [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, debuggerRecoveryStorageKey] as const
  );
  const bridge = await installDebuggerRecoveryBridge(
    page,
    "editor",
    "unused-storage-token"
  );
  let saveRequests = 0;
  await page.route(
    "**/api/admin/camera-detection/save-annotations",
    async (route) => {
      saveRequests += 1;
      await route.fulfill({
        body: JSON.stringify({ error: "unauthorized" }),
        contentType: "application/json",
        status: 401,
      });
    }
  );

  await page.goto(
    "/dev/camera-detection/editor?camera=9048&filter=all#storage-failure",
    { waitUntil: "domcontentloaded" }
  );
  await expect(page.locator("#camera")).toHaveValue(polygonFixtureCameraId);
  await expect(page.locator("#reviewedInput")).toBeChecked();
  await page.locator("#reviewedInput").uncheck();
  await page.getByRole("button", { name: "Save", exact: true }).click();

  await expect(
    page.getByRole("button", { name: "Retry save", exact: true })
  ).toBeEnabled();
  await expect(page.locator("#detectionStatus")).toContainText(
    "could not retain this workspace"
  );
  const localReviewed = await page.evaluate(
    ([storageKey, cameraId]) =>
      JSON.parse(localStorage.getItem(storageKey) || "{}").annotations[cameraId]
        .reviewed,
    [polygonDraftStorageKey, polygonFixtureCameraId] as const
  );
  expect(localReviewed).toBe(false);
  expect(saveRequests).toBe(1);
  expect(bridge.requestUrls).toEqual([]);
});

// repeated expired annotation recovery boundary
test("does not loop a replay and rearms recovery after an explicit retry", async ({
  page,
}) => {
  await installEditorUrlFixture(page);
  await page.addInitScript(
    ([key, token]) => {
      // preserve a token issued by the bridge
      if (!sessionStorage.getItem(key)) {
        sessionStorage.setItem(key, token);
      }
    },
    [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, "stale-repeat-token"] as const
  );
  const bridge = await installDebuggerRecoveryBridge(
    page,
    "editor",
    "renewed-repeat-token"
  );
  const saveRequests: Array<{
    authorization: string | null;
    body: string;
  }> = [];
  await page.route(
    "**/api/admin/camera-detection/save-annotations",
    async (route) => {
      saveRequests.push({
        authorization: route.request().headers().authorization ?? null,
        body: route.request().postData() ?? "",
      });
      // allow only the explicit retry's recovered replay
      if (saveRequests.length === 4) {
        await route.fulfill({
          body: JSON.stringify({ ok: true }),
          contentType: "application/json",
          status: 200,
        });
        return;
      }
      await route.fulfill({
        body: JSON.stringify({ error: "still unauthorized" }),
        contentType: "application/json",
        status: 401,
      });
    }
  );

  await page.goto(
    "/dev/camera-detection/editor?camera=9048&filter=all#repeat",
    { waitUntil: "domcontentloaded" }
  );
  await expect(page.locator("#camera")).toHaveValue(polygonFixtureCameraId);
  await expect(page.locator("#reviewedInput")).toBeChecked();
  await page.locator("#reviewedInput").uncheck();
  await page.getByRole("button", { name: "Save", exact: true }).click();

  await expect.poll(() => saveRequests.length).toBe(2);
  await expect.poll(() => bridge.requestUrls.length).toBe(1);
  await expect(
    page.getByRole("button", { name: "Retry save", exact: true })
  ).toBeEnabled();
  await page.waitForTimeout(150);
  expect(saveRequests).toHaveLength(2);
  expect(bridge.requestUrls).toHaveLength(1);
  expect(saveRequests[1].body).toBe(saveRequests[0].body);
  expect(saveRequests.map((request) => request.authorization)).toEqual([
    "Bearer stale-repeat-token",
    "Bearer renewed-repeat-token",
  ]);
  await expect(page).toHaveURL(
    /\/dev\/camera-detection\/editor\?camera=9048&filter=all#repeat$/
  );

  await page.getByRole("button", { name: "Retry save", exact: true }).click();

  await expect.poll(() => bridge.requestUrls.length).toBe(2);
  await expect.poll(() => saveRequests.length).toBe(4);
  await expect(
    page.getByRole("button", { name: "Saved", exact: true })
  ).toBeDisabled();
  expect(saveRequests[1].body).toBe(saveRequests[0].body);
  expect(saveRequests[3].body).toBe(saveRequests[2].body);
  expect(
    saveRequests.map((request) =>
      JSON.stringify(JSON.parse(request.body).cameras)
    )
  ).toEqual([
    JSON.stringify(JSON.parse(saveRequests[0].body).cameras),
    JSON.stringify(JSON.parse(saveRequests[0].body).cameras),
    JSON.stringify(JSON.parse(saveRequests[0].body).cameras),
    JSON.stringify(JSON.parse(saveRequests[0].body).cameras),
  ]);
});

// concurrent expired editor action recovery boundary
test("uses one recovery redirect for concurrent editor 401 responses", async ({
  page,
}) => {
  const area = polygonFixtureArea("concurrent-green", [
    [0.1, 0.1],
    [0.5, 0.1],
    [0.5, 0.5],
    [0.1, 0.5],
  ]);
  await installPolygonEditorFixture(page, [area], [], true);
  await page.addInitScript(
    ([key, token]) => {
      // preserve a token issued by the bridge
      if (!sessionStorage.getItem(key)) {
        sessionStorage.setItem(key, token);
      }
    },
    [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, "stale-concurrent-token"] as const
  );
  const bridge = await installDebuggerRecoveryBridge(
    page,
    "editor",
    "renewed-concurrent-token"
  );
  const actionPaths: string[] = [];
  let releaseUnauthorized: (() => void) | undefined;
  const unauthorizedGate = new Promise<void>((resolve) => {
    releaseUnauthorized = resolve;
  });
  const fulfillUnauthorized = async (route: Route): Promise<void> => {
    actionPaths.push(new URL(route.request().url()).pathname);
    await unauthorizedGate;
    await route.fulfill({
      body: JSON.stringify({ error: "unauthorized" }),
      contentType: "application/json",
      status: 401,
    });
  };
  await page.route(
    "**/api/admin/camera-detection/crop-preview",
    fulfillUnauthorized
  );
  await page.route(
    "**/api/admin/camera-detection/detect-current-image",
    fulfillUnauthorized
  );

  await page.goto(
    "/dev/camera-detection/editor?camera=9048&filter=all#concurrent",
    { waitUntil: "domcontentloaded" }
  );
  await expectPolygonFixtureImage(page);
  await page.getByRole("button", { name: "Detect" }).click();
  await expect.poll(() => actionPaths.length).toBe(1);
  await page.getByRole("button", { name: "Crop preview" }).click();
  await expect.poll(() => actionPaths.length).toBe(2);
  releaseUnauthorized?.();

  await expect.poll(() => bridge.requestUrls.length).toBe(1);
  await expect(page).toHaveURL(
    /\/dev\/camera-detection\/editor\?camera=9048&filter=all#concurrent$/
  );
  await page.waitForTimeout(150);
  expect(actionPaths.sort()).toEqual([
    "/api/admin/camera-detection/crop-preview",
    "/api/admin/camera-detection/detect-current-image",
  ]);
  expect(bridge.requestUrls).toHaveLength(1);
});

// a concurrent preview failure retains an in-flight save for exact replay
test("replays an in-flight save when a concurrent preview gets the first 401", async ({
  page,
}) => {
  await installEditorUrlFixture(page);
  await page.addInitScript(
    ([key, token]) => {
      // preserve a token issued by the bridge
      if (!sessionStorage.getItem(key)) {
        sessionStorage.setItem(key, token);
      }
    },
    [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, "stale-save-preview-token"] as const
  );
  const bridge = await installDebuggerRecoveryBridge(
    page,
    "editor",
    "renewed-save-preview-token"
  );
  const saveRequests: Array<{
    authorization: string | null;
    body: string;
  }> = [];
  const previewAuthorization: Array<string | null> = [];
  let releaseOriginalSave: (() => void) | undefined;
  const originalSaveGate = new Promise<void>((resolve) => {
    releaseOriginalSave = resolve;
  });
  await page.route(
    "**/api/admin/camera-detection/save-annotations",
    async (route) => {
      saveRequests.push({
        authorization: route.request().headers().authorization ?? null,
        body: route.request().postData() ?? "",
      });
      // keep the original save active until the preview starts recovery
      if (saveRequests.length === 1) {
        await originalSaveGate;
        try {
          await route.fulfill({
            body: JSON.stringify({ error: "original request interrupted" }),
            contentType: "application/json",
            status: 401,
          });
        } catch {
          // navigation may already have aborted this request
        }
        return;
      }
      await route.fulfill({
        body: JSON.stringify({ ok: true }),
        contentType: "application/json",
        status: 200,
      });
    }
  );
  await page.route(
    "**/api/admin/camera-detection/crop-preview",
    async (route) => {
      previewAuthorization.push(
        route.request().headers().authorization ?? null
      );
      await route.fulfill({
        body: JSON.stringify({ error: "preview authorization expired" }),
        contentType: "application/json",
        status: 401,
      });
    }
  );

  try {
    await page.goto(
      "/dev/camera-detection/editor?camera=9048&filter=all#save-preview",
      { waitUntil: "domcontentloaded" }
    );
    await expect(page.locator("#camera")).toHaveValue(polygonFixtureCameraId);
    await expect(page.locator("#reviewedInput")).toBeChecked();
    await page.locator("#reviewedInput").uncheck();
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect.poll(() => saveRequests.length).toBe(1);

    await page.getByRole("button", { name: "Crop preview" }).click();

    await expect.poll(() => bridge.requestUrls.length).toBe(1);
    await expect.poll(() => saveRequests.length).toBe(2);
    const recovery = await capturedRecoveryContext(page, bridge);
    expect(recovery?.pendingSave).toEqual({
      body: saveRequests[0].body,
      path: "/save-annotations",
    });
    expect(saveRequests[1]).toEqual({
      authorization: "Bearer renewed-save-preview-token",
      body: saveRequests[0].body,
    });
    expect(previewAuthorization).toEqual(["Bearer stale-save-preview-token"]);
    await expect(
      page.getByRole("button", { name: "Saved", exact: true })
    ).toBeDisabled();
  } finally {
    releaseOriginalSave?.();
  }
});

// failed annotation save retry lifecycle
test("retains the draft after a failed save and retries successfully", async ({
  page,
}) => {
  await installEditorUrlFixture(page);
  const saveRequests: Array<{ payload: { cameras: Record<string, unknown> } }> =
    [];
  await page.route(
    "**/api/admin/camera-detection/save-annotations",
    async (route) => {
      saveRequests.push({ payload: route.request().postDataJSON() });
      // first request failure
      if (saveRequests.length === 1) {
        await route.fulfill({
          body: JSON.stringify({ error: "Fixture save failed" }),
          contentType: "application/json",
          status: 500,
        });
        return;
      }
      await route.fulfill({
        body: JSON.stringify({ ok: true }),
        contentType: "application/json",
        status: 200,
      });
    }
  );

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  const saveButton = page.getByRole("button", { name: "Save", exact: true });
  await expect(saveButton).toHaveAttribute("data-state", "ready");
  await expect(page.locator("#reviewedInput")).toBeChecked();
  await page.locator("#reviewedInput").uncheck();
  const draftBeforeSave = await page.evaluate(
    ([key, cameraId]) =>
      JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId],
    [polygonDraftStorageKey, polygonFixtureCameraId] as const
  );
  await saveButton.click();

  const retryButton = page.getByRole("button", {
    name: "Retry save",
    exact: true,
  });
  await expect(retryButton).toBeEnabled();
  await expect(retryButton).toHaveAttribute("data-state", "error");
  await expect(page.locator("#saveStatus")).toBeVisible();
  expect(
    await page.evaluate(
      ([key, cameraId]) =>
        JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId],
      [polygonDraftStorageKey, polygonFixtureCameraId] as const
    )
  ).toEqual(draftBeforeSave);

  await retryButton.click();
  await expect.poll(() => saveRequests.length).toBe(2);
  await expect(
    page.getByRole("button", { name: "Saved", exact: true })
  ).toBeDisabled();
  expect(saveRequests[1].payload.cameras).toEqual(
    saveRequests[0].payload.cameras
  );
});

// pending annotation save revision contract
test("keeps edits made during a pending save dirty after its response", async ({
  page,
}) => {
  await installEditorUrlFixture(page);
  const savedReviewedStates: boolean[] = [];
  let releaseFirstSave: (() => void) | undefined;
  const firstSaveGate = new Promise<void>((resolve) => {
    releaseFirstSave = resolve;
  });
  await page.route(
    "**/api/admin/camera-detection/save-annotations",
    async (route) => {
      const payload = route.request().postDataJSON() as {
        cameras: Record<string, { reviewed: boolean }>;
      };
      savedReviewedStates.push(
        payload.cameras[polygonFixtureCameraId].reviewed
      );
      // retain only the first response
      if (savedReviewedStates.length === 1) {
        await firstSaveGate;
      }
      await route.fulfill({
        body: JSON.stringify({ ok: true }),
        contentType: "application/json",
        status: 200,
      });
    }
  );

  try {
    await page.goto("/dev/camera-detection/editor", {
      waitUntil: "domcontentloaded",
    });
    const reviewedInput = page.locator("#reviewedInput");
    const initialSaveButton = page.getByRole("button", {
      name: "Save",
      exact: true,
    });
    await expect(initialSaveButton).toHaveAttribute("data-state", "ready");
    await expect(reviewedInput).toBeChecked();
    await reviewedInput.uncheck();
    await initialSaveButton.click();
    await expect.poll(() => savedReviewedStates).toEqual([false]);
    await expect(
      page.getByRole("button", { name: "Saving…", exact: true })
    ).toBeDisabled();

    await reviewedInput.check();
    expect(savedReviewedStates).toEqual([false]);
    releaseFirstSave?.();
    const dirtyButton = page.getByRole("button", {
      name: "Save",
      exact: true,
    });
    await expect(dirtyButton).toBeEnabled();
    await expect(dirtyButton).toHaveAttribute("data-state", "dirty");

    await dirtyButton.click();
    await expect.poll(() => savedReviewedStates).toEqual([false, true]);
    await expect(
      page.getByRole("button", { name: "Saved", exact: true })
    ).toBeDisabled();
  } finally {
    releaseFirstSave?.();
  }
});

// editor ctrl-drag snapping contract
test("snaps a dragged vertex to the nearest differently colored polygon vertex", async ({
  page,
}) => {
  const allowedAreas = [
    polygonFixtureArea("active-green", [
      [0.1, 0.1],
      [0.52, 0.5],
      [0.3, 0.3],
      [0.1, 0.3],
    ]),
    polygonFixtureArea("blue", [
      [0.9, 0.1],
      [0.98, 0.1],
      [0.98, 0.2],
      [0.9, 0.2],
    ]),
    polygonFixtureArea("orange", [
      [0.9, 0.25],
      [0.98, 0.25],
      [0.98, 0.35],
      [0.9, 0.35],
    ]),
    polygonFixtureArea("pink", [
      [0.9, 0.4],
      [0.98, 0.4],
      [0.98, 0.5],
      [0.9, 0.5],
    ]),
    polygonFixtureArea("yellow", [
      [0.9, 0.55],
      [0.98, 0.55],
      [0.98, 0.65],
      [0.9, 0.65],
    ]),
    polygonFixtureArea("repeated-green", [
      [0.54, 0.5],
      [0.58, 0.5],
      [0.58, 0.6],
      [0.54, 0.6],
    ]),
  ];
  const excludedAreas = [
    polygonFixtureArea(
      "red-exclusion",
      [
        [0.65, 0.5],
        [0.75, 0.5],
        [0.75, 0.65],
        [0.65, 0.65],
      ],
      "driveway_break"
    ),
  ];
  await installPolygonEditorFixture(page, allowedAreas, excludedAreas);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#camera")).toHaveValue(polygonFixtureCameraId);
  await expect(page.locator("#polyList .poly")).toHaveCount(7);
  await page.locator('[data-collection="allowedAreas"][data-edit="0"]').click();

  const start = await editorCanvasClientPoint(page, [40, 24.5]);
  const nearRepeatedColor = await editorCanvasClientPoint(page, [210, 122.5]);
  await page.mouse.move(...start);
  await page.mouse.down();
  await page.keyboard.down("Control");
  await page.mouse.move(...nearRepeatedColor);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.65, 0.5]);

  await page.keyboard.up("Control");
  const freePoint = await editorCanvasClientPoint(page, [224, 132.3]);
  await page.mouse.move(...freePoint);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.56, 0.54]);

  await page.keyboard.down("Control");
  await page.mouse.move(...nearRepeatedColor);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.65, 0.5]);
  await page.mouse.up();
  await page.keyboard.up("Control");
  await expect(page.locator("#saveBtn")).toHaveAttribute("data-state", "dirty");
});

// editor free-drag fallback contract
test("drags freely when ctrl is absent or no differently colored target exists", async ({
  page,
}) => {
  const activeArea = polygonFixtureArea("only-green", [
    [0.1, 0.1],
    [0.5, 0.1],
    [0.5, 0.4],
    [0.1, 0.4],
  ]);
  await installPolygonEditorFixture(page, [activeArea], []);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await page.locator('[data-collection="allowedAreas"][data-edit="0"]').click();

  const start = await editorCanvasClientPoint(page, [40, 24.5]);
  const ctrlPoint = await editorCanvasClientPoint(page, [200, 122.5]);
  await page.mouse.move(...start);
  await page.mouse.down();
  await page.keyboard.down("Control");
  await page.mouse.move(...ctrlPoint);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.5, 0.5]);

  await page.keyboard.up("Control");
  const freePoint = await editorCanvasClientPoint(page, [240, 147]);
  await page.mouse.move(...freePoint);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.6, 0.6]);
  await page.mouse.up();
});

// editor cross-collection zoom contract
test("snaps an excluded polygon vertex to an allowed vertex at reduced zoom", async ({
  page,
}) => {
  const allowedArea = polygonFixtureArea("green-target", [
    [0.6, 0.5],
    [0.75, 0.5],
    [0.75, 0.7],
    [0.6, 0.7],
  ]);
  const excludedArea = polygonFixtureArea(
    "red-active",
    [
      [0.1, 0.1],
      [0.59, 0.5],
      [0.3, 0.3],
      [0.1, 0.3],
    ],
    "driveway_break"
  );
  await installPolygonEditorFixture(page, [allowedArea], [excludedArea]);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await page.locator("#zoomOutBtn").click();
  await page.locator("#zoomOutBtn").click();
  await page
    .locator('[data-collection="excludedAreas"][data-edit="0"]')
    .click();

  const start = await editorCanvasClientPoint(page, [40, 24.5]);
  const pointer = await editorCanvasClientPoint(page, [232, 122.5]);
  await page.mouse.move(...start);
  await page.mouse.down();
  await page.keyboard.down("Control");
  await page.mouse.move(...pointer);
  await expect
    .poll(() => savedPolygonVertex(page, "excludedAreas", 0))
    .toEqual([0.6, 0.5]);
  await page.mouse.up();
  await page.keyboard.up("Control");
});

// editor boundary projection and modifier contract
test("projects ctrl drag onto edge interiors and recomputes from the live cursor", async ({
  page,
}) => {
  const allowedAreas = [
    polygonFixtureArea("active-green", [
      [0.1, 0.1],
      [0.45, 0.1],
      [0.45, 0.25],
      [0.1, 0.25],
    ]),
    polygonFixtureArea("blue-target", [
      [0.2, 0.35],
      [0.6, 0.35],
      [0.6, 0.5],
      [0.2, 0.5],
    ]),
  ];
  const excludedAreas = [
    polygonFixtureArea(
      "red-target",
      [
        [0.65, 0.4],
        [0.9, 0.4],
        [0.9, 0.65],
        [0.65, 0.65],
      ],
      "driveway_break"
    ),
  ];
  await installPolygonEditorFixture(page, allowedAreas, excludedAreas, true);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await expectPolygonFixtureImage(page);
  await page.locator("#zoomOriginalBtn").click();
  await page.locator('[data-collection="allowedAreas"][data-edit="0"]').click();

  const start = await editorCanvasClientPoint(page, [40, 24.5]);
  const firstPointer = await editorCanvasClientPoint(page, [160, 70]);
  await page.mouse.move(...start);
  await page.mouse.down();
  await page.mouse.move(...firstPointer);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.4, 0.2857]);

  // modifier press snaps without pointer movement
  await page.keyboard.down("Control");
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.4, 0.35]);
  await expect(page.locator("#vertexMagnifierMeta")).toHaveText(
    "4× · x 160.0 · y 85.8"
  );

  // modifier release restores the raw cursor position
  await page.keyboard.up("Control");
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.4, 0.2857]);
  await page.keyboard.down("Control");
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.4, 0.35]);

  // edge projection follows each pointer move
  const alongBlueEdge = await editorCanvasClientPoint(page, [220, 70]);
  await page.mouse.move(...alongBlueEdge);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.55, 0.35]);

  // nearest target switches across collections
  const nearRedEdge = await editorCanvasClientPoint(page, [300, 120]);
  await page.mouse.move(...nearRedEdge);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.75, 0.4]);
  await expect(page.locator("#vertexMagnifierMeta")).toHaveText(
    "4× · x 300.0 · y 98.0"
  );

  // target selection is not sticky
  const backNearBlueEdge = await editorCanvasClientPoint(page, [140, 100]);
  await page.mouse.move(...backNearBlueEdge);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.35, 0.35]);
  await page.mouse.up();
  await page.keyboard.up("Control");
});

// editor closing-edge native-pixel contract
test("projects onto a closing diagonal in native pixels at every zoom", async ({
  page,
}) => {
  const activeArea = polygonFixtureArea("active-green", [
    [0.1, 0.1],
    [0.45, 0.1],
    [0.45, 0.25],
    [0.1, 0.25],
  ]);
  const diagonalTarget = polygonFixtureArea("blue-diagonal", [
    [0.2, 0.2],
    [0.8, 0.2],
    [0.8, 0.8],
    [0.8, 0.8],
  ]);
  await installPolygonEditorFixture(page, [activeArea, diagonalTarget], []);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await page.locator('[data-collection="allowedAreas"][data-edit="0"]').click();

  const start = await editorCanvasClientPoint(page, [40, 24.5]);
  const diagonalPointer = await editorCanvasClientPoint(page, [200, 147]);
  await page.mouse.move(...start);
  await page.mouse.down();
  await page.keyboard.down("Control");
  await page.mouse.move(...diagonalPointer);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.5273, 0.5273]);
  await page.mouse.up();
  await page.keyboard.up("Control");

  // restore the active handle through the editor
  const projectedPoint = await editorCanvasClientPoint(page, [210.92, 129.19]);
  await page.mouse.move(...projectedPoint);
  await page.mouse.down();
  await page.mouse.move(...start);
  await page.mouse.up();
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.1, 0.1]);

  await page.locator("#zoomOutBtn").click();
  await page.locator("#zoomOutBtn").click();
  const reducedStart = await editorCanvasClientPoint(page, [40, 24.5]);
  const reducedPointer = await editorCanvasClientPoint(page, [200, 147]);
  await page.mouse.move(...reducedStart);
  await page.mouse.down();
  await page.keyboard.down("Control");
  await page.mouse.move(...reducedPointer);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.5273, 0.5273]);

  // projections clamp to the nearest endpoint
  const pastEndpoint = await editorCanvasClientPoint(page, [350, 210]);
  await page.mouse.move(...pastEndpoint);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.8, 0.8]);
  await page.mouse.up();
  await page.keyboard.up("Control");
});

// editor outside-pointer projection contract
test("uses the raw outside-canvas cursor for snapping and clamps free drag", async ({
  page,
}) => {
  const activeArea = polygonFixtureArea("active-green", [
    [0.1, 0.1],
    [0.45, 0.1],
    [0.45, 0.25],
    [0.1, 0.25],
  ]);
  const degenerateTarget = polygonFixtureArea("blue-diagonal", [
    [0, 0],
    [1, 1],
    [1, 1],
  ]);
  await installPolygonEditorFixture(page, [activeArea, degenerateTarget], []);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await page.locator('[data-collection="allowedAreas"][data-edit="0"]').click();

  const start = await editorCanvasClientPoint(page, [40, 24.5]);
  const outsidePointer = await editorCanvasClientPoint(page, [500, 0]);
  await page.mouse.move(...start);
  await page.mouse.down();
  await page.keyboard.down("Control");
  await page.mouse.move(...outsidePointer);
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([0.909, 0.909]);

  // free mode keeps the existing image bounds
  await page.keyboard.up("Control");
  await expect
    .poll(() => savedPolygonVertex(page, "allowedAreas", 0))
    .toEqual([1, 0]);
  await page.mouse.up();
});

// dragged vertex magnifier rendering contract
test("magnifies the snapped vertex with a thin crosshair and raw source pixels", async ({
  page,
}) => {
  const allowedAreas = [
    polygonFixtureArea("active-green", [
      [0.1, 0.1],
      [0.52, 0.5],
      [0.3, 0.3],
      [0.1, 0.3],
    ]),
    polygonFixtureArea("blue-target", [
      [0.65, 0.5],
      [0.8, 0.5],
      [0.8, 0.8],
      [0.65, 0.8],
    ]),
    polygonFixtureArea("orange", [
      [0.9, 0.1],
      [0.98, 0.1],
      [0.98, 0.2],
      [0.9, 0.2],
    ]),
    polygonFixtureArea("pink", [
      [0.9, 0.25],
      [0.98, 0.25],
      [0.98, 0.35],
      [0.9, 0.35],
    ]),
    polygonFixtureArea("yellow", [
      [0.9, 0.4],
      [0.98, 0.4],
      [0.98, 0.5],
      [0.9, 0.5],
    ]),
    polygonFixtureArea("repeated-green", [
      [0.54, 0.5],
      [0.58, 0.5],
      [0.58, 0.6],
      [0.54, 0.6],
    ]),
  ];
  await installPolygonEditorFixture(page, allowedAreas, [], true);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await expectPolygonFixtureImage(page);
  await page.locator("#zoomOriginalBtn").click();
  const magnifier = page.locator("#vertexMagnifier");
  const magnifierCanvas = page.locator("#vertexMagnifierCanvas");
  await expect(magnifier).toHaveCount(1);
  await expect(magnifier).toBeHidden();
  await page.locator('[data-collection="allowedAreas"][data-edit="0"]').click();
  const imageAssignmentsBeforeDrag = await page.evaluate(
    () =>
      (
        window as typeof window & {
          __polygonFixtureImageAssignments?: number;
        }
      ).__polygonFixtureImageAssignments ?? 0
  );

  const start = await editorCanvasClientPoint(page, [40, 24.5]);
  const pointer = await editorCanvasClientPoint(page, [210, 122.5]);
  await page.mouse.move(...start);
  await page.mouse.down();
  await page.keyboard.down("Control");
  await page.mouse.move(...pointer);

  await expect(magnifier).toBeVisible();
  await expect(magnifier).toHaveCSS("position", "fixed");
  await expect(magnifier).toHaveCSS("pointer-events", "none");
  await expect(magnifierCanvas).toHaveAttribute("width", "160");
  await expect(magnifierCanvas).toHaveAttribute("height", "160");
  await expect(page.locator("#vertexMagnifierMeta")).toHaveText(
    "4× · x 260.0 · y 122.5"
  );
  const pixels = await magnifierCanvas.evaluate((canvas) => {
    const context = canvas.getContext("2d");
    // rendering context guard
    if (!context) {
      return null;
    }
    const verticalCrosshair = context.getImageData(74, 56, 14, 1).data;
    let whitePixels = 0;
    // count the one-pixel white crosshair core
    for (let index = 0; index < verticalCrosshair.length; index += 4) {
      if (
        verticalCrosshair[index] >= 235 &&
        verticalCrosshair[index + 1] >= 235 &&
        verticalCrosshair[index + 2] >= 235
      ) {
        whitePixels += 1;
      }
    }
    return {
      center: [...context.getImageData(80, 80, 1, 1).data],
      imageSmoothingEnabled: context.imageSmoothingEnabled,
      rawSource: [...context.getImageData(120, 40, 1, 1).data],
      whitePixels,
    };
  });
  expect(pixels).not.toBeNull();
  expect(pixels!.imageSmoothingEnabled).toBe(false);
  expect(pixels!.rawSource).toEqual([45, 90, 150, 255]);
  expect(pixels!.whitePixels).toBeGreaterThanOrEqual(1);
  expect(pixels!.whitePixels).toBeLessThanOrEqual(2);
  expect(pixels!.center.slice(0, 3)).not.toEqual([255, 255, 255]);
  expect(
    await page.evaluate(
      () =>
        (
          window as typeof window & {
            __polygonFixtureImageAssignments?: number;
          }
        ).__polygonFixtureImageAssignments ?? 0
    )
  ).toBe(imageAssignmentsBeforeDrag);
  const magnifierBox = await magnifier.boundingBox();
  const canvasBox = await page.locator("#canvas").boundingBox();
  expect(magnifierBox).not.toBeNull();
  expect(canvasBox).not.toBeNull();
  const snappedClientPoint = {
    x: canvasBox!.x + canvasBox!.width * 0.65,
    y: canvasBox!.y + canvasBox!.height * 0.5,
  };
  expect(
    snappedClientPoint.x >= magnifierBox!.x &&
      snappedClientPoint.x <= magnifierBox!.x + magnifierBox!.width &&
      snappedClientPoint.y >= magnifierBox!.y &&
      snappedClientPoint.y <= magnifierBox!.y + magnifierBox!.height
  ).toBe(false);

  await page.mouse.up();
  await page.keyboard.up("Control");
  await expect(magnifier).toBeHidden();

  const snappedStart = await editorCanvasClientPoint(page, [260, 122.5]);
  await page.mouse.move(...snappedStart);
  await page.mouse.down();
  await expect(magnifier).toBeVisible();
  await page.evaluate(() => {
    window.dispatchEvent(
      new PointerEvent("pointercancel", {
        bubbles: true,
        pointerId: 1,
        pointerType: "mouse",
      })
    );
  });
  await expect(magnifier).toBeHidden();
  await page.mouse.up();

  await page.mouse.move(...snappedStart);
  await page.mouse.down();
  await expect(magnifier).toBeVisible();
  await page.locator("#canvas").evaluate((canvas) => {
    canvas.dispatchEvent(
      new PointerEvent("lostpointercapture", {
        bubbles: true,
        pointerId: 1,
        pointerType: "mouse",
      })
    );
  });
  await expect(magnifier).toBeHidden();
  await page.mouse.up();

  await page.mouse.move(...snappedStart);
  await page.mouse.down();
  await expect(magnifier).toBeVisible();
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  await expect(magnifier).toBeHidden();
  await page.mouse.up();

  await page.mouse.move(...snappedStart);
  await page.mouse.down();
  await expect(magnifier).toBeVisible();
  await page.locator("#camera").selectOption("9047");
  await expect(magnifier).toBeHidden();
  await page.mouse.up();
});

// magnifier edge and mobile placement contract
test("pads edge crops and keeps the high-zoom magnifier inside a mobile viewport", async ({
  page,
}) => {
  await page.setViewportSize({ height: 844, width: 390 });
  const edgeArea = polygonFixtureArea("edge-green", [
    [0.98, 0.98],
    [0.8, 0.98],
    [0.8, 0.8],
    [0.98, 0.8],
  ]);
  await installPolygonEditorFixture(page, [edgeArea], [], true);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await expectPolygonFixtureImage(page);
  await page.locator('[data-collection="allowedAreas"][data-edit="0"]').click();
  // reach the maximum editor zoom
  for (let clickIndex = 0; clickIndex < 9; clickIndex += 1) {
    await page.locator("#zoomInBtn").click();
  }
  const viewport = page.locator(".canvas-viewport");
  await viewport.scrollIntoViewIfNeeded();
  await viewport.evaluate((element) => {
    element.scrollLeft = element.scrollWidth;
    element.scrollTop = element.scrollHeight;
  });
  const edgePoint = await editorCanvasClientPoint(page, [392, 240.1]);
  await page.mouse.move(...edgePoint);
  await page.mouse.down();

  const magnifier = page.locator("#vertexMagnifier");
  await expect(magnifier).toBeVisible();
  await expect(page.locator("#vertexMagnifierMeta")).toHaveText(
    "8× · x 392.0 · y 240.1"
  );
  const magnifierBox = await magnifier.boundingBox();
  expect(magnifierBox).not.toBeNull();
  expect(magnifierBox!.x).toBeGreaterThanOrEqual(8);
  expect(magnifierBox!.y).toBeGreaterThanOrEqual(8);
  expect(magnifierBox!.x + magnifierBox!.width).toBeLessThanOrEqual(382);
  expect(magnifierBox!.y + magnifierBox!.height).toBeLessThanOrEqual(836);
  expect(
    edgePoint[0] - (magnifierBox!.x + magnifierBox!.width) >= 20 ||
      edgePoint[1] - (magnifierBox!.y + magnifierBox!.height) >= 20
  ).toBe(true);
  const paddingPixel = await page
    .locator("#vertexMagnifierCanvas")
    .evaluate((canvas) => {
      const context = canvas.getContext("2d");
      return context ? [...context.getImageData(158, 158, 1, 1).data] : [];
    });
  expect(Math.max(...paddingPixel.slice(0, 3))).toBeLessThan(60);

  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  await expect(magnifier).toBeHidden();
  await page.mouse.up();
});

// magnifier missing-image guard
test("keeps the vertex magnifier hidden when the camera image is unavailable", async ({
  page,
}) => {
  const area = polygonFixtureArea("unavailable-green", [
    [0.1, 0.1],
    [0.5, 0.1],
    [0.5, 0.4],
    [0.1, 0.4],
  ]);
  await installPolygonEditorFixture(page, [area], []);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  const magnifier = page.locator("#vertexMagnifier");
  await expect(magnifier).toHaveCount(1);
  await page.locator('[data-collection="allowedAreas"][data-edit="0"]').click();
  const start = await editorCanvasClientPoint(page, [40, 24.5]);
  await page.mouse.move(...start);
  await page.mouse.down();
  await expect(magnifier).toBeHidden();
  await page.mouse.up();
});

// fixed screen-size polygon rendering contract
test("redraws normal include and exclusion overlays at fixed screen sizes for button zoom and Fit", async ({
  page,
}) => {
  const allowedArea = polygonFixtureArea("green-normal", [
    [0.1, 0.1],
    [0.45, 0.1],
    [0.45, 0.4],
    [0.1, 0.4],
  ]);
  const excludedArea = polygonFixtureArea(
    "red-normal",
    [
      [0.55, 0.55],
      [0.9, 0.55],
      [0.9, 0.85],
      [0.55, 0.85],
    ],
    "driveway_break"
  );
  await trackEditorCanvasMetrics(page);
  await installPolygonEditorFixture(page, [allowedArea], [excludedArea], true);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await expectPolygonFixtureImage(page);
  await page.locator("#zoomOriginalBtn").click();
  const geometryBefore = await page.evaluate(
    ([key, cameraId]) =>
      JSON.stringify(
        JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId]
      ),
    [polygonDraftStorageKey, polygonFixtureCameraId] as const
  );
  const imageAssignmentsBefore = await polygonFixtureImageAssignmentCount(page);
  const oneX = await editorCanvasMetrics(page);
  expect(oneX.scale).toBeCloseTo(1, 5);
  expectNormalPolygonScreenMetrics(oneX);
  const labelScreenWidths = polygonLabelScreenWidths(oneX);
  expectPolygonLabelScreenMetrics(oneX, labelScreenWidths);

  let previousRevision = oneX.revision;
  // verify every zoom-in button repaints immediately
  for (let clickIndex = 0; clickIndex < 5; clickIndex += 1) {
    await page.locator("#zoomInBtn").click();
    const metrics = await editorCanvasMetrics(page);
    expect(metrics.revision).toBeGreaterThan(previousRevision);
    expectNormalPolygonScreenMetrics(metrics);
    previousRevision = metrics.revision;
  }
  const fourX = await editorCanvasMetrics(page);
  expect(fourX.scale).toBeCloseTo(4, 5);
  expectPolygonLabelScreenMetrics(fourX, labelScreenWidths);

  // verify every zoom-out button repaints immediately
  for (let clickIndex = 0; clickIndex < 7; clickIndex += 1) {
    await page.locator("#zoomOutBtn").click();
    const metrics = await editorCanvasMetrics(page);
    expect(metrics.revision).toBeGreaterThan(previousRevision);
    expectNormalPolygonScreenMetrics(metrics);
    previousRevision = metrics.revision;
  }
  const halfX = await editorCanvasMetrics(page);
  expect(halfX.scale).toBeCloseTo(0.5, 5);
  expectPolygonLabelScreenMetrics(halfX, labelScreenWidths);

  await page.setViewportSize({ height: 600, width: 900 });
  previousRevision = (await editorCanvasMetrics(page)).revision;
  await page.locator("#zoomFitBtn").click();
  const fitted = await editorCanvasMetrics(page);
  expect(fitted.revision).toBeGreaterThan(previousRevision);
  expect(fitted.scale).not.toBeCloseTo(0.5, 2);
  expectNormalPolygonScreenMetrics(fitted);
  expectPolygonLabelScreenMetrics(fitted, labelScreenWidths);
  expect(await polygonFixtureImageAssignmentCount(page)).toBe(
    imageAssignmentsBefore
  );
  expect(
    await page.evaluate(
      ([key, cameraId]) =>
        JSON.stringify(
          JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId]
        ),
      [polygonDraftStorageKey, polygonFixtureCameraId] as const
    )
  ).toBe(geometryBefore);
});

// fixed screen-size edit handle contract
test("keeps selected handles fixed and hides point numbers while zooming", async ({
  page,
}) => {
  const allowedArea = polygonFixtureArea("green-edit", [
    [0.1, 0.1],
    [0.5, 0.1],
    [0.5, 0.5],
    [0.1, 0.5],
  ]);
  const excludedArea = polygonFixtureArea(
    "red-reference",
    [
      [0.6, 0.6],
      [0.9, 0.6],
      [0.9, 0.85],
      [0.6, 0.85],
    ],
    "driveway_break"
  );
  await trackEditorCanvasMetrics(page);
  await installPolygonEditorFixture(page, [allowedArea], [excludedArea], true);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await expectPolygonFixtureImage(page);
  await page.locator("#zoomOriginalBtn").click();
  const geometryBefore = await page.evaluate(
    ([key, cameraId]) =>
      JSON.stringify(
        JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId]
      ),
    [polygonDraftStorageKey, polygonFixtureCameraId] as const
  );
  const imageAssignmentsBefore = await polygonFixtureImageAssignmentCount(page);
  await page.locator('[data-collection="allowedAreas"][data-edit="0"]').click();
  const firstVertex = await editorCanvasClientPoint(page, [40, 24.5]);
  await page.mouse.move(...firstVertex);
  await page.mouse.down();
  await page.mouse.up();
  const selectedOneX = await editorCanvasMetrics(page);
  const selectedLabelWidths = polygonLabelScreenWidths(selectedOneX);
  expectPolygonLabelScreenMetrics(selectedOneX, selectedLabelWidths);
  expect(
    selectedOneX.labels.filter((label) => label.text === "green-edit")
  ).toEqual([{ fillStyle: "#ffffff", text: "green-edit" }]);

  // reach four-times zoom without another pointer action
  for (let clickIndex = 0; clickIndex < 5; clickIndex += 1) {
    await page.locator("#zoomInBtn").click();
  }
  const metrics = await editorCanvasMetrics(page);
  expect(metrics.scale).toBeCloseTo(4, 5);
  expectPolygonLabelScreenMetrics(metrics, selectedLabelWidths);
  expect(metrics.labels.filter((label) => label.text === "green-edit")).toEqual(
    [{ fillStyle: "#ffffff", text: "green-edit" }]
  );
  const screenRadii = metrics.arcs.map((arc) => arc.radius * metrics.scale);
  expect(
    screenRadii.filter((radius) => Math.abs(radius - 3) < 0.001)
  ).toHaveLength(3);
  expect(
    screenRadii.filter((radius) => Math.abs(radius - 4.5) < 0.001)
  ).toHaveLength(1);
  expect(
    screenRadii.filter((radius) => Math.abs(radius - 2.5) < 0.001)
  ).toHaveLength(4);
  const handleOutlines = metrics.strokes.filter(
    (stroke) =>
      stroke.arcRadius !== null &&
      [3, 4.5].some(
        (radius) => Math.abs(stroke.arcRadius! * metrics.scale - radius) < 0.001
      )
  );
  expect(handleOutlines).toHaveLength(4);
  for (const outline of handleOutlines) {
    expect(outline.lineWidth * metrics.scale).toBeCloseTo(1, 5);
  }
  expect(metrics.numericText).toEqual([]);
  expect(await polygonFixtureImageAssignmentCount(page)).toBe(
    imageAssignmentsBefore
  );
  expect(
    await page.evaluate(
      ([key, cameraId]) =>
        JSON.stringify(
          JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId]
        ),
      [polygonDraftStorageKey, polygonFixtureCameraId] as const
    )
  ).toBe(geometryBefore);
});

// selected polygon white-only rendering contract
test("shows only the white active polygon and restores normal overlays on Done", async ({
  page,
}) => {
  const allowedArea = polygonFixtureArea("green-active", [
    [0.1, 0.1],
    [0.45, 0.1],
    [0.45, 0.4],
    [0.1, 0.4],
  ]);
  const excludedArea = polygonFixtureArea(
    "red-active",
    [
      [0.6, 0.6],
      [0.9, 0.6],
      [0.9, 0.85],
      [0.6, 0.85],
    ],
    "driveway_break"
  );
  await trackEditorCanvasMetrics(page);
  await installPolygonEditorFixture(page, [allowedArea], [excludedArea], true);

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await expectPolygonFixtureImage(page);
  await page.locator('[data-collection="allowedAreas"][data-edit="0"]').click();

  const allowedSelected = await editorCanvasMetrics(page);
  const allowedEdges = allowedSelected.strokes.filter(
    (stroke) => stroke.arcRadius === null
  );
  expect(
    allowedEdges.filter((stroke) => stroke.strokeStyle === "#22c55e")
  ).toHaveLength(0);
  expect(
    allowedEdges.filter((stroke) => stroke.strokeStyle === "#ffffff")
  ).toHaveLength(1);
  expect(
    allowedEdges.filter((stroke) => stroke.strokeStyle === "#ef4444")
  ).toHaveLength(1);
  const allowedPolygonFills = allowedSelected.fills.filter(
    (fill) => fill.arcRadius === null
  );
  expect(
    allowedPolygonFills.filter(
      (fill) => fill.fillStyle === "rgba(34, 197, 94, 0.25)"
    )
  ).toHaveLength(0);
  expect(
    allowedPolygonFills.filter(
      (fill) => fill.fillStyle === "rgba(255, 255, 255, 0.25)"
    )
  ).toHaveLength(1);
  expect(
    allowedSelected.labels.filter((label) => label.text === "green-active")
  ).toEqual([{ fillStyle: "#ffffff", text: "green-active" }]);
  expect(
    allowedSelected.labels.filter((label) => label.text === "red-active")
  ).toEqual([{ fillStyle: "#ef4444", text: "red-active" }]);
  expect(allowedSelected.numericText).toEqual([]);

  const allowedVertex = await editorCanvasClientPoint(page, [40, 24.5]);
  await page.mouse.move(...allowedVertex);
  await page.mouse.down();
  await expect(page.locator("#vertexMagnifier")).toBeVisible();
  const allowedMagnifier = await editorCanvasMetrics(page);
  const allowedMagnifierColors = allowedMagnifier.magnifierStrokes.map(
    (stroke) => stroke.strokeStyle
  );
  expect(allowedMagnifierColors).not.toContain("#22c55e");
  expect(allowedMagnifierColors).toContain("#ef4444");
  expect(
    allowedMagnifierColors.filter((color) => color === "#ffffff").length
  ).toBeGreaterThanOrEqual(2);
  await page.mouse.up();

  await page.locator("#doneEditBtn").click();
  const normal = await editorCanvasMetrics(page);
  const normalEdges = normal.strokes.filter(
    (stroke) => stroke.arcRadius === null
  );
  expect(
    normalEdges.filter((stroke) => stroke.strokeStyle === "#22c55e")
  ).toHaveLength(1);
  expect(
    normalEdges.filter((stroke) => stroke.strokeStyle === "#ef4444")
  ).toHaveLength(1);
  expect(
    normalEdges.filter((stroke) => stroke.strokeStyle === "#ffffff")
  ).toHaveLength(0);
  expect(
    normal.labels.filter((label) => label.text === "green-active")
  ).toEqual([{ fillStyle: "#22c55e", text: "green-active" }]);

  await page
    .locator('[data-collection="excludedAreas"][data-edit="0"]')
    .click();
  const excludedSelected = await editorCanvasMetrics(page);
  const excludedEdges = excludedSelected.strokes.filter(
    (stroke) => stroke.arcRadius === null
  );
  expect(
    excludedEdges.filter((stroke) => stroke.strokeStyle === "#ef4444")
  ).toHaveLength(0);
  expect(
    excludedEdges.filter((stroke) => stroke.strokeStyle === "#ffffff")
  ).toHaveLength(1);
  expect(
    excludedEdges.filter((stroke) => stroke.strokeStyle === "#22c55e")
  ).toHaveLength(1);
  expect(
    excludedSelected.labels.filter((label) => label.text === "red-active")
  ).toEqual([{ fillStyle: "#ffffff", text: "red-active" }]);
  expect(
    excludedSelected.labels.filter((label) => label.text === "green-active")
  ).toEqual([{ fillStyle: "#22c55e", text: "green-active" }]);

  const excludedVertex = await editorCanvasClientPoint(page, [240, 147]);
  await page.mouse.move(...excludedVertex);
  await page.mouse.down();
  await expect(page.locator("#vertexMagnifier")).toBeVisible();
  const excludedMagnifier = await editorCanvasMetrics(page);
  const excludedMagnifierColors = excludedMagnifier.magnifierStrokes.map(
    (stroke) => stroke.strokeStyle
  );
  expect(excludedMagnifierColors).not.toContain("#ef4444");
  expect(excludedMagnifierColors).toContain("#22c55e");
  expect(
    excludedMagnifierColors.filter((color) => color === "#ffffff").length
  ).toBeGreaterThanOrEqual(2);
  await page.mouse.up();
  await page.locator("#doneEditBtn").click();
  const restored = await editorCanvasMetrics(page);
  expect(
    restored.strokes.filter(
      (stroke) => stroke.arcRadius === null && stroke.strokeStyle === "#ef4444"
    )
  ).toHaveLength(1);
});

// fixed screen-size pinch rendering contract
test("redraws fixed-size overlays during a mobile pinch", async ({
  browser,
}) => {
  const context = await browser.newContext({
    baseURL: "http://127.0.0.1:4040",
    hasTouch: true,
    isMobile: true,
    viewport: { height: 844, width: 390 },
  });
  const page = await context.newPage();
  const allowedArea = polygonFixtureArea("green-pinch", [
    [0.1, 0.1],
    [0.45, 0.1],
    [0.45, 0.4],
    [0.1, 0.4],
  ]);
  const excludedArea = polygonFixtureArea(
    "red-pinch",
    [
      [0.55, 0.55],
      [0.9, 0.55],
      [0.9, 0.85],
      [0.55, 0.85],
    ],
    "driveway_break"
  );
  await trackEditorCanvasMetrics(page);
  await installPolygonEditorFixture(page, [allowedArea], [excludedArea], true);

  try {
    await page.goto("/dev/camera-detection/editor", {
      waitUntil: "domcontentloaded",
    });
    await expectPolygonFixtureImage(page);
    const before = await editorCanvasMetrics(page);
    expectNormalPolygonScreenMetrics(before);
    const labelScreenWidths = polygonLabelScreenWidths(before);
    expectPolygonLabelScreenMetrics(before, labelScreenWidths);
    const geometryBefore = await page.evaluate(
      ([key, cameraId]) =>
        JSON.stringify(
          JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId]
        ),
      [polygonDraftStorageKey, polygonFixtureCameraId] as const
    );
    const imageAssignmentsBefore =
      await polygonFixtureImageAssignmentCount(page);
    const canvas = page.locator("#canvas");
    await canvas.scrollIntoViewIfNeeded();
    const canvasBox = await canvas.boundingBox();
    expect(canvasBox).not.toBeNull();
    const centerX = canvasBox!.x + canvasBox!.width / 2;
    const centerY = canvasBox!.y + canvasBox!.height / 2;
    const cdp = await context.newCDPSession(page);
    await cdp.send("Input.dispatchTouchEvent", {
      touchPoints: [
        { id: 1, x: centerX - 30, y: centerY },
        { id: 2, x: centerX + 30, y: centerY },
      ],
      type: "touchStart",
    });
    await cdp.send("Input.dispatchTouchEvent", {
      touchPoints: [
        { id: 1, x: centerX - 80, y: centerY },
        { id: 2, x: centerX + 80, y: centerY },
      ],
      type: "touchMove",
    });
    await cdp.send("Input.dispatchTouchEvent", {
      touchPoints: [],
      type: "touchEnd",
    });
    const after = await editorCanvasMetrics(page);
    expect(after.scale).toBeGreaterThan(before.scale);
    expect(after.revision).toBeGreaterThan(before.revision);
    expectNormalPolygonScreenMetrics(after);
    expectPolygonLabelScreenMetrics(after, labelScreenWidths);
    expect(await polygonFixtureImageAssignmentCount(page)).toBe(
      imageAssignmentsBefore
    );
    expect(
      await page.evaluate(
        ([key, cameraId]) =>
          JSON.stringify(
            JSON.parse(localStorage.getItem(key) || "{}").annotations[cameraId]
          ),
        [polygonDraftStorageKey, polygonFixtureCameraId] as const
      )
    ).toBe(geometryBefore);
  } finally {
    await context.close();
  }
});

// saved camera geometry contract
test("keeps unvisited saved frame sizes when another camera is active", async ({
  page,
}) => {
  await installDebuggerFixtures(page, [], []);
  const savedPayloads: Array<{
    cameras: Record<string, { frameSize: { height: number; width: number } }>;
  }> = [];
  await page.route("https://images.wsdot.wa.gov/**", (route) => route.abort());
  await page.route(
    "**/api/admin/camera-detection/save-annotations",
    async (route) => {
      savedPayloads.push(route.request().postDataJSON());
      await route.fulfill({
        body: JSON.stringify({ ok: true }),
        contentType: "application/json",
        status: 200,
      });
    }
  );

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await page.locator("#camera").selectOption("9164");
  await expect(page.locator("#camera")).toHaveValue("9164");
  await page.getByRole("button", { name: "Save", exact: true }).click();

  await expect.poll(() => savedPayloads.length).toBe(1);
  expect(savedPayloads[0].cameras["9172"].frameSize).toEqual({
    height: 352,
    width: 480,
  });
  expect(savedPayloads[0].cameras["9173"].frameSize).toEqual({
    height: 352,
    width: 480,
  });
  expect(savedPayloads[0].cameras["9175"].frameSize).toEqual({
    height: 360,
    width: 480,
  });
});

// stale image ownership contract
test("does not assign an earlier camera image size to a rapid selection", async ({
  page,
}) => {
  await installDebuggerFixtures(page, [], []);
  const savedPayloads: Array<{
    cameras: Record<string, { frameSize: { height: number; width: number } }>;
  }> = [];
  await page.addInitScript(() => {
    const NativeImage = window.Image;
    const trackedImages: HTMLImageElement[] = [];
    const TrackingImage = function (width?: number, height?: number) {
      const image = new NativeImage(width, height);
      trackedImages.push(image);
      return image;
    } as unknown as typeof Image;
    TrackingImage.prototype = NativeImage.prototype;
    window.Image = TrackingImage;
    (
      window as typeof window & { __cameraDebuggerImages?: HTMLImageElement[] }
    ).__cameraDebuggerImages = trackedImages;
  });
  await page.route("https://images.wsdot.wa.gov/**", (route) => route.abort());
  await page.route(
    "**/api/admin/camera-detection/save-annotations",
    async (route) => {
      savedPayloads.push(route.request().postDataJSON());
      await route.fulfill({
        body: JSON.stringify({ ok: true }),
        contentType: "application/json",
        status: 200,
      });
    }
  );

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await expect
    .poll(() =>
      page.evaluate(
        () =>
          (
            window as typeof window & {
              __cameraDebuggerImages?: HTMLImageElement[];
            }
          ).__cameraDebuggerImages?.length ?? 0
      )
    )
    .toBeGreaterThan(0);
  await page.evaluate(() => {
    const images = (
      window as typeof window & {
        __cameraDebuggerImages?: HTMLImageElement[];
        __staleCameraDebuggerImage?: HTMLImageElement;
      }
    ).__cameraDebuggerImages;
    // initial editor image guard
    if (!images?.length) {
      throw new Error("Editor image was not requested");
    }
    (
      window as typeof window & {
        __staleCameraDebuggerImage?: HTMLImageElement;
      }
    ).__staleCameraDebuggerImage = images.at(-1);
  });
  await page.locator("#camera").selectOption("9172");
  await page.evaluate(() => {
    const staleImage = (
      window as typeof window & {
        __staleCameraDebuggerImage?: HTMLImageElement;
      }
    ).__staleCameraDebuggerImage;
    // stale image guard
    if (!staleImage) {
      throw new Error("Stale editor image was not retained");
    }
    Object.defineProperties(staleImage, {
      naturalHeight: { configurable: true, value: 111 },
      naturalWidth: { configurable: true, value: 222 },
    });
    staleImage.dispatchEvent(new Event("load"));
  });
  await page.getByRole("button", { name: "Save", exact: true }).click();

  await expect.poll(() => savedPayloads.length).toBe(1);
  expect(savedPayloads[0].cameras["9172"].frameSize).toEqual({
    height: 352,
    width: 480,
  });
});

// saved preprocessing preview contract
test("previews the exact source and saved-polygon crop in the editor", async ({
  page,
}) => {
  await page.setViewportSize({ height: 520, width: 900 });
  await installDebuggerFixtures(page, [], []);
  const requests: Array<{ authorization: string | null; body: unknown }> = [];
  const imageBase64 =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
  await page.route(
    "**/api/admin/camera-detection/crop-preview",
    async (route) => {
      requests.push({
        authorization: route.request().headers().authorization ?? null,
        body: route.request().postDataJSON(),
      });
      await route.fulfill({
        body: JSON.stringify({
          annotationDigest: "saved-digest",
          cameraId: "9048",
          prepared: {
            height: 120,
            imageBase64,
            laneIds: ["anacortes_holding_lane_1", "anacortes_holding_lane_2"],
            rotationDegrees: 0,
            sections: [
              {
                laneIds: ["anacortes_holding_lane_1"],
                packedBounds: [0, 0, 130, 60],
                rotationDegrees: 4.5,
                sourceBounds: [5, 10, 120, 50],
              },
              {
                laneIds: ["anacortes_holding_lane_2"],
                packedBounds: [130, 0, 260, 60],
                rotationDegrees: -7,
                sourceBounds: [200, 20, 300, 90],
              },
            ],
            sourceHeight: 245,
            sourceWidth: 400,
            width: 260,
          },
          savedConfigJson: JSON.stringify(cameraDetectionAreas.cameras["9048"]),
          source: { contentType: "image/png", imageBase64 },
        }),
        contentType: "application/json",
        status: 200,
      });
    }
  );
  await page.addInitScript(
    ({ key, token }) => sessionStorage.setItem(key, token),
    { key: CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, token: "owner-preview-token" }
  );

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await page.getByRole("button", { name: "Crop preview" }).click();

  await expect(page.locator("#cropPreviewPanel")).toBeVisible();
  await expect(page.locator("#cropPreviewMeta")).toContainText(
    "anacortes_holding_lane_1"
  );
  await expect(page.locator("#cropPreviewSourceCaption")).toContainText(
    "400×245"
  );
  await expect(page.locator("#cropPreviewPreparedCaption")).toContainText(
    "260×120"
  );
  await expect(page.locator("#cropPreviewPreparedCaption")).toContainText(
    "2 packed sections"
  );
  await expect(page.locator("#cropPreviewPreparedCaption")).toContainText(
    "source [5,10→120,50)"
  );
  await expect(page.locator("#cropPreviewPreparedCaption")).toContainText(
    "rotation -7°"
  );
  await expect(page.locator("#cropPreviewWarning")).toContainText(
    "Saved polygons match"
  );
  await expect(page.locator("#detectionStatus")).toContainText(
    "No detector or model inference"
  );
  expect(await rootScrollState(page)).toEqual({
    bodyOverflow: 0,
    documentOverflow: 0,
    windowScrollX: 0,
    windowScrollY: 0,
  });
  const previewLayout = await page
    .locator("#cropPreviewPanel")
    .evaluate((panel) => {
      const section = panel.closest("section")!;
      const panelRect = panel.getBoundingClientRect();
      const sectionRect = section.getBoundingClientRect();
      panel.scrollTop = 60;
      return {
        bottom: panelRect.bottom,
        clientHeight: panel.clientHeight,
        overflowY: getComputedStyle(panel).overflowY,
        scrollHeight: panel.scrollHeight,
        scrollTop: panel.scrollTop,
        workspaceBottom: sectionRect.bottom,
      };
    });
  expect(previewLayout.bottom).toBeLessThanOrEqual(
    previewLayout.workspaceBottom
  );
  expect(previewLayout.scrollHeight).toBeGreaterThan(
    previewLayout.clientHeight
  );
  expect(previewLayout.scrollTop).toBeGreaterThan(0);
  expect(previewLayout.overflowY).toBe("auto");
  expect(requests).toEqual([
    {
      authorization: "Bearer owner-preview-token",
      body: { cameraId: "9048" },
    },
  ]);
});

// saved geometry error contract
test("shows a crop-preview geometry mismatch for the selected camera", async ({
  page,
}) => {
  await installDebuggerFixtures(page, [], []);
  await page.route(
    "**/api/admin/camera-detection/crop-preview",
    async (route) => {
      await route.fulfill({
        body: JSON.stringify({
          error:
            "Camera 9172 saved frameSize 400x137 does not match source 480x352",
        }),
        contentType: "application/json",
        status: 422,
      });
    }
  );
  await page.addInitScript(
    ({ key, token }) => sessionStorage.setItem(key, token),
    { key: CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, token: "owner-preview-token" }
  );

  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await page.locator("#camera").selectOption("9172");
  await page.getByRole("button", { name: "Crop preview" }).click();

  await expect(page.locator("#cropPreviewPanel")).toBeHidden();
  await expect(page.locator("#detectionStatus")).toContainText(
    "Camera 9172 saved frameSize 400x137 does not match source 480x352"
  );
});

// capture workspace recovery without mutation replay
test("restores capture inputs after a 401 without starting a second run", async ({
  page,
}) => {
  await installDebuggerFixtures(page, [], []);
  await page.addInitScript(
    ([key, token]) => {
      // preserve a token issued by the bridge
      if (!sessionStorage.getItem(key)) {
        sessionStorage.setItem(key, token);
      }
    },
    [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, "stale-capture-token"] as const
  );
  const bridge = await installDebuggerRecoveryBridge(
    page,
    "capture",
    "renewed-capture-token"
  );
  const startRequests: Array<{
    authorization: string | null;
    body: CaptureRunRequest & { sessionId?: string };
  }> = [];
  await page.route(
    "**/api/admin/camera-detection/capture-runs",
    async (route) => {
      startRequests.push({
        authorization: route.request().headers().authorization ?? null,
        body: route.request().postDataJSON(),
      });
      await route.fulfill({
        body: JSON.stringify({ error: "unauthorized" }),
        contentType: "application/json",
        status: 401,
      });
    }
  );

  await page.goto("/dev/camera-detection/capture?keep=yes#capture", {
    waitUntil: "domcontentloaded",
  });
  await page.locator("#captureImageLimit").fill("12");
  await page.locator("#captureTimeLimit").fill("30");
  await page
    .locator("#capturePanel")
    .getByRole("button", { name: "Clear", exact: true })
    .click();
  const firstCamera = page.locator("#captureCameraList input").first();
  const firstCameraId = await firstCamera.inputValue();
  await firstCamera.check();
  await page.locator("#captureSessionId").fill("recovery-capture");
  await page.getByRole("button", { name: "Start capture run" }).click();

  await expect.poll(() => startRequests.length).toBe(1);
  await expect.poll(() => bridge.requestUrls.length).toBe(1);
  await expect(page).toHaveURL(
    /\/dev\/camera-detection\/capture\?keep=yes#capture$/
  );
  await expect(page.locator("#captureImageLimit")).toHaveValue("12");
  await expect(page.locator("#captureTimeLimit")).toHaveValue("30");
  await expect(page.locator("#captureInterval")).toHaveValue("2.5");
  await expect(page.locator("#captureSessionId")).toHaveValue(
    "recovery-capture"
  );
  await expect(
    page.locator(`#captureCameraList input[value="${firstCameraId}"]`)
  ).toBeChecked();
  await expect(page.locator("#captureRunStatus")).toContainText(/restored/i);
  await expect(page.locator("#captureRunStatus")).toContainText(/not retried/i);
  await page.waitForTimeout(150);
  expect(startRequests).toHaveLength(1);
  expect(startRequests[0]).toEqual({
    authorization: "Bearer stale-capture-token",
    body: {
      cameraIds: [firstCameraId],
      durationSeconds: 1_800,
      imageLimit: 12,
      intervalSeconds: 150,
      sessionId: "recovery-capture",
    },
  });
  const recovery = await capturedRecoveryContext(page, bridge);
  expect(recovery).toMatchObject({
    mode: "capture",
    returnPath: "/dev/camera-detection/capture?keep=yes#capture",
    version: 1,
  });
  expect(recovery?.pendingSave).toBeUndefined();
  expect(recovery?.workspace).toEqual(expect.any(Object));
});

// non-canvas tools keep long content in their own section scroller
for (const mode of ["ai", "capture"] as const) {
  test(`keeps the compact ${mode} page inside the browser viewport`, async ({
    page,
  }) => {
    await page.setViewportSize({ height: 390, width: 740 });
    await installDebuggerFixtures(page, [], []);
    // ai history requires the owner read fixture
    if (mode === "ai") {
      await page.addInitScript(
        ({ key, token }) => sessionStorage.setItem(key, token),
        { key: CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, token: "layout-ai-token" }
      );
      await page.route("**/api/admin/camera-detection/ai**", async (route) => {
        await route.fulfill({
          body: JSON.stringify({
            activeRunId: null,
            automaticEnabled: false,
            configured: true,
            detail: "Layout fixture ready.",
            error: null,
            generation: "layout-fixture",
            missingConfiguration: [],
            model: "fixture-model",
            nextCursor: null,
            runs: [],
            storageAvailable: true,
            storageBytes: 0,
            storageLimitBytes: 2_147_483_648,
          }),
          contentType: "application/json",
          status: 200,
        });
      });
    }

    await page.goto(`/dev/camera-detection/${mode}`, {
      waitUntil: "domcontentloaded",
    });
    await expect(page.locator("body")).toHaveAttribute("data-tool-mode", mode);
    if (mode === "ai") {
      await expect(page.locator("#aiStatus")).toContainText(
        "Ready for an immediate"
      );
    } else {
      await expect(page.locator("#captureRunStatus")).toContainText(
        "No capture"
      );
    }
    expect(await rootScrollState(page)).toEqual({
      bodyOverflow: 0,
      documentOverflow: 0,
      windowScrollX: 0,
      windowScrollY: 0,
    });
    const sectionState = await page
      .locator("#cameraPanel")
      .evaluate((section) => {
        const rect = section.getBoundingClientRect();
        section.scrollTop = 80;
        return {
          bottom: rect.bottom,
          clientHeight: section.clientHeight,
          overflowY: getComputedStyle(section).overflowY,
          scrollHeight: section.scrollHeight,
          scrollTop: section.scrollTop,
          top: rect.top,
          viewportHeight: window.innerHeight,
        };
      });
    expect(sectionState.top).toBeGreaterThanOrEqual(0);
    expect(sectionState.bottom).toBeLessThanOrEqual(
      sectionState.viewportHeight
    );
    expect(sectionState.scrollHeight).toBeGreaterThan(
      sectionState.clientHeight
    );
    expect(sectionState.scrollTop).toBeGreaterThan(0);
    expect(sectionState.overflowY).toBe("auto");
    expect(await rootScrollState(page)).toMatchObject({
      documentOverflow: 0,
      windowScrollY: 0,
    });
  });
}

// isolated ai diagnostics contract
test("shows persistent AI evidence, resets it, and starts one immediate run", async ({
  page,
}) => {
  const imageBase64 =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
  const artifacts: Record<
    string,
    { body: Buffer | string; contentType: string }
  > = {
    prepared: {
      body: Buffer.from(imageBase64, "base64"),
      contentType: "image/png",
    },
    request: {
      body: JSON.stringify({
        input: [{ cameraId: "9164", image: "prepared" }],
        prompt: "Return only the required camera and lane properties.",
        schema: { additionalProperties: false },
      }),
      contentType: "application/json",
    },
    response: {
      body: JSON.stringify({ sanitized: true, token: "[redacted]" }),
      contentType: "application/json",
    },
    source: {
      body: Buffer.from(imageBase64, "base64"),
      contentType: "image/png",
    },
  };
  let reset = false;
  let runStarted = false;
  const resetRequests: unknown[] = [];
  const startRequests: unknown[] = [];
  const authorizationHeaders: Array<string | null> = [];
  const summary = {
    attemptCount: 1,
    completedAt: 1_782_345_601_000,
    error: null,
    generation: "generation-1",
    imageCount: 1,
    runId: "run-1",
    startedAt: 1_782_345_600_000,
    status: "completed",
  };
  const runDetail = {
    ...summary,
    attempts: [
      {
        attemptId: "attempt-1",
        cameraIds: ["9164"],
        error: null,
        httpStatus: 200,
        kind: "initial",
        request: {
          artifactId: "request",
          contentType: "application/json",
          kind: "request",
          sha256: "request-sha",
          size: 123,
        },
        response: {
          artifactId: "response",
          contentType: "application/json",
          kind: "response",
          sha256: "response-sha",
          size: 42,
        },
        resultsJson:
          '{"cameraId":"9164","lanes":[{"laneId":"lane-1","occupancyState":"high"}],"hostile":"<img src=x onerror=window.__aiInjected=true>"}',
        status: "completed",
      },
    ],
    images: [
      {
        cameraId: "9164",
        disposition: "submitted",
        error: null,
        height: 120,
        laneIds: ["lane-1"],
        prepared: {
          artifactId: "prepared",
          contentType: "image/png",
          kind: "prepared",
          sha256: "prepared-sha",
          size: 68,
        },
        rotationDegrees: 0,
        sections: [
          {
            laneIds: ["lane-1"],
            packedBounds: [0, 0, 100, 62],
            rotationDegrees: -9,
            sourceBounds: [10, 20, 90, 50],
          },
          {
            laneIds: ["lane-1"],
            packedBounds: [100, 0, 220, 62],
            rotationDegrees: 90,
            sourceBounds: [210, 30, 270, 130],
          },
        ],
        source: {
          artifactId: "source",
          contentType: "image/png",
          kind: "source",
          sha256: "source-sha",
          size: 68,
        },
        sourceHeight: 245,
        sourceWidth: 400,
        width: 220,
      },
    ],
    stateJson:
      '{"physicalLanes":{"mukilteo-lane-1":{"occupancyState":"high","passing":false}}}',
  };
  await page.route("**/api/admin/camera-detection/ai**", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    authorizationHeaders.push(request.headers().authorization ?? null);
    const artifactMatch = url.pathname.match(/\/artifacts\/([^/]+)$/);
    // artifact response branch
    if (artifactMatch) {
      const artifact = artifacts[artifactMatch[1]];
      await route.fulfill({
        body: artifact.body,
        contentType: artifact.contentType,
        status: 200,
      });
      return;
    }
    // run detail branch
    if (request.method() === "GET" && url.pathname.endsWith("/runs/run-1")) {
      await route.fulfill({
        body: JSON.stringify(runDetail),
        contentType: "application/json",
        status: 200,
      });
      return;
    }
    // new run detail branch
    if (request.method() === "GET" && url.pathname.endsWith("/runs/run-2")) {
      await route.fulfill({
        body: JSON.stringify({
          ...runDetail,
          attempts: [],
          completedAt: null,
          images: [],
          runId: "run-2",
          stateJson: null,
          status: "running",
        }),
        contentType: "application/json",
        status: 200,
      });
      return;
    }
    // reset branch
    if (request.method() === "POST" && url.pathname.endsWith("/ai/reset")) {
      resetRequests.push(request.postDataJSON());
      reset = true;
      runStarted = false;
      await route.fulfill({
        body: JSON.stringify({ ok: true }),
        contentType: "application/json",
        status: 200,
      });
      return;
    }
    // start branch
    if (request.method() === "POST" && url.pathname.endsWith("/ai/runs")) {
      startRequests.push(request.postDataJSON());
      runStarted = true;
      await route.fulfill({
        body: JSON.stringify({ runId: "run-2" }),
        contentType: "application/json",
        status: 202,
      });
      return;
    }
    const status = {
      activeRunId: runStarted ? "run-2" : null,
      automaticEnabled: false,
      configured: true,
      detail: "Manual diagnostics are ready.",
      error: null,
      generation: reset ? "generation-2" : "generation-1",
      missingConfiguration: [],
      model: "configured-model",
      nextCursor: null,
      runs: reset || runStarted ? [] : [summary],
      storageAvailable: true,
      storageBytes: reset ? 0 : 4096,
      storageLimitBytes: 2_147_483_648,
    };
    await route.fulfill({
      body: JSON.stringify(status),
      contentType: "application/json",
      status: 200,
    });
  });
  await page.addInitScript(
    ({ key, token }) => sessionStorage.setItem(key, token),
    { key: CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, token: "owner-ai-token" }
  );

  await page.goto("/dev/camera-detection/ai", {
    waitUntil: "domcontentloaded",
  });

  await expect(page.locator("body")).toHaveAttribute("data-tool-mode", "ai");
  await expect(page.locator(".route-switcher a")).toHaveText([
    "Editor",
    "AI",
    "Benchmarks",
    "Capture",
  ]);
  await expect(page.locator("#aiRunDetail")).toContainText(
    "Exact prompt, schema, and image mapping"
  );
  await expect(page.locator("#aiRunDetail")).toContainText(
    "Return only the required camera and lane properties."
  );
  await expect(page.locator("#aiRunDetail")).toContainText(
    "Sanitized provider response"
  );
  await expect(page.locator("#aiRunDetail")).toContainText("mukilteo-lane-1");
  await expect(page.locator("#aiRunDetail")).toContainText("2 packed sections");
  await expect(page.locator("#aiRunDetail")).toContainText(
    "packed [100,0→220,62)"
  );
  await expect(page.locator("#aiRunDetail")).toContainText("rotation 90°");
  await expect(page.locator("#aiRunDetail img")).toHaveCount(2);
  await expect(page.locator(".ai-image-grid > .ai-image-artifact")).toHaveCount(
    2
  );
  await expect(page.locator(".ai-image-artifact img")).toHaveCount(2);
  await expect(page.locator(".ai-image-artifact a[download]")).toHaveCount(2);
  expect(
    await page.evaluate(
      () => (window as typeof window & { __aiInjected?: boolean }).__aiInjected
    )
  ).toBeUndefined();
  expect(
    authorizationHeaders.every((header) => header === "Bearer owner-ai-token")
  ).toBe(true);

  await page.getByRole("button", { name: "Reset history" }).click();
  await page
    .locator("#resetAiHistoryConfirmation")
    .fill("CONFIRM reset-camera-ai-history camera-ai-history:local");
  await page
    .locator("#resetAiHistoryDialog")
    .getByRole("button", { name: "Reset history" })
    .click();
  await expect(page.locator("#aiRuns")).toContainText("No diagnostic runs");
  expect(resetRequests).toEqual([
    {
      action: "reset-camera-ai-history",
      confirmation: "CONFIRM reset-camera-ai-history camera-ai-history:local",
      target: "camera-ai-history:local",
    },
  ]);

  await page.getByRole("button", { name: "Run diagnostic" }).click();
  await expect(
    page.getByRole("button", { name: "Run diagnostic" })
  ).toBeDisabled();
  await expect(page.locator("#aiStatus")).toContainText("Timing and backoff");
  expect(startRequests).toEqual([{}]);
});

// private ai authorization recovery contract
test("refreshes an expired owner token once for AI history", async ({
  page,
}) => {
  const authorizationHeaders: Array<string | null> = [];
  let statusCalls = 0;
  await page.route("**/api/admin/camera-detection/ai?*", async (route) => {
    statusCalls += 1;
    authorizationHeaders.push(route.request().headers().authorization ?? null);
    // first expired token branch
    if (statusCalls === 1) {
      await route.fulfill({
        body: JSON.stringify({ error: "unauthorized" }),
        contentType: "application/json",
        status: 401,
      });
      return;
    }
    await route.fulfill({
      body: JSON.stringify({
        activeRunId: null,
        automaticEnabled: false,
        configured: true,
        detail: "Manual diagnostics are ready.",
        error: null,
        generation: "generation-1",
        missingConfiguration: [],
        model: "configured-model",
        nextCursor: null,
        runs: [],
        storageAvailable: true,
        storageBytes: 0,
        storageLimitBytes: 1024,
      }),
      contentType: "application/json",
      status: 200,
    });
  });
  const bridge = await installDebuggerRecoveryBridge(
    page,
    "ai",
    "renewed-ai-token"
  );
  await page.goto("/dev/camera-detection/editor", {
    waitUntil: "domcontentloaded",
  });
  await page.evaluate(
    ([key, token]) => sessionStorage.setItem(key, token),
    [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, "stale-ai-token"]
  );
  await page.goto("/dev/camera-detection/ai?keep=yes#history", {
    waitUntil: "domcontentloaded",
  });

  await expect(page).toHaveURL(
    /\/dev\/camera-detection\/ai\?keep=yes#history$/
  );
  await expect(page.locator("#aiStatus")).toContainText(
    "Ready for an immediate isolated run"
  );
  expect(authorizationHeaders).toEqual([
    "Bearer stale-ai-token",
    "Bearer renewed-ai-token",
  ]);
  expect(bridge.requestUrls).toHaveLength(1);
  const recovery = await capturedRecoveryContext(page, bridge);
  expect(recovery).toMatchObject({
    mode: "ai",
    returnPath: "/dev/camera-detection/ai?keep=yes#history",
    version: 1,
  });
  expect(recovery?.pendingSave).toBeUndefined();
  expect(
    await page.evaluate(
      (key) => sessionStorage.getItem(key),
      CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY
    )
  ).toBeNull();
});

// paid ai action non-replay boundaries
for (const action of ["start", "reset"] as const) {
  test(`restores AI history without replaying an expired ${action} action`, async ({
    page,
  }) => {
    const actionRequests: Array<{
      authorization: string | null;
      body: unknown;
    }> = [];
    const historyAuthorization: Array<string | null> = [];
    await page.route("**/api/admin/camera-detection/ai**", async (route) => {
      const request = route.request();
      const url = new URL(request.url());
      // paid action branch
      if (request.method() === "POST") {
        actionRequests.push({
          authorization: request.headers().authorization ?? null,
          body: request.postDataJSON(),
        });
        await route.fulfill({
          body: JSON.stringify({ error: "unauthorized" }),
          contentType: "application/json",
          status: 401,
        });
        return;
      }
      historyAuthorization.push(request.headers().authorization ?? null);
      await route.fulfill({
        body: JSON.stringify({
          activeRunId: null,
          automaticEnabled: false,
          configured: true,
          detail: "Manual diagnostics are ready.",
          error: null,
          generation: "generation-recovery",
          missingConfiguration: [],
          model: "configured-model",
          nextCursor: null,
          runs: [],
          storageAvailable: true,
          storageBytes: 0,
          storageLimitBytes: 1024,
        }),
        contentType: "application/json",
        status: 200,
      });
      expect(url.pathname).toBe("/api/admin/camera-detection/ai");
    });
    await page.addInitScript(
      ([key, token]) => {
        // preserve a token issued by the bridge
        if (!sessionStorage.getItem(key)) {
          sessionStorage.setItem(key, token);
        }
      },
      [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, `stale-ai-${action}-token`] as const
    );
    const bridge = await installDebuggerRecoveryBridge(
      page,
      "ai",
      `renewed-ai-${action}-token`
    );

    await page.goto(`/dev/camera-detection/ai?keep=${action}#action`, {
      waitUntil: "domcontentloaded",
    });
    await expect(page.locator("#aiStatus")).toContainText(
      "Ready for an immediate isolated run"
    );
    // select the paid action
    if (action === "start") {
      await page.getByRole("button", { name: "Run diagnostic" }).click();
    } else {
      await page.getByRole("button", { name: "Reset history" }).click();
      await page
        .locator("#resetAiHistoryConfirmation")
        .fill("CONFIRM reset-camera-ai-history camera-ai-history:local");
      await page
        .locator("#resetAiHistoryDialog")
        .getByRole("button", { name: "Reset history" })
        .click();
    }

    await expect.poll(() => actionRequests.length).toBe(1);
    await expect.poll(() => bridge.requestUrls.length).toBe(1);
    await expect(page).toHaveURL(
      new RegExp(`/dev/camera-detection/ai\\?keep=${action}#action$`)
    );
    await expect(page.locator("#aiStatus")).toContainText(/restored/i);
    await expect(page.locator("#aiStatus")).toContainText(/try it again/i);
    await page.waitForTimeout(150);
    expect(actionRequests).toHaveLength(1);
    expect(actionRequests[0].authorization).toBe(
      `Bearer stale-ai-${action}-token`
    );
    expect(historyAuthorization).toContain(`Bearer renewed-ai-${action}-token`);
    const recovery = await capturedRecoveryContext(page, bridge);
    expect(recovery).toMatchObject({
      mode: "ai",
      returnPath: `/dev/camera-detection/ai?keep=${action}#action`,
      version: 1,
    });
    expect(recovery?.pendingSave).toBeUndefined();
  });
}

// private ai owner denial boundary
test("does not refresh AI history after an owner denial", async ({ page }) => {
  await page.route("**/api/admin/camera-detection/ai?*", async (route) => {
    await route.fulfill({
      body: JSON.stringify({ error: "Administrator access required" }),
      contentType: "application/json",
      status: 403,
    });
  });
  await page.addInitScript(
    ({ key, token }) => sessionStorage.setItem(key, token),
    { key: CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, token: "non-owner-token" }
  );

  await page.goto("/dev/camera-detection/ai", {
    waitUntil: "domcontentloaded",
  });

  await expect(page).toHaveURL(/\/dev\/camera-detection\/ai$/);
  await expect(page.locator("#aiStatus")).toContainText(
    "Administrator access required"
  );
  expect(
    await page.evaluate(
      (key) => sessionStorage.getItem(key),
      CAMERA_DETECTION_DEBUGGER_TOKEN_KEY
    )
  ).toBe("non-owner-token");
  expect(
    await page.evaluate(
      (key) => sessionStorage.getItem(key),
      CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY
    )
  ).toBeNull();
});

// benchmark polygon visibility contract
test("blinks only the active polygon border while labeling", async ({
  page,
}) => {
  await page.clock.install({ time: new Date("2026-08-14T12:00:00-07:00") });
  await trackLabelingCanvasOutput(page);
  await installDebuggerFixtures(page, [], []);

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
  await page.getByRole("button", { name: "Tests" }).click();
  await page
    .locator("#benchmarkFrame")
    .selectOption("test-mukilteo-holding-001");
  await expect(page.locator(".benchmark-target-label")).toHaveCount(0);
  await expect(page.locator("#benchmarkTargetMeta")).not.toContainText(
    /left in (image|set)/i
  );
  await expect(page.locator("#benchmarkTargetName")).toHaveText("Lane 7");
  await expect(page.locator("#benchmarkTargetMeta")).not.toContainText(
    /unlabeled|holding_lane/i
  );
  await expect(page.locator("#benchmarkLabeler")).not.toContainText(
    "mukilteo_mukilteo_holding_holding_lane_7"
  );
  const stateSegments = page.getByRole("group", { name: "Occupancy label" });
  await expect(stateSegments.getByRole("button")).toHaveCount(4);
  await expect(
    stateSegments.getByRole("button", { name: "Sparse" })
  ).toHaveCount(1);
  await expect(
    stateSegments.getByRole("button", { name: "Crowded" })
  ).toHaveCount(1);
  // inspect the rendered state segments
  const segmentLayout = await stateSegments.evaluate((element) => {
    const buttons = element.querySelectorAll("button");
    const firstButtonRect = buttons[0].getBoundingClientRect();
    const secondButtonRect = buttons[1].getBoundingClientRect();
    const containerStyle = getComputedStyle(element);
    const firstButtonStyle = getComputedStyle(buttons[0]);
    const secondButtonStyle = getComputedStyle(buttons[1]);
    return {
      backgroundColor: containerStyle.backgroundColor,
      borderWidth: containerStyle.borderWidth,
      columnCount: containerStyle.gridTemplateColumns.split(" ").length,
      firstGap: secondButtonRect.left - firstButtonRect.right,
      firstInsideRadius: firstButtonStyle.borderTopRightRadius,
      paddingLeft: containerStyle.paddingLeft,
      secondOutsideRadius: secondButtonStyle.borderTopLeftRadius,
      segmentHeight: firstButtonRect.height,
    };
  });
  expect(segmentLayout).toMatchObject({
    backgroundColor: "rgba(0, 0, 0, 0)",
    borderWidth: "0px",
    columnCount: 4,
    firstGap: 0,
    firstInsideRadius: "0px",
    paddingLeft: "0px",
    secondOutsideRadius: "0px",
    segmentHeight: 32,
  });
  // read visible polygon borders
  const visiblePolygonStrokeColors = (): Promise<string[]> =>
    page.evaluate(
      () =>
        (
          window as typeof window & {
            __visiblePolygonStrokeColors?: string[];
          }
        ).__visiblePolygonStrokeColors ?? []
    );
  await expect.poll(visiblePolygonStrokeColors).toEqual(["#facc15"]);
  await page.clock.runFor(1000);
  await expect.poll(visiblePolygonStrokeColors).toEqual([]);
  await page.clock.runFor(1000);
  await expect.poll(visiblePolygonStrokeColors).toEqual(["#facc15"]);
  const polygonModeButton = page.locator("#polygonVisibilityBtn");
  await expect(polygonModeButton).toHaveText("Blink Poly");
  // inspect the compact image toolbar
  const toolbarLayout = await page
    .locator(".canvas-bar")
    .evaluate((element) => {
      const button = element.querySelector("button");
      const style = getComputedStyle(element);
      return {
        buttonHeight: button?.getBoundingClientRect().height ?? 0,
        height: element.getBoundingClientRect().height,
        paddingBottom: style.paddingBottom,
        paddingTop: style.paddingTop,
      };
    });
  expect(toolbarLayout).toEqual({
    buttonHeight: 26,
    height: 32,
    paddingBottom: "2px",
    paddingTop: "2px",
  });

  await polygonModeButton.click();
  await expect(polygonModeButton).toHaveText("Hide Poly");
  await expect.poll(visiblePolygonStrokeColors).toEqual([]);
  await page.clock.runFor(1500);
  await expect.poll(visiblePolygonStrokeColors).toEqual([]);

  await polygonModeButton.click();
  await expect(polygonModeButton).toHaveText("Show Poly");
  await expect.poll(visiblePolygonStrokeColors).toEqual(["#facc15"]);
  await page.clock.runFor(1500);
  await expect.poll(visiblePolygonStrokeColors).toEqual(["#facc15"]);

  await polygonModeButton.click();
  await expect(polygonModeButton).toHaveText("Blink Poly");
  await expect.poll(visiblePolygonStrokeColors).toEqual(["#facc15"]);
  await page.clock.runFor(1000);
  await expect.poll(visiblePolygonStrokeColors).toEqual([]);
  await page.clock.runFor(1000);
  await expect.poll(visiblePolygonStrokeColors).toEqual(["#facc15"]);

  await page.clock.runFor(900);
  const firstTarget = await page.locator("#benchmarkTargetName").textContent();
  await page
    .locator("#benchmarkQuickStates")
    .getByRole("button", { name: "Empty", exact: true })
    .click();
  await expect(page.locator("#benchmarkTargetName")).not.toHaveText(
    firstTarget ?? ""
  );
  await page.clock.runFor(200);
  await expect.poll(visiblePolygonStrokeColors).toEqual(["#facc15"]);
  await page.clock.runFor(800);
  await expect.poll(visiblePolygonStrokeColors).toEqual([]);
  await expect
    .poll(
      // read tracked fills
      () =>
        page.evaluate(
          () =>
            (
              window as typeof window & {
                __closedPolygonFillCount?: number;
              }
            ).__closedPolygonFillCount ?? 0
        )
    )
    .toBe(0);
  await expect
    .poll(
      // read tracked labels
      () =>
        page.evaluate(
          () =>
            (
              window as typeof window & {
                __canvasLabelCount?: number;
              }
            ).__canvasLabelCount ?? 0
        )
    )
    .toBe(0);
});

// benchmark keyboard shortcut contract
test("labels and navigates benchmark polygons with keyboard shortcuts", async ({
  page,
}) => {
  const savedPayloads: SavedLabels[] = [];
  await installDebuggerFixtures(page, savedPayloads, []);

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
  await page.getByRole("button", { name: "Tests" }).click();
  await page.locator("#benchmarkFrameControl").click();
  await page
    .locator('#benchmarkFrameMenu [data-value="test-mukilteo-holding-001"]')
    .click();
  const targetName = page.locator("#benchmarkTargetName");
  await expect(targetName).toHaveText("Lane 7");
  await expect(page.locator("#benchmarkFrameControl")).toBeFocused();
  const labelHints = [
    {
      descriptionId: "benchmarkShortcut1Description",
      label: "Empty",
      shortcut: "1",
    },
    {
      descriptionId: "benchmarkShortcut2Description",
      label: "Sparse",
      shortcut: "2",
    },
    {
      descriptionId: "benchmarkShortcut3Description",
      label: "Crowded",
      shortcut: "3",
    },
    {
      descriptionId: "benchmarkShortcut4Description",
      label: "Full",
      shortcut: "4",
    },
  ];
  // visible label shortcut pass
  for (const hint of labelHints) {
    const button = page.getByRole("button", {
      name: hint.label,
      exact: true,
    });
    await expect(button).toHaveAttribute(
      "aria-describedby",
      hint.descriptionId
    );
    await expect(button).toHaveAttribute("aria-keyshortcuts", hint.shortcut);
    await expect(button.locator(".shortcut-keycap")).toBeVisible();
    await expect(button.locator(".shortcut-keycap")).toHaveText(hint.shortcut);
    await expect(page.locator(`#${hint.descriptionId}`)).toContainText(
      `Keyboard shortcut: ${hint.shortcut}.`
    );
  }
  const skipPolygonButton = page.getByRole("button", {
    name: "Skip polygon",
    exact: true,
  });
  await expect(skipPolygonButton).toHaveAttribute(
    "aria-keyshortcuts",
    "ArrowRight"
  );
  await expect(skipPolygonButton).toHaveAttribute(
    "aria-describedby",
    "skipBenchmarkPolygonShortcutDescription"
  );
  await expect(skipPolygonButton.locator(".shortcut-keycap")).toHaveText("→");
  const skipFrameButton = page.getByRole("button", {
    name: "Skip frame",
    exact: true,
  });
  await expect(skipFrameButton).toHaveAttribute(
    "aria-keyshortcuts",
    "Control+ArrowRight"
  );
  await expect(skipFrameButton).toHaveAttribute(
    "aria-describedby",
    "skipBenchmarkFrameShortcutDescription"
  );
  await expect(skipFrameButton.locator(".shortcut-keycap")).toHaveText([
    "Ctrl",
    "→",
  ]);
  await page.keyboard.press("ArrowRight");
  await expect(targetName).toHaveText("Lane 6");
  await page.keyboard.press("ArrowLeft");
  await expect(targetName).toHaveText("Lane 7");

  const shortcuts = [
    { key: "1", nextLabel: "Lane 6" },
    { key: "2", nextLabel: "Lane 5" },
    { key: "3", nextLabel: "Lane 4" },
    { key: "4", nextLabel: "Lane 3" },
  ];
  // keyboard label pass
  for (const [index, shortcut] of shortcuts.entries()) {
    await page.keyboard.press(shortcut.key);
    await expect.poll(() => savedPayloads.length).toBe(index + 1);
    await expect(targetName).toHaveText(shortcut.nextLabel);
  }
  expect(
    savedPayloads.at(-1)?.frames?.["test-mukilteo-holding-001"]?.areaStates
  ).toMatchObject({
    mukilteo_mukilteo_holding_holding_lane_4: "full",
    mukilteo_mukilteo_holding_holding_lane_5: "majority_full",
    mukilteo_mukilteo_holding_holding_lane_6: "minority_full",
    mukilteo_mukilteo_holding_holding_lane_7: "empty",
  });

  await page.keyboard.press("ArrowLeft");
  await expect(targetName).toHaveText("Lane 4");
  await page.keyboard.press("ArrowRight");
  await expect(targetName).toHaveText("Lane 3");

  await page.getByText("Frame notes", { exact: true }).click();
  await page.locator("#benchmarkNotes").focus();
  await expect(page.locator("#benchmarkNotes")).toBeFocused();
  await page.keyboard.press("ArrowRight");
  await expect(targetName).toHaveText("Lane 3");
  expect(savedPayloads).toHaveLength(4);
  // release text input focus
  await page.evaluate(() => {
    (document.activeElement as HTMLElement | null)?.blur();
  });

  const currentFrame = await page.locator("#benchmarkFrame").inputValue();
  await page.keyboard.press("Control+ArrowRight");
  await expect(page.locator("#benchmarkFrame")).not.toHaveValue(currentFrame);
});

// image viewport reset contract
test("resets zoom and pan to Fit when the benchmark image changes", async ({
  page,
}) => {
  await installDebuggerFixtures(page, [], []);

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
  await page.getByRole("button", { name: "Tests" }).click();
  await page.locator("#benchmarkFrame").selectOption("test-clover-lane-001");
  await expect
    .poll(async () => {
      const state = await canvasViewState(page);
      return Math.abs(state.scale - state.expectedFit);
    })
    .toBeLessThan(0.00001);
  await page.locator("#zoomOriginalBtn").click();
  const zoomIn = page.getByRole("button", { name: "Zoom in" });
  // reach a scrollable zoom level
  for (let clickIndex = 0; clickIndex < 5; clickIndex += 1) {
    await zoomIn.click();
  }
  const viewport = page.locator(".canvas-viewport");
  // seed a non-default pan position
  await viewport.evaluate((element) => {
    element.scrollLeft = 120;
    element.scrollTop = 120;
  });
  await expect
    .poll(
      // read the zoomed and panned view
      () =>
        page.evaluate(() => {
          const canvas = document.querySelector<HTMLCanvasElement>("#canvas");
          const imageViewport =
            document.querySelector<HTMLElement>(".canvas-viewport");
          // rendered viewport guard
          if (!canvas || !imageViewport) {
            return null;
          }
          return {
            panLeft: imageViewport.scrollLeft,
            panTop: imageViewport.scrollTop,
            scale:
              canvas.getContext("2d")!.getTransform().a *
              (Number.parseFloat(canvas.style.width) / canvas.width),
          };
        })
    )
    .toMatchObject({ panLeft: 120, panTop: 120, scale: 4 });

  await page
    .locator("#benchmarkFrame")
    .selectOption("test-mukilteo-holding-001");
  await expect
    .poll(
      // read the reset image view
      async () => {
        const state = await canvasViewState(page);
        return {
          fit: Math.abs(state.scale - state.expectedFit) < 0.00001,
          panLeft: state.panLeft,
          panTop: state.panTop,
        };
      }
    )
    .toEqual({ fit: true, panLeft: 0, panTop: 0 });
});

// centered zoom contract
test("zooms around the visible image center", async ({ page }) => {
  await installDebuggerFixtures(page, [], []);

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
  await page.getByRole("button", { name: "Tests" }).click();
  await page.locator("#benchmarkFrame").selectOption("test-clover-lane-001");
  await page.locator("#zoomOriginalBtn").click();
  const zoomIn = page.getByRole("button", { name: "Zoom in" });
  // reach a pannable zoom level
  for (let clickIndex = 0; clickIndex < 3; clickIndex += 1) {
    await zoomIn.click();
  }
  const viewport = page.locator(".canvas-viewport");
  // move away from the image origin
  await viewport.evaluate((element) => {
    element.scrollLeft = element.scrollWidth * 0.2;
    element.scrollTop = element.scrollHeight * 0.2;
  });
  // read the visible image center
  const readVisibleImageCenter = (): Promise<{ x: number; y: number } | null> =>
    page.evaluate(() => {
      const canvas = document.querySelector<HTMLCanvasElement>("#canvas");
      const imageViewport =
        document.querySelector<HTMLElement>(".canvas-viewport");
      // rendered viewport guard
      if (!canvas || !imageViewport) {
        return null;
      }
      const canvasRect = canvas.getBoundingClientRect();
      const viewportRect = imageViewport.getBoundingClientRect();
      const centerX =
        (Math.max(canvasRect.left, viewportRect.left) +
          Math.min(canvasRect.right, viewportRect.right)) /
        2;
      const centerY =
        (Math.max(canvasRect.top, viewportRect.top) +
          Math.min(canvasRect.bottom, viewportRect.bottom)) /
        2;
      return {
        x: (centerX - canvasRect.left) / canvasRect.width,
        y: (centerY - canvasRect.top) / canvasRect.height,
      };
    });
  const beforeCenter = await readVisibleImageCenter();

  await zoomIn.click();

  const afterCenter = await readVisibleImageCenter();
  expect(beforeCenter).not.toBeNull();
  expect(afterCenter).not.toBeNull();
  expect(afterCenter!.x).toBeCloseTo(beforeCenter!.x, 2);
  expect(afterCenter!.y).toBeCloseTo(beforeCenter!.y, 2);
});

// fit viewport contract
test("fits the full image without viewport scrollbars", async ({ page }) => {
  await installDebuggerFixtures(page, [], []);

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
  await page.getByRole("button", { name: "Tests" }).click();
  await page.locator("#benchmarkFrame").selectOption("test-clover-lane-001");
  await page.locator("#zoomOriginalBtn").click();
  const zoomIn = page.getByRole("button", { name: "Zoom in" });
  // force both viewport axes to overflow
  for (let clickIndex = 0; clickIndex < 5; clickIndex += 1) {
    await zoomIn.click();
  }
  const viewport = page.locator(".canvas-viewport");
  await expect
    .poll(
      // read the overflowing viewport
      () =>
        viewport.evaluate((element) => ({
          horizontal: element.scrollWidth > element.clientWidth,
          vertical: element.scrollHeight > element.clientHeight,
        }))
    )
    .toEqual({ horizontal: true, vertical: true });

  await page.getByRole("button", { name: "Fit" }).click();

  await expect
    .poll(
      // read the fitted viewport
      () =>
        viewport.evaluate((element) => {
          const canvas = element.querySelector("canvas");
          // fitted canvas guard
          if (!canvas) {
            return null;
          }
          return {
            horizontalOverflow: Math.max(
              0,
              element.scrollWidth - element.clientWidth
            ),
            verticalOverflow: Math.max(
              0,
              element.scrollHeight - element.clientHeight
            ),
          };
        })
    )
    .toMatchObject({ horizontalOverflow: 0, verticalOverflow: 0 });
  const fittedLayout = await viewport.evaluate((element) => {
    const canvas = element.querySelector("canvas");
    // rendered canvas guard
    if (!canvas) {
      return null;
    }
    const canvasRect = canvas.getBoundingClientRect();
    const viewportRect = element.getBoundingClientRect();
    return {
      aspectRatio: canvasRect.width / canvasRect.height,
      contained:
        canvasRect.left >= viewportRect.left - 1 &&
        canvasRect.right <= viewportRect.right + 1 &&
        canvasRect.top >= viewportRect.top - 1 &&
        canvasRect.bottom <= viewportRect.bottom + 1,
      nativeAspectRatio: canvas.width / canvas.height,
    };
  });
  expect(fittedLayout).not.toBeNull();
  expect(fittedLayout!.aspectRatio).toBeCloseTo(
    fittedLayout!.nativeAspectRatio,
    2
  );
  expect(fittedLayout!.contained).toBe(true);
});

// compact benchmark spacing contract
test("uses compact gutters and one standard gap above the label dock", async ({
  page,
}) => {
  await page.setViewportSize({ height: 477, width: 482 });
  await installDebuggerFixtures(page, [], []);

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
  await page.getByRole("button", { name: "Tests" }).click();
  await page.locator("#benchmarkFrame").selectOption("test-clover-lane-001");
  await expect(
    page
      .locator("#benchmarkQuickStates")
      .getByRole("button", { exact: true, name: "Empty" })
  ).toBeEnabled();
  const frameControl = page.locator("#benchmarkFrameControl");
  await frameControl.click();
  const frameMenu = page.locator("#benchmarkFrameMenu");
  await expect(frameMenu).toBeVisible();
  const lastFrameOption = frameMenu.locator(".custom-select-option").last();
  const lastFrameId = await lastFrameOption.getAttribute("data-value");
  await lastFrameOption.scrollIntoViewIfNeeded();
  await expect(lastFrameOption).toBeInViewport();
  await lastFrameOption.click();
  expect(lastFrameId).not.toBeNull();
  await expect(page.locator("#benchmarkFrame")).toHaveValue(lastFrameId!);
  await expect(frameMenu).toBeHidden();
  await frameControl.click();
  const firstFrameOption = frameMenu.locator(".custom-select-option").first();
  await firstFrameOption.scrollIntoViewIfNeeded();
  await expect(firstFrameOption).toBeInViewport();
  await page.keyboard.press("Escape");
  await expect(frameMenu).toBeHidden();

  await expect
    .poll(async () => {
      const canvas = page.locator("#canvas");
      return (await canvas.boundingBox())?.height ?? 0;
    })
    .toBeGreaterThanOrEqual(80);
  const compactCanvas = await page.evaluate(() => {
    const canvas = document.querySelector<HTMLCanvasElement>("#canvas")!;
    const shell = document.querySelector<HTMLElement>(".canvas-shell")!;
    const viewport = document.querySelector<HTMLElement>(".canvas-viewport")!;
    const canvasRect = canvas.getBoundingClientRect();
    const shellRect = shell.getBoundingClientRect();
    return {
      canvasHeight: canvasRect.height,
      canvasWidth: canvasRect.width,
      shellHeight: shellRect.height,
      viewportHeight: viewport.clientHeight,
    };
  });
  expect(compactCanvas.canvasHeight).toBeGreaterThanOrEqual(80);
  expect(compactCanvas.canvasWidth).toBeGreaterThan(0);
  expect(compactCanvas.shellHeight).toBeGreaterThanOrEqual(112);
  expect(compactCanvas.viewportHeight).toBeGreaterThanOrEqual(80);
  await expect
    .poll(
      // read the final benchmark spacing
      () =>
        page.evaluate(() => {
          const canvasShell =
            document.querySelector<HTMLElement>(".canvas-shell");
          const labeler =
            document.querySelector<HTMLElement>("#benchmarkLabeler");
          const section = document.querySelector<HTMLElement>("section");
          const imageViewport =
            canvasShell?.querySelector<HTMLElement>(".canvas-viewport");
          const canvasWrap =
            canvasShell?.querySelector<HTMLElement>(".canvas-wrap");
          // rendered layout guard
          if (
            !canvasShell ||
            !labeler ||
            !section ||
            !imageViewport ||
            !canvasWrap
          ) {
            return null;
          }
          const canvasRect = canvasShell.getBoundingClientRect();
          const labelerRect = labeler.getBoundingClientRect();
          const sectionRect = section.getBoundingClientRect();
          const viewportStyle = getComputedStyle(imageViewport);
          const wrapStyle = getComputedStyle(canvasWrap);
          return {
            canvasBorderLeft: getComputedStyle(canvasShell).borderLeftWidth,
            canvasBorderRight: getComputedStyle(canvasShell).borderRightWidth,
            documentOverflow: Math.max(
              0,
              document.documentElement.scrollHeight -
                document.documentElement.clientHeight
            ),
            dockBottom: Math.round(window.innerHeight - labelerRect.bottom),
            dockGap: Math.round(labelerRect.top - canvasRect.bottom),
            labelerLeft: Math.round(labelerRect.left - canvasRect.left),
            labelerRight: Math.round(canvasRect.right - labelerRect.right),
            leftGutter: Math.round(canvasRect.left - sectionRect.left),
            rightGutter: Math.round(sectionRect.right - canvasRect.right),
            viewportPaddingLeft: viewportStyle.paddingLeft,
            viewportPaddingRight: viewportStyle.paddingRight,
            wrapBorderLeft: wrapStyle.borderLeftWidth,
            wrapBorderRight: wrapStyle.borderRightWidth,
            windowScrollY: window.scrollY,
          };
        })
    )
    .toEqual({
      canvasBorderLeft: "0px",
      canvasBorderRight: "0px",
      documentOverflow: 0,
      dockBottom: 8,
      dockGap: 8,
      labelerLeft: 8,
      labelerRight: 8,
      leftGutter: 0,
      rightGutter: 0,
      viewportPaddingLeft: "0px",
      viewportPaddingRight: "0px",
      wrapBorderLeft: "0px",
      wrapBorderRight: "0px",
      windowScrollY: 0,
    });
});

// deleted polygon recovery contract
test("prunes obsolete polygon labels before saving", async ({ page }) => {
  const savedPayloads: SavedLabels[] = [];
  await installDebuggerFixtures(
    page,
    savedPayloads,
    [],
    { failuresRemaining: 0 },
    {
      frames: {
        "control-clover-lane-empty-001": {
          areaStates: { obsolete_polygon: "empty" },
          cameraId: "9161",
          notes: "",
        },
      },
    }
  );

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  const saveButton = page.getByRole("button", { name: "Save now" });
  await expect(saveButton).toBeEnabled();
  await saveButton.click();

  await expect(page.locator("#benchmarkStatus")).toContainText(
    "Benchmark labels saved"
  );
  expect(
    savedPayloads[0]?.frames?.["control-clover-lane-empty-001"]?.areaStates
  ).toEqual({});
});

// accelerated mobile labeling contract
test("autosaves, advances labels, and supports mobile pinch zoom", async ({
  browser,
}) => {
  const context = await browser.newContext({
    baseURL: "http://127.0.0.1:4040",
    hasTouch: true,
    isMobile: true,
    viewport: { height: 844, width: 390 },
  });
  const page = await context.newPage();
  const savedPayloads: SavedLabels[] = [];
  const captureRequests: CaptureRunRequest[] = [];
  await installDebuggerFixtures(page, savedPayloads, captureRequests);

  try {
    await page.goto("/dev/camera-detection/benchmarks", {
      waitUntil: "domcontentloaded",
    });
    await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
    await expect(page.locator(".custom-select-trigger")).toHaveCount(4);
    await expect(page.locator('#camera option[value="9161"]')).toHaveAttribute(
      "data-label",
      "Mukilteo: Clover Lane (facing towards)"
    );
    await page.getByRole("button", { name: "Controls" }).click();
    await expect(
      page.locator(
        '#benchmarkFrame option[value="control-clover-lane-empty-001"]'
      )
    ).toHaveAttribute("data-label", "Clover Lane (facing towards)");
    const benchmarkDropdown = page.locator("#benchmarkFrameControl");
    await benchmarkDropdown.focus();
    await benchmarkDropdown.press("ArrowDown");
    await expect(page.locator("#benchmarkFrameMenu")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(benchmarkDropdown).toBeFocused();
    await page.getByRole("button", { name: "Open inspector" }).click();
    await expect(page.locator("#controlsPanel")).toHaveAttribute(
      "aria-modal",
      "true"
    );
    await page.locator("#inspectorCloseButton").click();
    await expect(
      page.getByRole("button", { name: "Open inspector" })
    ).toBeFocused();
    await page.goto("/dev/camera-detection/capture", {
      waitUntil: "domcontentloaded",
    });
    await expect(page.locator("#capturePanel")).toBeVisible();
    await expect(page.locator("#captureImageLimit")).toHaveValue("6");
    await page.locator("#captureImageLimit").fill("12");
    await expect(page.locator("#captureTimeLimit")).toHaveValue("120");
    await page.locator("#captureTimeLimit").fill("30");
    await expect(page.locator("#captureInterval")).toHaveValue("2.5");
    await page
      .locator("#capturePanel")
      .getByRole("button", { name: "Clear", exact: true })
      .click();
    const firstCaptureCamera = page.locator("#captureCameraList input").first();
    await firstCaptureCamera.check();
    await page.locator("#captureSessionId").fill("capture-browser-test");
    await page.getByRole("button", { name: "Start capture run" }).click();
    await expect.poll(() => captureRequests.length).toBe(1);
    expect(captureRequests[0]).toMatchObject({
      cameraIds: [await firstCaptureCamera.inputValue()],
      durationSeconds: 1_800,
      imageLimit: 12,
      intervalSeconds: 150,
    });
    await page.goto("/dev/camera-detection/benchmarks", {
      waitUntil: "domcontentloaded",
    });
    await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
    await page.getByRole("button", { name: "Tests" }).click();
    await page.locator("#benchmarkFrameControl").click();
    await page
      .locator('#benchmarkFrameMenu [data-value="test-mukilteo-holding-001"]')
      .click();
    await expect(page.locator("#benchmarkFrame")).toHaveValue(
      "test-mukilteo-holding-001"
    );
    // compare rendered image geometry
    const imageLayout = await page.evaluate(() => {
      const canvas = document.querySelector<HTMLCanvasElement>("#canvas");
      const imageArea = document.querySelector<HTMLElement>(".canvas-viewport");
      // fixture rendering guard
      if (!canvas || !imageArea || !canvas.height || !canvas.width) {
        return null;
      }
      const canvasBox = canvas.getBoundingClientRect();
      const imageAreaBox = imageArea.getBoundingClientRect();
      return {
        canvasAspectRatio: canvasBox.width / canvasBox.height,
        canvasHeight: canvasBox.height,
        contained:
          canvasBox.left >= imageAreaBox.left - 1 &&
          canvasBox.right <= imageAreaBox.right + 1 &&
          canvasBox.top >= imageAreaBox.top - 1 &&
          canvasBox.bottom <= imageAreaBox.bottom + 1,
        documentOverflow: Math.max(
          0,
          document.documentElement.scrollHeight -
            document.documentElement.clientHeight
        ),
        nativeAspectRatio: canvas.width / canvas.height,
      };
    });
    expect(imageLayout).not.toBeNull();
    expect(imageLayout!.canvasAspectRatio).toBeCloseTo(
      imageLayout!.nativeAspectRatio,
      2
    );
    expect(imageLayout!.canvasHeight).toBeGreaterThanOrEqual(80);
    expect(imageLayout!.contained).toBe(true);
    expect(imageLayout!.documentOverflow).toBe(0);

    const firstArea = await page.locator("#benchmarkTargetName").textContent();
    await page
      .locator("#benchmarkQuickStates")
      .getByRole("button", { name: "Empty", exact: true })
      .click();
    await expect(page.locator("#benchmarkStatus")).toContainText("saved");
    await expect(page.locator("#benchmarkFrame")).toHaveValue(
      "test-mukilteo-holding-001"
    );
    await expect(page.locator("#benchmarkTargetName")).not.toHaveText(
      firstArea ?? ""
    );

    await page.locator("#benchmarkFrame").selectOption("test-clover-lane-001");
    await page
      .locator("#benchmarkQuickStates")
      .getByRole("button", { name: "Empty", exact: true })
      .click();
    await expect(page.locator("#benchmarkFrame")).not.toHaveValue(
      "test-clover-lane-001"
    );
    expect(savedPayloads).toHaveLength(2);
    expect(
      Object.values(
        savedPayloads.at(-1)?.frames?.["test-mukilteo-holding-001"]
          ?.areaStates ?? {}
      )
    ).toContain("empty");
    expect(
      savedPayloads.at(-1)?.frames?.["test-clover-lane-001"]?.areaStates
    ).toBeDefined();

    const canvas = page.locator("#canvas");
    await canvas.evaluate((element) => {
      element.scrollIntoView({ block: "start", inline: "center" });
      window.scrollBy(0, -12);
    });
    const touchPoint = await page.evaluate(() => {
      const canvasElement =
        document.querySelector<HTMLCanvasElement>("#canvas");
      const labeler = document.querySelector<HTMLElement>("#benchmarkLabeler");
      // visible canvas guard
      if (!canvasElement || !labeler) {
        return null;
      }
      const canvasBox = canvasElement.getBoundingClientRect();
      const labelerBox = labeler.getBoundingClientRect();
      const visibleTop = Math.max(0, canvasBox.top) + 20;
      const visibleBottom =
        Math.min(window.innerHeight, canvasBox.bottom, labelerBox.top) - 20;
      return {
        x: canvasBox.left + canvasBox.width / 2,
        y: (visibleTop + visibleBottom) / 2,
      };
    });
    expect(touchPoint).not.toBeNull();
    expect(
      await page.evaluate(
        ({ x, y }) => document.elementFromPoint(x, y)?.id,
        touchPoint!
      )
    ).toBe("canvas");
    const beforeCanvasStyle = await canvas.getAttribute("style");
    const centerX = touchPoint!.x;
    const centerY = touchPoint!.y;
    const cdp = await context.newCDPSession(page);
    await cdp.send("Input.dispatchTouchEvent", {
      touchPoints: [
        { id: 1, x: centerX - 35, y: centerY },
        { id: 2, x: centerX + 35, y: centerY },
      ],
      type: "touchStart",
    });
    await cdp.send("Input.dispatchTouchEvent", {
      touchPoints: [
        { id: 1, x: centerX - 75, y: centerY },
        { id: 2, x: centerX + 75, y: centerY },
      ],
      type: "touchMove",
    });
    await cdp.send("Input.dispatchTouchEvent", {
      touchPoints: [],
      type: "touchEnd",
    });
    await expect(canvas).not.toHaveAttribute("style", beforeCanvasStyle ?? "");
  } finally {
    await context.close();
  }
});

// sticky save progress contract
test("shows a loading state in the label dock while saving", async ({
  page,
}) => {
  const savedPayloads: SavedLabels[] = [];
  await installDebuggerFixtures(page, savedPayloads, [], {
    delayMs: 500,
    failuresRemaining: 0,
  });

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
  await page.getByRole("button", { name: "Tests" }).click();
  await page.locator("#benchmarkFrame").selectOption("test-clover-lane-001");
  const labeler = page.locator("#benchmarkLabeler");
  const labelButton = labeler.getByRole("button", {
    exact: true,
    name: "Empty",
  });

  await labelButton.click();

  await expect(labeler).toHaveAttribute("aria-busy", "true");
  await expect(labeler.getByRole("status")).toHaveText("Saving label...");
  await expect(labelButton).toBeDisabled();
  await expect(labeler).toHaveAttribute("aria-busy", "false");
  await expect(labeler.getByRole("status")).toBeHidden();
  expect(savedPayloads).toHaveLength(1);
});

// failed label persistence contract
test("keeps a failed benchmark label focused for retry", async ({ page }) => {
  const savedPayloads: SavedLabels[] = [];
  const captureRequests: CaptureRunRequest[] = [];
  const saveControl = { failuresRemaining: 1 };
  await installDebuggerFixtures(
    page,
    savedPayloads,
    captureRequests,
    saveControl
  );

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
  await page.getByRole("button", { name: "Tests" }).click();
  await page.locator("#benchmarkFrame").selectOption("test-clover-lane-001");
  const emptyButton = page
    .locator("#benchmarkQuickStates")
    .getByRole("button", { name: "Empty", exact: true });
  await expect(emptyButton).toBeEnabled();
  const targetName = await page.locator("#benchmarkTargetName").textContent();

  await emptyButton.click();

  await expect(page.locator("#benchmarkStatus")).toContainText(
    "Could not save benchmark labels"
  );
  await expect(page.locator("#benchmarkTargetName")).toHaveText(
    targetName ?? ""
  );
  await expect(emptyButton).toHaveAttribute("aria-pressed", "true");
  expect(savedPayloads).toHaveLength(1);

  await page.getByRole("button", { name: "Retry save" }).click();

  await expect(page.locator("#benchmarkStatus")).toContainText(
    "Benchmark labels saved"
  );
  expect(savedPayloads).toHaveLength(2);
  expect(
    Object.values(
      savedPayloads.at(-1)?.frames?.["test-clover-lane-001"]?.areaStates ?? {}
    )
  ).toContain("empty");
  await expect(page.getByRole("button", { name: "Saved" })).toBeDisabled();

  saveControl.failuresRemaining = 1;
  await page.getByText("Frame notes", { exact: true }).click();
  await page.locator("#benchmarkNotes").fill("glare near the holding lane");
  await expect(page.locator("#benchmarkStatus")).toContainText(
    "Could not save benchmark labels"
  );
  await page.getByRole("button", { name: "Retry save" }).click();
  await expect(page.locator("#benchmarkStatus")).toContainText(
    "Benchmark labels saved"
  );
  expect(savedPayloads.at(-1)?.frames?.["test-clover-lane-001"]?.notes).toBe(
    "glare near the holding lane"
  );

  await page.locator("#benchmarkNotes").fill("rain near the holding lane");
  await page.getByRole("button", { name: "Save now" }).click();
  await expect(page.getByRole("button", { name: "Saved" })).toBeDisabled();
  await page.waitForTimeout(500);
  expect(savedPayloads).toHaveLength(5);
});

// automatic authorization recovery contract
test("refreshes expired benchmark save authorization and retries labels", async ({
  page,
}) => {
  const saveRequests: Array<{
    authorization: string | null;
    body: string;
  }> = [];
  const unexpectedDialogs: string[] = [];
  // capture interrupted recovery navigation
  page.on("dialog", async (dialog) => {
    unexpectedDialogs.push(dialog.type());
    await dialog.dismiss();
  });
  await installDebuggerFixtures(page, [], []);
  await page.addInitScript(
    ([key, value]) => {
      // preserve a token issued by the bridge
      if (!sessionStorage.getItem(key)) {
        sessionStorage.setItem(key, value);
      }
    },
    [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, "stale-access-token"] as const
  );
  const bridge = await installDebuggerRecoveryBridge(
    page,
    "benchmarks",
    "renewed-access-token"
  );
  await page.route(
    "**/api/admin/camera-detection/save-benchmark-labels",
    async (route) => {
      saveRequests.push({
        authorization: route.request().headers().authorization ?? null,
        body: route.request().postData() ?? "",
      });
      // first expired snapshot branch
      if (saveRequests.length === 1) {
        await route.fulfill({
          body: JSON.stringify({ error: "unauthorized" }),
          contentType: "application/json",
          status: 401,
        });
        return;
      }
      await route.fulfill({
        body: JSON.stringify({ ok: true }),
        contentType: "application/json",
        status: 200,
      });
    }
  );

  await page.goto("/dev/camera-detection/benchmarks?keep=yes#labels", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
  await page.getByRole("button", { name: "Tests" }).click();
  await page.locator("#benchmarkFrame").selectOption("test-clover-lane-001");
  const emptyButton = page
    .locator("#benchmarkQuickStates")
    .getByRole("button", { name: "Empty", exact: true });

  await emptyButton.click();

  await expect(page).toHaveURL(
    /\/dev\/camera-detection\/benchmarks\?keep=yes#labels$/
  );
  await expect(page.locator("#benchmarkStatus")).toContainText(
    "Benchmark labels saved after authorization refresh"
  );
  // inspect renewed authorization
  expect(
    await page.evaluate(
      (key) => sessionStorage.getItem(key),
      CAMERA_DETECTION_DEBUGGER_TOKEN_KEY
    )
  ).toBe("renewed-access-token");
  // verify recovery state cleanup
  expect(
    await page.evaluate(
      (key) => sessionStorage.getItem(key),
      benchmarkDraftStorageKey
    )
  ).toBeNull();
  expect(
    await page.evaluate(
      (key) => sessionStorage.getItem(key),
      CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_ATTEMPT_KEY
    )
  ).toBeNull();
  expect(unexpectedDialogs).toEqual([]);
  expect(saveRequests).toHaveLength(2);
  expect(saveRequests.map((request) => request.authorization)).toEqual([
    "Bearer stale-access-token",
    "Bearer renewed-access-token",
  ]);
  expect(saveRequests[1].body).toBe(saveRequests[0].body);
  expect(bridge.requestUrls).toHaveLength(1);
  const recovery = await capturedRecoveryContext(page, bridge);
  expect(recovery).toMatchObject({
    mode: "benchmarks",
    pendingSave: {
      body: saveRequests[0].body,
      path: "/save-benchmark-labels",
    },
    returnPath: "/dev/camera-detection/benchmarks?keep=yes#labels",
    version: 1,
  });
});

// owner denial recovery boundary
test("does not relogin after an owner authorization denial", async ({
  page,
}) => {
  const savedPayloads: SavedLabels[] = [];
  await installDebuggerFixtures(page, savedPayloads, [], {
    authorizationDenialsRemaining: 1,
    failuresRemaining: 0,
  });

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  await page.evaluate(
    ([key, value]) => sessionStorage.setItem(key, value),
    [CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, "valid-owner-token"]
  );
  await page.getByRole("button", { name: "Tests" }).click();
  await page.locator("#benchmarkFrame").selectOption("test-clover-lane-001");
  await page
    .locator("#benchmarkQuickStates")
    .getByRole("button", { name: "Empty", exact: true })
    .click();

  await expect(page.locator("#benchmarkStatus")).toContainText(
    "Administrator access required"
  );
  await expect(page).toHaveURL(/\/dev\/camera-detection\/benchmarks$/);
  expect(
    await page.evaluate(
      (key) => sessionStorage.getItem(key),
      CAMERA_DETECTION_DEBUGGER_TOKEN_KEY
    )
  ).toBe("valid-owner-token");
  expect(savedPayloads).toHaveLength(1);
});

// completed frame-set navigation contract
test("keeps completed benchmark review inside the selected frame set", async ({
  page,
}) => {
  const savedPayloads: SavedLabels[] = [];
  const captureRequests: CaptureRunRequest[] = [];
  await installDebuggerFixtures(
    page,
    savedPayloads,
    captureRequests,
    { failuresRemaining: 0 },
    completedLabelsForRole("control")
  );

  await page.goto("/dev/camera-detection/benchmarks", {
    waitUntil: "domcontentloaded",
  });
  await expect(page.locator("#benchmarkStatus")).toContainText(/loaded/i);
  await page.locator("#benchmarkFrame").selectOption("test-clover-lane-001");
  const controlFrameIds = benchmarkManifest.frames
    .filter((frame) => frame.role === "control")
    .map((frame) => frame.frameId);

  await page.getByRole("button", { name: "Controls" }).click();

  await expect(page.getByRole("button", { name: "Controls" })).toHaveAttribute(
    "aria-pressed",
    "true"
  );
  expect(controlFrameIds).toContain(
    await page.locator("#benchmarkFrame").inputValue()
  );
});
