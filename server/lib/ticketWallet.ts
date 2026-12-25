import type { Transaction } from "sequelize";
import type { TicketWalletCommand } from "shared/contracts/tickets";
import { isObject } from "shared/lib/objects";
import { getSavedTicketLookupId } from "shared/lib/tickets";

import {
  isApplicationTokenRevoked,
  lockSubjectAuthorization,
} from "~/lib/admin/sessionRevocation";
import { db } from "~/lib/db";

// validate one public subject-bound command
export const parseTicketWalletCommand = (
  input: unknown
): TicketWalletCommand | null => {
  // reject unrelated fields and malformed payloads
  if (
    !isObject(input) ||
    Object.keys(input).some(
      (key) => !["operationId", "action", "code"].includes(key)
    ) ||
    typeof input.operationId !== "string" ||
    !/^[a-zA-Z0-9._:-]{1,80}$/u.test(input.operationId) ||
    (input.action !== "add" && input.action !== "remove") ||
    typeof input.code !== "string" ||
    input.code.length === 0 ||
    input.code.trim() !== input.code ||
    Buffer.byteLength(input.code, "utf8") > 2_048 ||
    !/^[^\p{Cc}]+$/u.test(input.code)
  ) {
    return null;
  }
  return {
    action: input.action,
    code: input.code,
    operationId: input.operationId,
  };
};

// classify only explicit wallet database errors
export const ticketWalletErrorStatus = (
  error: unknown
): 400 | 401 | 409 | null => {
  const candidates = [
    error,
    isObject(error) ? error.original : null,
    isObject(error) ? error.parent : null,
  ];
  // inspect bounded sequelize wrappers
  for (const candidate of candidates) {
    // ignore unrelated error shapes
    if (!isObject(candidate)) {
      continue;
    }
    // preserve the revoked-session contract
    if (candidate.code === "PT401") {
      return 401;
    }
    // preserve the stale-wallet contract
    if (candidate.code === "PT409") {
      return 409;
    }
    // preserve the invalid-command contract
    if (candidate.code === "PT400") {
      return 400;
    }
  }
  return null;
};

// serialize settings mutations with account deletion and revocation
export const withTicketWalletSettingsWrite = <T>(
  subject: string,
  issuedAtSeconds: number,
  legacy: boolean,
  write: (transaction: Transaction) => Promise<T>
): Promise<T> =>
  db.transaction(async (transaction) => {
    await lockSubjectAuthorization(subject, transaction);
    // do not recreate data after account deletion wins the subject fence
    if (
      await isApplicationTokenRevoked(
        subject,
        issuedAtSeconds,
        new Date(),
        transaction,
        true
      )
    ) {
      throw Object.assign(new Error("Wallet authorization expired"), {
        code: "PT401",
      });
    }
    // mark only explicit old-client whole-list mutations
    if (legacy) {
      await db.query(
        "SELECT set_config('ferry.ticket_wallet_write', 'legacy', true)",
        { transaction }
      );
    }
    return write(transaction);
  });

// execute one idempotent wallet mutation under the deletion fence
export const mutateTicketWallet = async (
  subject: string,
  command: TicketWalletCommand,
  issuedAtSeconds: number
): Promise<void> => {
  await withTicketWalletSettingsWrite(
    subject,
    issuedAtSeconds,
    false,
    async (transaction) => {
      await db.query(
        "SELECT ferry_mutate_ticket_wallet(:subject, :operationId, :action, ARRAY[:code]::text[], :removeLookupId)",
        {
          replacements: {
            action: command.action,
            code: command.code,
            operationId: `manual:${command.operationId}`,
            removeLookupId:
              command.action === "remove"
                ? getSavedTicketLookupId(command.code)
                : null,
            subject,
          },
          transaction,
        }
      );
    }
  );
};
