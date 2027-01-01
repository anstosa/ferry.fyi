import fs from "node:fs";
import https from "node:https";

import { afterEach, describe, expect, it, vi } from "vitest";

import { weatherAdvisoriesDevProxy } from "../../client/weatherAdvisoriesDevProxy";

// restore filesystem observations after each proxy case
afterEach(() => vi.restoreAllMocks());

// keep the split development lane limited to weather reads
describe("native weather development proxy", () => {
  // preserve the default api owner unless explicitly configured
  it("does not alter ordinary routing by default", () => {
    expect(weatherAdvisoriesDevProxy({})).toEqual({});
  });

  // reject remote and unverified targets before reading a trust file
  it.each([
    "http://127.0.0.1:4042",
    "https://example.com:4042",
    "https://user@127.0.0.1:4042",
    "https://127.0.0.1:4042/private",
    "https://127.0.0.1:4042/?redirect=1"
  ])("rejects an unsafe native origin %s", (target) => {
    const read = vi.spyOn(fs, "readFileSync");
    expect(() => weatherAdvisoriesDevProxy({
      BASE_URL: "https://dev.ferry.fyi",
      VITE_WEATHER_ADVISORIES_PROXY_TARGET: target,
      VITE_WEATHER_ADVISORIES_PROXY_CA: "/private/dev.crt"
    })).toThrow("invalid native weather advisory development proxy");
    expect(read).not.toHaveBeenCalled();
  });

  // retain tls verification and avoid intercepting other api families
  it("matches only numeric weather pairs with a verified loopback agent", () => {
    vi.spyOn(fs, "readFileSync").mockReturnValue(Buffer.from("fixture ca"));
    const proxy = weatherAdvisoriesDevProxy({
      BASE_URL: "https://dev.ferry.fyi",
      VITE_WEATHER_ADVISORIES_PROXY_TARGET: "https://127.0.0.1:4042",
      VITE_WEATHER_ADVISORIES_PROXY_CA: "/private/dev.crt"
    });
    const [pattern] = Object.keys(proxy);
    const matcher = new RegExp(pattern);
    expect(matcher.test("/api/weather-advisories/3/7")).toBe(true);
    expect(matcher.test("/api/weather-advisories/3/7?fresh=1")).toBe(true);
    expect(matcher.test("/api/weather-advisories/3/7/more")).toBe(false);
    expect(matcher.test("/api/user")).toBe(false);
    expect(matcher.test("/api/integrations/ticket-email")).toBe(false);
    expect(proxy[pattern].secure).toBe(true);
    expect(proxy[pattern].agent).toBeInstanceOf(https.Agent);
    expect((proxy[pattern].agent as https.Agent).options.rejectUnauthorized).toBe(true);
  });
});
