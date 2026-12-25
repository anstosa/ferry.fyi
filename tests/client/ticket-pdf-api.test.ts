// @vitest-environment jsdom

import { Capacitor, CapacitorHttp } from "@capacitor/core";
import { afterEach, describe, expect, it, vi } from "vitest";

import { postTicketPdf } from "../../client/lib/api";

// expose the lazy native plugin methods to the isolated transport fixture
vi.mock("@capacitor/core", () => ({
  Capacitor: { isNativePlatform: () => false },
  CapacitorHttp: {
    request: () => Promise.reject(new Error("Unmocked native request")),
  },
}));

const TOKEN = "test-account-token";
const IMPORTED = {
  tickets: ["111000222333444555", "qr:https%3A%2F%2Fexample.test%2Ft"],
  added: 1,
  pageCount: 2,
  partial: false,
};

// make a small binary fixture that would be corrupted by utf8 conversion
const pdf = (): File =>
  new File([new Uint8Array([0x25, 0x50, 0x44, 0x46, 0xff, 0x00])], "test.pdf");

// return a response from the private import endpoint
const response = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify({ body }), { status });

describe("ticket pdf api", () => {
  // restore all request transports and environment settings
  afterEach(() => {
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.unstubAllEnvs();
    vi.useRealTimers();
  });

  // preserve the full binary file in a same-origin request
  it("uploads a raw file with explicit authorization and no ambient credentials", async () => {
    vi.spyOn(Capacitor, "isNativePlatform").mockReturnValue(false);
    const fetch = vi.fn().mockResolvedValue(response(IMPORTED));
    vi.stubGlobal("fetch", fetch);
    const file = pdf();
    await expect(postTicketPdf(file, TOKEN)).resolves.toEqual(IMPORTED);
    expect(fetch).toHaveBeenCalledExactlyOnceWith(
      "/api/tickets/import-pdf-v1",
      {
        method: "POST",
        body: file,
        headers: {
          "Content-Type": "application/pdf",
          Authorization: `Bearer ${TOKEN}`,
        },
        credentials: "omit",
        redirect: "error",
        signal: expect.any(AbortSignal),
      }
    );
  });

  // confirm that native transport decodes base64 back to exact bytes
  it("loads the native file bridge with the configured API origin", async () => {
    vi.spyOn(Capacitor, "isNativePlatform").mockReturnValue(true);
    vi.stubEnv("BASE_URL", "https://ferry.fyi");
    const request = vi.spyOn(CapacitorHttp, "request").mockResolvedValue({
      data: { body: { ...IMPORTED, pageCount: 1 } },
      status: 200,
      headers: {},
      url: "https://ferry.fyi/api/tickets/import-pdf-v1",
    });
    await postTicketPdf(pdf(), TOKEN);
    expect(request).toHaveBeenCalledWith(
      expect.objectContaining({
        data: "JVBERv8A",
        dataType: "file",
        disableRedirects: true,
        headers: {
          "Content-Type": "application/pdf",
          Authorization: `Bearer ${TOKEN}`,
        },
        method: "POST",
        url: "https://ferry.fyi/api/tickets/import-pdf-v1",
      })
    );
  });

  // reject invalid file sizes without dispatching a request
  it("preflights empty and over-limit files", async () => {
    const fetch = vi.fn();
    vi.stubGlobal("fetch", fetch);
    const oversized = pdf();
    Object.defineProperty(oversized, "size", { value: 20 * 1024 * 1024 + 1 });
    await expect(postTicketPdf(oversized, TOKEN)).rejects.toMatchObject({
      status: 413,
    });
    await expect(
      postTicketPdf(new File([], "empty.pdf"), TOKEN)
    ).rejects.toMatchObject({
      status: 400,
    });
    expect(fetch).not.toHaveBeenCalled();
  });

  // reject malformed results and retain unsupported input status
  it("rejects out-of-contract imports and surfaces unsupported PDF refusal", async () => {
    vi.spyOn(Capacitor, "isNativePlatform").mockReturnValue(false);
    const invalid = [
      { codes: ["untrusted"], partial: false },
      { documentId: "00000000-0000-0000-0000-000000000001", pageCount: 2 },
      { ...IMPORTED, added: 3 },
      { ...IMPORTED, tickets: [""] },
      { ...IMPORTED, pageCount: 13 },
      { ...IMPORTED, extra: true },
    ];
    const fetch = vi.fn();
    for (const body of invalid) {
      fetch.mockResolvedValueOnce(response(body));
    }
    fetch
      .mockResolvedValueOnce(response(IMPORTED, 201))
      .mockResolvedValueOnce(response({ error: "unsupported_pdf" }, 422));
    vi.stubGlobal("fetch", fetch);
    for (const _body of invalid) {
      await expect(postTicketPdf(pdf(), TOKEN)).rejects.toThrow(
        "Invalid ticket PDF response"
      );
    }
    // only a committed import acknowledges tickets
    await expect(postTicketPdf(pdf(), TOKEN)).rejects.toMatchObject({
      status: 201,
    });
    await expect(postTicketPdf(pdf(), TOKEN)).rejects.toMatchObject({
      status: 422,
    });
  });

  // send proof-bound authorization only on the same fixed route
  it("supports explicit DPoP proof headers", async () => {
    const fetch = vi.fn().mockResolvedValue(response(IMPORTED));
    vi.stubGlobal("fetch", fetch);
    await postTicketPdf(pdf(), TOKEN, "synthetic-proof");
    expect(fetch).toHaveBeenCalledExactlyOnceWith(
      "/api/tickets/import-pdf-v1",
      expect.objectContaining({
        headers: {
          "Content-Type": "application/pdf",
          Authorization: `DPoP ${TOKEN}`,
          DPoP: "synthetic-proof",
        },
      })
    );
  });

  // do not leave a browser upload alive past its parent deadline
  it("aborts a stalled browser request at 55 seconds", async () => {
    vi.useFakeTimers();
    const fetch = vi.fn(() => new Promise<Response>(() => undefined));
    vi.stubGlobal("fetch", fetch);
    const result = postTicketPdf(pdf(), TOKEN);
    const failure = expect(result).rejects.toMatchObject({ status: 503 });
    await vi.advanceTimersByTimeAsync(55_000);
    await failure;
    expect(fetch.mock.calls).toHaveLength(1);
    const request = fetch.mock.calls[0] as unknown as [string, RequestInit];
    expect(request[1].signal?.aborted).toBe(true);
  });
});
