import path from "node:path";

import { OpenaiCameraDiagnosticsService } from "./openaiCameraDiagnostics";
import { OpenaiCameraDiagnosticStore } from "./openaiCameraDiagnosticStore";

let service: OpenaiCameraDiagnosticsService | undefined;

// create only a development-local composition and never borrow the scheduled store
export const getOpenaiCameraDiagnosticsService =
  async (): Promise<OpenaiCameraDiagnosticsService> => {
    // return the same owner and task registry to every private route
    if (service) {
      return service;
    }
    const { serverBackgroundRegistry } = await import("~/server");
    // concurrent first requests share the same singleton after module resolution
    service ??= new OpenaiCameraDiagnosticsService({
      store: new OpenaiCameraDiagnosticStore({
        root: path.resolve(__dirname, "../../.cache/camera-detection-ai"),
      }),
      background: serverBackgroundRegistry,
    });
    return service;
  };
