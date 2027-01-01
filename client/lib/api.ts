import { useEffect, useState, useSyncExternalStore } from "react";
import type { WSFStatus } from "shared/contracts/api";
import type {
  TicketPdfResult,
  TicketWalletCommand,
} from "shared/contracts/tickets";
import type {
  RouteWeatherAdvisories,
  WeatherAdvisory,
} from "shared/contracts/weatherAdvisories";
import { isEqual, isObject } from "shared/lib/objects";

import { captureReportedException } from "~/lib/errorReporting";
import { getTransientScheduleStatus } from "~/lib/scheduleAvailability";

interface HttpResponse {
  data: unknown;
  status: number;
}

interface HttpRequest {
  connectTimeout?: number;
  data?: Record<string, unknown>;
  headers?: Record<string, string | undefined>;
  method: "DELETE" | "GET" | "POST" | "PUT";
  readTimeout?: number;
  url: string;
  webFetchExtra?: RequestInit;
}

// resolve api origin. Native bridge detection happens inside the post-commit
// request adapter so importing a public view never loads Capacitor.
export function getApiBaseUrl(): string {
  return "/api";
}

// select the bridge and let the initiating session authorize final dispatch
const request = async (
  input: HttpRequest,
  canDispatch?: () => boolean
): Promise<HttpResponse> => {
  const { Capacitor, CapacitorHttp } = await import("@capacitor/core");
  const native = Capacitor.isNativePlatform();
  const baseUrl = native ? `${process.env.BASE_URL}/api` : getApiBaseUrl();
  const headers = Object.fromEntries(
    Object.entries(input.headers ?? {}).filter(
      (entry): entry is [string, string] => typeof entry[1] === "string"
    )
  );
  // the session can change while the transport loads
  if (canDispatch && !canDispatch()) {
    throw new Error("The active account changed. Refresh and try again.");
  }
  const response = await CapacitorHttp.request({
    ...input,
    headers,
    url: `${baseUrl}${input.url}`,
  });
  reportNativeServerFailure(input, response, native);
  return response;
};

const defaultWsfStatus: WSFStatus = { offline: false };

let wsfStatus: WSFStatus = defaultWsfStatus;
const wsfStatusListeners = new Set<() => void>();

// subscribe mounted consumers to upstream status changes
const subscribeWsfStatus = (listener: () => void): (() => void) => {
  wsfStatusListeners.add(listener);
  return () => wsfStatusListeners.delete(listener);
};

// read the latest upstream status
const getWsfStatus = (): WSFStatus => wsfStatus;

// preserve the initial server snapshot during hydration
const getServerWsfStatus = (): WSFStatus => defaultWsfStatus;

// wsf status validator
const isWSFStatus = (value: unknown): value is WSFStatus =>
  Boolean(
    value &&
    typeof value === "object" &&
    "offline" in value &&
    typeof value.offline === "boolean"
  );

// observe upstream availability without waiting for a parent render
export const useWSF = (): WSFStatus =>
  useSyncExternalStore(subscribeWsfStatus, getWsfStatus, getServerWsfStatus);

const inProgress: Record<string, Promise<any>> = {};
// separate every authenticated read owner
let authenticatedRequestSequence = 0;

export class ApiError extends Error {
  status: number;
  data: unknown;

  // api error details
  constructor(status: number, data: unknown) {
    super(`API request failed with status ${status}`);
    this.name = "ApiError";
    this.status = status;
    this.data = data;
  }
}

// safe native server diagnostic
class NativeApiServerError extends Error {
  method: HttpRequest["method"];
  operation: string;
  status: number;

  // native diagnostic details
  constructor(
    method: HttpRequest["method"],
    operation: string,
    status: number
  ) {
    super(`${method} ${operation} failed with status ${status}`);
    this.name = "NativeApiServerError";
    this.method = method;
    this.operation = operation;
    this.status = status;
  }
}

// remove identifiers and query data from one API operation
const getApiOperation = (path: string): string => {
  const [operation = "unknown"] = path.split(/[/?#]/u).filter(Boolean);
  return `/${operation}`;
};

// expected native schedule retry guard
const isExpectedScheduleRetry = (
  path: string,
  response: HttpResponse
): boolean =>
  path.startsWith("/schedule/") &&
  response.status === 503 &&
  getTransientScheduleStatus(getResponseData(response.data)) !== null;

// preserve actionable native server diagnostics
function reportNativeServerFailure(
  requestInput: HttpRequest,
  response: HttpResponse,
  native: boolean
): void {
  // report only unexpected native server failures
  if (
    !native ||
    response.status < 500 ||
    response.status >= 600 ||
    isExpectedScheduleRetry(requestInput.url, response)
  ) {
    return;
  }
  captureReportedException(
    new NativeApiServerError(
      requestInput.method,
      getApiOperation(requestInput.url),
      response.status
    )
  );
}

// request cache key
const getRequestKey = (path: string, accessToken?: string): string => {
  // never coalesce reads across authenticated identities
  if (accessToken) {
    authenticatedRequestSequence += 1;
    return `${path}:auth:${authenticatedRequestSequence}`;
  }
  return `${path}:anon`;
};

// parse response data
const getResponseData = (data: unknown): unknown => {
  // json string guard
  if (typeof data !== "string") {
    return data;
  }
  try {
    return JSON.parse(data);
  } catch {
    return data;
  }
};

// require a timestamp with an explicit offset
const isWeatherTimestamp = (value: unknown): value is string =>
  typeof value === "string" &&
  /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})$/u.test(
    value
  ) &&
  Number.isFinite(Date.parse(value));

// accept a missing optional provider timestamp
const isNullableWeatherTimestamp = (value: unknown): boolean =>
  value === null || isWeatherTimestamp(value);

// validate one advisory before it can become visible
const isRouteWeatherAdvisory = (
  value: unknown,
  terminalIds: string[]
): value is WeatherAdvisory => {
  // check the message and its geographic qualifier
  if (!isObject(value) || !isObject(value.relevance)) {
    return false;
  }
  const { relevance } = value;
  return (
    typeof value.id === "string" &&
    value.id.length > 0 &&
    typeof value.event === "string" &&
    value.event.length > 0 &&
    [
      value.headline,
      value.area,
      value.description,
      value.severity,
      value.urgency,
      value.certainty,
    ].every(
      // preserve only provider text
      (field) => typeof field === "string"
    ) &&
    (value.instruction === null || typeof value.instruction === "string") &&
    (value.url === null || typeof value.url === "string") &&
    isWeatherTimestamp(value.sentAt) &&
    isWeatherTimestamp(value.effectiveAt) &&
    isWeatherTimestamp(value.expiresAt) &&
    isWeatherTimestamp(value.displayUntil) &&
    Date.parse(value.displayUntil) <= Date.parse(value.expiresAt) &&
    isNullableWeatherTimestamp(value.onsetAt) &&
    isNullableWeatherTimestamp(value.endsAt) &&
    typeof relevance.crossing === "boolean" &&
    Array.isArray(relevance.terminalIds) &&
    (relevance.crossing || relevance.terminalIds.length > 0) &&
    relevance.terminalIds.every(
      // restrict the response to this crossing's terminals
      (id) => terminalIds.includes(id)
    )
  );
};

// require source status and the requested direction to agree
const isRouteWeatherAdvisories = (
  value: unknown,
  departingId: string,
  arrivingId: string
): value is RouteWeatherAdvisories => {
  // reject any unrelated response body
  if (
    !isObject(value) ||
    value.source !== "nws" ||
    value.departingId !== departingId ||
    value.arrivingId !== arrivingId
  ) {
    return false;
  }
  // unavailable responses cannot supply a current list
  if (value.status === "unavailable") {
    return (
      ["source-unavailable", "incomplete", "coverage-unavailable"].includes(
        value.reason
      ) &&
      isNullableWeatherTimestamp(value.lastCheckedAt) &&
      !("advisories" in value)
    );
  }
  // a current response must qualify the entire list
  return (
    value.status === "current" &&
    isWeatherTimestamp(value.checkedAt) &&
    isWeatherTimestamp(value.freshUntil) &&
    Date.parse(value.freshUntil) > Date.parse(value.checkedAt) &&
    isNullableWeatherTimestamp(value.sourceUpdatedAt) &&
    Array.isArray(value.advisories) &&
    value.advisories.every(
      // reject incomplete advisory projections
      (advisory) => isRouteWeatherAdvisory(advisory, [departingId, arrivingId])
    ) &&
    new Set(
      value.advisories.map(
        // require one row per source message
        ({ id }) => id
      )
    ).size === value.advisories.length
  );
};

const WEATHER_ADVISORY_TIMEOUT_MS = 8_000;

// read the weather body without publishing envelope wsf status
export const getRouteWeatherAdvisories = async (
  departingId: string,
  arrivingId: string
): Promise<RouteWeatherAdvisories> => {
  const path =
    `/weather-advisories/${encodeURIComponent(departingId)}` +
    `/${encodeURIComponent(arrivingId)}`;
  const controller = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<never>((_resolve, reject) => {
    // bound both the bridge load and the request
    timer = setTimeout(() => {
      reject(new Error("NWS weather advisory request timed out"));
      controller.abort();
    }, WEATHER_ADVISORY_TIMEOUT_MS);
  });
  const response = await Promise.race([
    request(
      {
        connectTimeout: WEATHER_ADVISORY_TIMEOUT_MS,
        method: "GET",
        readTimeout: WEATHER_ADVISORY_TIMEOUT_MS,
        url: path,
        webFetchExtra: { cache: "no-store", signal: controller.signal },
      },
      // refuse dispatch if the bridge only loads after the deadline
      () => !controller.signal.aborted
    ),
    timeout,
  ]).finally(
    // release the timer on either outcome
    () => clearTimeout(timer)
  );
  const data = getResponseData(response.data);
  // preserve normal http error details
  if (response.status < 200 || response.status >= 300) {
    throw new ApiError(response.status, data);
  }
  // qualify only the nws body
  if (
    !isObject(data) ||
    !isRouteWeatherAdvisories(data.body, departingId, arrivingId)
  ) {
    throw new Error("Invalid NWS weather advisory response");
  }
  return data.body;
};

export const processResponse = (response: HttpResponse): any => {
  const responseData = getResponseData(response.data);
  // http error guard
  if (response.status < 200 || response.status >= 300) {
    throw new ApiError(response.status, responseData);
  }
  // api envelope guard
  // object response guard
  if (responseData && typeof responseData === "object") {
    const nextWsfStatus = (responseData as { wsfStatus?: unknown }).wsfStatus;
    // status envelope guard
    if (isWSFStatus(nextWsfStatus) && !isEqual(nextWsfStatus, wsfStatus)) {
      wsfStatus = nextWsfStatus;
      // notify every mounted status consumer
      wsfStatusListeners.forEach((listener) => listener());
    }
  }
  // legacy body guard
  if (
    responseData &&
    typeof responseData === "object" &&
    "body" in responseData
  ) {
    return responseData.body;
  }
  return responseData;
};

const getAuthHeader = (accessToken?: string): { Authorization?: string } => {
  return accessToken ? { Authorization: `Bearer ${accessToken}` } : {};
};

export const get = async <T = Record<string, unknown>>(
  path: string,
  accessToken?: string
): Promise<T> => {
  const requestKey = getRequestKey(path, accessToken);
  // in-flight guard
  if (requestKey in inProgress) {
    return await inProgress[requestKey];
  }
  const promise = request({
    headers: {
      ...getAuthHeader(accessToken),
    },
    method: "GET",
    url: path,
  }).then(processResponse);
  // eslint-disable-next-line require-atomic-updates
  inProgress[requestKey] = promise;
  try {
    return await promise;
  } finally {
    delete inProgress[requestKey];
  }
};

// send a json command while its optional dispatch guard still holds
export const post = async <T = Record<string, unknown>>(
  path: string,
  data: Record<string, unknown>,
  accessToken?: string,
  canDispatch?: () => boolean
): Promise<T> => {
  const response = await request(
    {
      method: "POST",
      url: path,
      headers: {
        "Content-Type": "application/json",
        ...getAuthHeader(accessToken),
      },
      data,
    },
    canDispatch
  );
  return await processResponse(response);
};

// submit one authenticated wallet edit without a stale array snapshot
export const postTicketWalletCommand = async (
  accessToken: string,
  command: TicketWalletCommand
): Promise<void> => {
  await post<void>("/user/tickets", { ...command }, accessToken);
};

const TICKET_PDF_PATH = "/tickets/import-pdf-v1";
const TICKET_PDF_TIMEOUT = 55_000;
const TICKET_PDF_MAX_BYTES = 20 * 1024 * 1024;

// preserve binary bytes across the native http bridge
const encodeNativeTicketPdf = (file: File): Promise<string> =>
  new Promise((resolve, reject) => {
    const reader = new FileReader();
    // drop the data url prefix before passing the bytes to the bridge
    reader.onload = () => {
      const data = String(reader.result).split(",", 2)[1];
      // reject an unreadable file without leaking its name or contents
      if (!data) {
        reject(new Error("Unable to read the ticket PDF"));
        return;
      }
      resolve(data);
    };
    reader.onerror = reject;
    reader.readAsDataURL(file);
  });

// upload one authenticated pdf and accept only the committed wallet import
export const postTicketPdf = async (
  file: File,
  accessToken: string,
  dpopProof?: string
): Promise<TicketPdfResult> => {
  // reject empty and oversized uploads before reading bytes
  if (file.size === 0 || file.size > TICKET_PDF_MAX_BYTES) {
    throw new ApiError(file.size === 0 ? 400 : 413, undefined);
  }
  // never send a signed-out request
  if (!accessToken) {
    throw new ApiError(401, undefined);
  }
  const controller = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;

  // bound the native bridge result as well as the cancellable web request
  const deadline = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(() => {
      controller.abort();
      reject(new ApiError(503, undefined));
    }, TICKET_PDF_TIMEOUT);
  });

  // keep authorization and raw pdf bytes on the exact upload route
  const upload = async (): Promise<TicketPdfResult> => {
    const { Capacitor, CapacitorHttp } = await import("@capacitor/core");
    const headers = {
      "Content-Type": "application/pdf",
      Authorization: `${dpopProof ? "DPoP" : "Bearer"} ${accessToken}`,
      ...(dpopProof ? { DPoP: dpopProof } : {}),
    };
    const path = `${getApiBaseUrl()}${TICKET_PDF_PATH}`;
    let response: HttpResponse;
    // use the configured API origin for native binary transport
    if (Capacitor.isNativePlatform()) {
      const data = await encodeNativeTicketPdf(file);
      // do not start native transport if encoding consumed the wall budget
      if (controller.signal.aborted) {
        throw new ApiError(503, undefined);
      }
      response = await CapacitorHttp.request({
        method: "POST",
        url: `${process.env.BASE_URL}${path}`,
        headers,
        dataType: "file",
        data,
        disableRedirects: true,
        connectTimeout: 8000,
        readTimeout: 50000,
      });
    } else {
      const result = await fetch(path, {
        method: "POST",
        body: file,
        headers,
        credentials: "omit",
        redirect: "error",
        signal: controller.signal,
      });
      response = { status: result.status, data: await result.text() };
    }
    // only a committed import may report tickets
    if (response.status !== 200) {
      throw new ApiError(response.status, undefined);
    }
    const payload = getResponseData(response.data) as
      { body?: Partial<TicketPdfResult> } | undefined;
    const parsed = payload?.body;
    const { added, pageCount, partial, tickets } = parsed ?? {};
    // reject legacy storage responses and out-of-contract imports
    if (
      !parsed ||
      !Array.isArray(tickets) ||
      tickets.length > 50 ||
      tickets.some(
        (code) => typeof code !== "string" || !code || code.length > 2048
      ) ||
      typeof added !== "number" ||
      !Number.isInteger(added) ||
      added < 0 ||
      added > tickets.length ||
      typeof pageCount !== "number" ||
      !Number.isInteger(pageCount) ||
      pageCount < 1 ||
      pageCount > 12 ||
      typeof partial !== "boolean" ||
      Object.keys(parsed).length !== 4
    ) {
      throw new Error("Invalid ticket PDF response");
    }
    return { added, pageCount, partial, tickets };
  };
  try {
    return await Promise.race([upload(), deadline]);
  } finally {
    clearTimeout(timer);
  }
};

/** Posts a small best-effort payload that may outlive a page transition. */
export const postKeepalive = async <T = Record<string, unknown>>(
  path: string,
  data: Record<string, unknown>,
  accessToken?: string
): Promise<T> => {
  const response = await request({
    data,
    headers: {
      "Content-Type": "application/json",
      ...getAuthHeader(accessToken),
    },
    method: "POST",
    url: path,
    webFetchExtra: { keepalive: true },
  });
  return await processResponse(response);
};

export const put = async <T = Record<string, unknown>>(
  path: string,
  data: Record<string, unknown>,
  accessToken?: string
): Promise<T> => {
  const response = await request({
    method: "PUT",
    url: path,
    headers: {
      "Content-Type": "application/json",
      ...getAuthHeader(accessToken),
    },
    data,
  });
  return await processResponse(response);
};

/** Performs an authenticated API delete without retaining request data. */
export const del = async <T = Record<string, unknown>>(
  path: string,
  data: Record<string, unknown>,
  accessToken?: string
): Promise<T> => {
  const response = await request({
    method: "DELETE",
    url: path,
    headers: {
      "Content-Type": "application/json",
      ...getAuthHeader(accessToken),
    },
    data,
  });
  return await processResponse(response);
};

export const useOnline = (): boolean => {
  // keep the first render anonymous and deterministic
  // after commit so document rendering never reads navigator.
  const [online, setOnline] = useState<boolean>(true);
  useEffect(() => {
    const updateOnline = () => setOnline(navigator.onLine);
    updateOnline();
    window.addEventListener("online", updateOnline);
    window.addEventListener("offline", updateOnline);
    return () => {
      window.removeEventListener("online", updateOnline);
      window.removeEventListener("offline", updateOnline);
    };
  }, []);
  return online;
};
