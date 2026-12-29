// resolve relative links only against the configured application origin
const getWebLink = (url: string): string | undefined => {
  try {
    return new URL(url).href;
  } catch {
    try {
      return process.env.BASE_URL
        ? new URL(url, process.env.BASE_URL).href
        : undefined;
    } catch {
      return undefined;
    }
  }
};

// compose visible cross-platform fields without account identifiers
export const createPushMessage = (
  data: Record<string, string>,
  target: string,
  ttlSeconds: number,
  expiresAt: Date
) => {
  const { body, title, url } = data;
  const link = url ? getWebLink(url) : undefined;
  return {
    data,
    token: target,
    ...(body && title ? { notification: { body, title } } : {}),
    android: { priority: "high", ttl: `${ttlSeconds}s` },
    apns: {
      headers: {
        "apns-expiration": String(Math.floor(expiresAt.getTime() / 1000)),
      },
    },
    webpush: {
      headers: { TTL: String(ttlSeconds) },
      ...(link ? { fcm_options: { link } } : {}),
    },
  };
};
