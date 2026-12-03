import { expect, test as base } from "@playwright/test";

import { installTelemetryEgressGuard } from "./telemetry-guard";

type TelemetryGuardFixtures = {
  telemetryEgressGuard: void;
};

export const test = base.extend<TelemetryGuardFixtures>({
  telemetryEgressGuard: [
    async ({ context }, use) => {
      const guard = await installTelemetryEgressGuard(context);
      await use();
      await guard.dispose();
      expect(
        [...guard.violations],
        "controlled browser validation attempted external telemetry egress"
      ).toEqual([]);
    },
    { auto: true },
  ],
});

export { expect };
