import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  mutateTicketWallet,
  parseTicketWalletCommand,
  ticketWalletErrorStatus,
  withTicketWalletSettingsWrite,
} from "../../server/lib/ticketWallet";

const database = vi.hoisted(() => ({ query: vi.fn(), transaction: vi.fn() }));
vi.mock("~/lib/db", () => ({ db: database }));
const authorization = vi.hoisted(() => ({
  lockSubjectAuthorization: vi.fn(),
  isApplicationTokenRevoked: vi.fn(),
}));
vi.mock("~/lib/admin/sessionRevocation", () => authorization);

// exercise only the public wallet adapter
describe("ticket wallet database adapter", () => {
  // reset bounded database witnesses
  beforeEach(() => {
    database.query.mockReset().mockResolvedValue([[], {}]);
    // emulate the owned transaction without a server
    database.transaction
      .mockReset()
      .mockImplementation((write) => write({ id: "fixture" }));
    authorization.lockSubjectAuthorization
      .mockReset()
      .mockResolvedValue(undefined);
    authorization.isApplicationTokenRevoked
      .mockReset()
      .mockResolvedValue(false);
  });

  // forbid privileged actions and ownership fields
  it("admits only one bounded public command", () => {
    const command = {
      action: "add",
      code: "fixture",
      operationId: "fixture:1",
    };
    expect(parseTicketWalletCommand(command)).toEqual(command);
    expect(
      parseTicketWalletCommand({ ...command, action: "import" })
    ).toBeNull();
    expect(
      parseTicketWalletCommand({ ...command, subject: "other" })
    ).toBeNull();
    expect(parseTicketWalletCommand({ ...command, code: "\r\n" })).toBeNull();
    expect(
      parseTicketWalletCommand({ ...command, code: "😀".repeat(513) })
    ).toBeNull();
    expect(
      parseTicketWalletCommand({ ...command, operationId: "x".repeat(81) })
    ).toBeNull();
  });

  // keep public operation ids outside the import namespace
  it("binds the subject and derives the removal lookup id", async () => {
    await mutateTicketWallet(
      "auth0|fixture",
      {
        action: "remove",
        code: "fixture",
        operationId: "receipt:collision",
      },
      123
    );
    expect(database.query).toHaveBeenCalledWith(
      expect.stringContaining("ferry_mutate_ticket_wallet"),
      {
        replacements: {
          action: "remove",
          code: "fixture",
          operationId: "manual:receipt:collision",
          removeLookupId: "fixture",
          subject: "auth0|fixture",
        },
        transaction: { id: "fixture" },
      }
    );
  });

  // do not widen unrelated database errors
  it("recognizes only fixed wallet error codes", () => {
    expect(ticketWalletErrorStatus({ original: { code: "PT409" } })).toBe(409);
    expect(ticketWalletErrorStatus({ parent: { code: "PT400" } })).toBe(400);
    expect(
      ticketWalletErrorStatus({ message: "ticket_wallet_changed" })
    ).toBeNull();
    expect(ticketWalletErrorStatus(null)).toBeNull();
  });

  // keep legacy write intent local to the guarded transaction
  it("sets legacy intent before executing the mutation", async () => {
    const transaction = { id: "fixture-transaction" };
    // emulate a transaction without opening a database
    database.transaction.mockImplementation((write) => write(transaction));
    // witness the command after its transaction-local guard
    const write = vi.fn(async (received) => {
      expect(database.query).toHaveBeenCalledWith(
        expect.stringContaining("set_config"),
        { transaction }
      );
      expect(received).toBe(transaction);
      return "complete";
    });
    await expect(
      withTicketWalletSettingsWrite("auth0|fixture", 123, true, write)
    ).resolves.toBe("complete");
    expect(write).toHaveBeenCalledOnce();
    expect(authorization.lockSubjectAuthorization).toHaveBeenCalledWith(
      "auth0|fixture",
      transaction
    );
    expect(authorization.isApplicationTokenRevoked).toHaveBeenCalledWith(
      "auth0|fixture",
      123,
      expect.any(Date),
      transaction,
      true
    );
  });
});
