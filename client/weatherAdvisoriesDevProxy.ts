import fs from "node:fs";
import https from "node:https";
import tls from "node:tls";

import type { ProxyOptions } from "vite";

// expose only the rebuilt native weather read during split development
export const weatherAdvisoriesDevProxy = (
  env: NodeJS.ProcessEnv = process.env
): Record<string, ProxyOptions> => {
  const target = env.VITE_WEATHER_ADVISORIES_PROXY_TARGET;
  // leave ordinary development routing intact
  if (!target) {
    return {};
  }
  const url = new URL(target);
  // keep this proxy on the verified development loopback owner
  if (
    env.BASE_URL !== "https://dev.ferry.fyi" ||
    url.protocol !== "https:" ||
    url.hostname !== "127.0.0.1" ||
    !url.port ||
    url.username ||
    url.password ||
    url.pathname !== "/" ||
    url.search ||
    url.hash ||
    !env.VITE_WEATHER_ADVISORIES_PROXY_CA
  ) {
    throw new Error("invalid native weather advisory development proxy");
  }
  // prettier-ignore
  return {
    "^/api/weather-advisories/[0-9]+/[0-9]+(?:\\?|$)": {
      target: url.origin,
      agent: new https.Agent({
        ca: fs.readFileSync(env.VITE_WEATHER_ADVISORIES_PROXY_CA),
        rejectUnauthorized: true,
        // verify the loopback identity rather than the forwarded public host
        checkServerIdentity: (_hostname, certificate) =>
          tls.checkServerIdentity(url.hostname, certificate)
      }),
      changeOrigin: false,
      headers: { host: "dev.ferry.fyi" },
      secure: true,
      timeout: 6000,
      proxyTimeout: 6000
    }
  };
};
