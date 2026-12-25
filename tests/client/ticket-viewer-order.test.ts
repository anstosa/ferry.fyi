import { describe, expect, it } from "vitest";
import type { TicketStorage } from "shared/contracts/tickets";

import { getTicketNavigation } from "../../client/views/Tickets/navigation";

const first: TicketStorage = { type: "ticket", id: "synthetic-first" };
const second: TicketStorage = { type: "ticket", id: "synthetic-second" };
const third: TicketStorage = { type: "ticket", id: "synthetic-third" };

// keep gestures aligned with the same active and expanded-invalid wallet rows
describe("ticket viewer navigation order", () => {
  // begin and end boundaries never wrap to an unrelated entry
  it("follows wallet order without wrapping", () => {
    expect(getTicketNavigation([first, second, third], first)).toEqual({
      position: 1,
      total: 3,
      next: second,
      previous: undefined,
    });
    expect(getTicketNavigation([first, second, third], second)).toEqual({
      position: 2,
      total: 3,
      next: third,
      previous: first,
    });
    expect(getTicketNavigation([first, second, third], third)).toEqual({
      position: 3,
      total: 3,
      next: undefined,
      previous: second,
    });
  });

  // a lone item must not consume the multiple-ticket discovery hint
  it("has no directions for one or zero tickets", () => {
    expect(getTicketNavigation([first], first)).toEqual({
      position: 1,
      total: 1,
      next: undefined,
      previous: undefined,
    });
    expect(getTicketNavigation([first], null)).toEqual({
      position: 0,
      total: 0,
    });
  });

  // route groups can overlap but the viewer must not repeat a barcode
  it("deduplicates grouped tickets without reordering the wallet", () => {
    expect(getTicketNavigation([third, first, third, second], first)).toEqual({
      position: 2,
      total: 3,
      previous: third,
      next: second,
    });
  });

  // refreshed ticket objects keep the same navigation identity
  it("matches by type and code rather than object reference", () => {
    expect(
      getTicketNavigation([first, second], { ...first, name: "Refreshed" }).next
    ).toBe(second);
  });

  // a selected ticket that just became invalid remains closable and can reach active neighbors
  it("keeps only the currently opened hidden item at the end", () => {
    expect(getTicketNavigation([first, second], third)).toEqual({
      position: 3,
      total: 3,
      previous: second,
      next: undefined,
    });
    expect(getTicketNavigation([], third)).toEqual({
      position: 1,
      total: 1,
      previous: undefined,
      next: undefined,
    });
  });

  // navigation must not mutate the wallet arrays or selected data
  it("leaves input arrays unchanged", () => {
    const input = Object.freeze([first, second]);
    getTicketNavigation(input, third);
    expect(input).toEqual([first, second]);
  });
});
