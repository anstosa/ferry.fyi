import { createStaticPublicSsrTerminalResolver } from "shared/lib/ssrRouteMatch";

const resolver = createStaticPublicSsrTerminalResolver();

// restrict notification taps to public ferry routes at this exact origin
export const notificationPath = (value: unknown, origin: string): string => {
  // refuse ambiguous urls before parsing
  if (
    typeof value !== "string" ||
    value.length > 1024 ||
    value.includes("\\")
  ) {
    return "/";
  }
  try {
    const url = new URL(value, origin);
    // never open foreign origins, credentials or fragments
    if (url.origin !== origin || url.username || url.password || url.hash) {
      return "/";
    }
    const [departure, mateOrAlerts, alerts, extra] = url.pathname
      .split("/")
      .slice(1);
    const terminal = resolver.resolveSlug(departure);
    // accept a canonical terminal route or its own bulletin page
    if (
      !terminal ||
      terminal.slug !== departure ||
      extra !== undefined ||
      (mateOrAlerts === "alerts" && alerts !== undefined) ||
      (alerts !== undefined && alerts !== "alerts") ||
      (mateOrAlerts &&
        mateOrAlerts !== "alerts" &&
        !terminal.mateSlugs?.includes(mateOrAlerts))
    ) {
      return "/";
    }
    const params = new URLSearchParams();
    const date = url.searchParams.get("date");
    const sailing = url.searchParams.get("sailing");
    const tab = url.searchParams.get("tab");
    // retain only known public schedule selectors
    if (date && /^\d{4}-\d{2}-\d{2}$/u.test(date)) {
      params.set("date", date);
    }
    if (sailing && /^\d{1,10}$/u.test(sailing)) {
      params.set("sailing", sailing);
    }
    if (tab === "sailing" || tab === "alerts") {
      params.set("tab", tab);
    }
    const query = params.toString();
    return `${url.pathname}${query ? `?${query}` : ""}`;
  } catch {
    return "/";
  }
};

// project trusted display fields without copying proof data into a manual notice
export const notificationContent = (data: unknown, origin: string) => {
  const dto = data as { title?: unknown; body?: unknown; url?: unknown } | null;
  // skip unrecognized or oversized messages
  if (
    typeof dto?.title !== "string" ||
    typeof dto.body !== "string" ||
    !dto.title ||
    !dto.body ||
    dto.title.length > 200 ||
    dto.body.length > 4096
  ) {
    return null;
  }
  return {
    title: dto.title,
    options: {
      body: dto.body,
      badge: "/static/images/notification-badge.png",
      icon: "/static/images/icon-192x192.png",
      data: { url: notificationPath(dto.url, origin) },
    },
  };
};
