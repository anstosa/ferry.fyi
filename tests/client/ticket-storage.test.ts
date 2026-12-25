import { describe, expect, it } from "vitest";

import {
  getReservationAccountCount,
  mergeEmailImportedTickets,
  normalizeTicketList,
  removeStoredTicket,
} from "../../client/views/Tickets/storage";
import type { StoredTicket } from "../../client/views/Tickets/storage";

describe("ticket storage normalization", () => {
  it("backfills a stable added date on existing tickets", () => {
    const existingTicket: StoredTicket = { id: "ticket-1", type: "ticket" };

    const [normalizedTicket] = normalizeTicketList(
      [existingTicket],
      1_754_392_800_000
    );

    expect(normalizedTicket).toEqual({
      addedAt: 1_754_392_800_000,
      id: "ticket-1",
      type: "ticket",
    });
    expect(normalizeTicketList([normalizedTicket], 2)[0]).toBe(
      normalizedTicket
    );
  });

  it("does not add a date to reservation accounts", () => {
    const reservation: StoredTicket = {
      id: "reservation-1",
      type: "reservation",
    };

    expect(normalizeTicketList([reservation], 123)).toEqual([reservation]);
    expect(getReservationAccountCount([reservation])).toBe(1);
  });

  it("removes a refreshed copy of the selected ticket by type and ID", () => {
    const selectedTicket: StoredTicket = {
      id: "ticket-1",
      type: "ticket",
    };
    const refreshedTicket: StoredTicket = {
      id: "ticket-1",
      name: "Refreshed ticket",
      type: "ticket",
    };
    const remainingTicket: StoredTicket = {
      id: "ticket-2",
      type: "ticket",
    };

    expect(
      removeStoredTicket([refreshedTicket, remainingTicket], selectedTicket)
    ).toEqual([remainingTicket]);
  });
});

// emailed barcodes remain account-scoped even without a live lookup
describe("email ticket projection", () => {
  const imported = "1100220033004400550066";
  const local: StoredTicket[] = [{ id: "device", type: "ticket" }];
  it("renders a saved import without fabricated upstream metadata", () => {
    const tickets = mergeEmailImportedTickets(
      local,
      [imported, "ordinary-code"],
      [imported, imported, "ordinary-code", "222222222222"]
    );
    expect(tickets).toEqual([
      ...local,
      { id: imported, type: "ticket", codeFormat: "barcode" },
    ]);
    expect(local).toHaveLength(1);
    expect(mergeEmailImportedTickets(local, undefined, undefined)).toEqual(
      local
    );
  });

  // a matching local copy wins without creating a duplicate
  it("preserves already displayed local details", () => {
    const ticket: StoredTicket = {
      id: imported,
      type: "ticket",
      name: "Existing ticket",
    };
    expect(mergeEmailImportedTickets([ticket], [imported], [imported])).toEqual(
      [ticket]
    );
  });
});
