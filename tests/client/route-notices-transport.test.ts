import { createServer } from "node:http";
import type { AddressInfo } from "node:net";

import { Capacitor, CapacitorHttp } from "@capacitor/core";
import { describe, expect, it, vi } from "vitest";

// the actual web adapter must stop before reading a redirected public document
describe("public notice redirect boundary", () => {
  it("rejects a real redirect before reaching the target", async () => {
    let targetReads = 0;
    // count target traffic rather than accepting a same-path embedded snapshot
    const server = createServer((request, response) => {
      // serve a redirect within the same otherwise trusted fixture origin
      if (request.url === "/clinton/alerts") {
        response.writeHead(302, { Location: "/target" });
        response.end();
        return;
      }
      targetReads += 1;
      response.end("unexpected redirected content");
    });
    await new Promise<void>((resolve) =>
      server.listen(0, "127.0.0.1", resolve)
    );
    const platform = vi
      .spyOn(Capacitor, "isNativePlatform")
      .mockReturnValue(false);
    try {
      await expect(
        CapacitorHttp.request({
          url: `http://127.0.0.1:${(server.address() as AddressInfo).port}/clinton/alerts`,
          method: "GET",
          disableRedirects: true,
          responseType: "text",
          webFetchExtra: {
            redirect: "error",
            credentials: "omit",
            cache: "no-store",
          },
        })
      ).rejects.toThrow();
      expect(targetReads).toBe(0);
    } finally {
      platform.mockRestore();
      await new Promise<void>((resolve, reject) =>
        server.close((error) => (error ? reject(error) : resolve()))
      );
    }
  });
});
