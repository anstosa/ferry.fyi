import fs from "node:fs";
import type { IncomingMessage, ServerResponse } from "node:http";

import { afterEach, describe, expect, it, vi } from "vitest";

import {
  rejectLegacyTicketPdf,
  ticketImportDevProxy,
} from "../../client/ticketImportDevProxy";

// keep test ca material separate from the actual local development session
afterEach(() => vi.restoreAllMocks());

describe("native ticket import development proxy", () => {
  // leave the normal api owner unchanged unless explicitly opted in
  it("is absent by default", () => {
    expect(ticketImportDevProxy({})).toEqual({});
  });

  // reject external targets and credentials before reading any private file
  it.each([
    "http://127.0.0.1:4041",
    "https://example.com:4041",
    "https://localhost:4041",
    "https://user:secret@127.0.0.1:4041",
    "https://127.0.0.1:4041/other",
    "https://127.0.0.1:4041/?x=1",
  ])("rejects unsafe target %s", (target) => {
    expect(() =>
      ticketImportDevProxy({
        BASE_URL: "https://dev.ferry.fyi",
        VITE_TICKET_IMPORT_PROXY_TARGET: target,
        VITE_TICKET_IMPORT_PROXY_CA: "/private/test-ca.pem",
      })
    ).toThrow("invalid native ticket import development proxy");
  });

  // account deletion and wallet bootstrap must follow the mail owner together
  it("routes only exact account, mail, device notification and PDF paths with verified TLS", () => {
    vi.spyOn(fs, "readFileSync").mockReturnValue(Buffer.from("test public ca"));
    const rules = ticketImportDevProxy({
      BASE_URL: "https://dev.ferry.fyi",
      VITE_TICKET_IMPORT_PROXY_TARGET: "https://127.0.0.1:4041",
      VITE_TICKET_IMPORT_PROXY_CA: "/private/test-ca.pem",
    });
    const [pattern, options] = Object.entries(rules)[0];
    const match = new RegExp(pattern);
    for (const path of [
      "/api/user",
      "/api/admin/users",
      "/api/Admin/Users/fixture-only",
      "/API/USER",
      "/api/User/",
      "/api/USER/tickets",
      "/api/Integrations/Ticket-Email",
      "/api/user?x=1",
      "/api/user/tickets",
      "/api/integrations/ticket-email",
      "/api/integrations/ticket-email/erase",
      "/api/notifications",
      "/api/notifications?fixture=1",
      "/API/Notifications/registration-challenges/confirm",
      "/api/notifications/account",
      "/api/notifications/current-trip",
    ]) {
      expect(match.test(path)).toBe(true);
    }
    for (const path of [
      "/api/users",
      "/api/user-other",
      "/api/tickets/123",
      "/api/tickets/parse-pdf",
      "/api/tickets/parse-pdf-extra",
      "/api/admin/content",
      "/api/integrations/ticket-email-other",
      "/api/notifications-other",
      "/api/notifications%2Faccount",
    ]) {
      expect(match.test(path)).toBe(false);
    }
    const [pdfPattern, pdfOptions] = Object.entries(rules)[1];
    expect(new RegExp(pdfPattern).test("/api/tickets/import-pdf-v1")).toBe(
      true
    );
    expect(
      new RegExp(pdfPattern).test("/api/tickets/import-pdf-v1-extra")
    ).toBe(false);
    expect(pdfOptions.proxyTimeout).toBe(45000);
    expect(Object.keys(rules)).toHaveLength(2);
    expect(options.proxyTimeout).toBe(25000);
    expect(options.secure).toBe(true);
    expect(options.changeOrigin).toBe(false);
    expect(options.target).toBe("https://127.0.0.1:4041");
  });

  // retire the old path before a compatibility target can consume its request body
  it("returns 410 without forwarding retired upload aliases", () => {
    const next = vi.fn();
    const writeHead = vi.fn();
    const end = vi.fn();
    const response = { writeHead, end } as unknown as ServerResponse;
    rejectLegacyTicketPdf(
      { url: "/API/Tickets/Parse-Pdf/?unused=1" } as IncomingMessage,
      response,
      next
    );
    expect(writeHead).toHaveBeenCalledWith(
      410,
      expect.objectContaining({
        "Cache-Control": "no-store",
        Connection: "close",
      })
    );
    expect(end).toHaveBeenCalledOnce();
    expect(next).not.toHaveBeenCalled();
    rejectLegacyTicketPdf(
      { url: "/api/tickets/import-pdf-v1" } as IncomingMessage,
      response,
      next
    );
    expect(next).toHaveBeenCalledOnce();
  });

  // never install the development route for a production browser build
  it("requires the development origin and a ca", () => {
    expect(() =>
      ticketImportDevProxy({
        BASE_URL: "https://ferry.fyi",
        VITE_TICKET_IMPORT_PROXY_TARGET: "https://127.0.0.1:4041",
      })
    ).toThrow();
  });
});
