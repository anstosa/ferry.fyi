import { createContext, useContext } from "react";
import type { AccountEmailVerification } from "shared/contracts/accountEmailVerification";

export type ResendVerificationState =
  "idle" | "sending" | "sent" | "rate-limited" | "unavailable" | "failed";

export interface AccountEmailVerificationState {
  checking: boolean;
  checkFailed: boolean;
  profile: AccountEmailVerification | null;
  resend: ResendVerificationState;
}

type AccountEmailVerificationContextValue = AccountEmailVerificationState & {
  refresh: () => Promise<void>;
  send: () => Promise<void>;
};

export const initialEmailVerification: AccountEmailVerificationState = {
  checking: false,
  checkFailed: false,
  profile: null,
  resend: "idle",
};

export const AccountEmailVerificationContext =
  createContext<AccountEmailVerificationContextValue>({
    ...initialEmailVerification,
    // keep server render and signed-out consumers inert
    refresh: () => Promise.resolve(),
    send: () => Promise.resolve(),
  });

// share the authoritative profile between account and navigation
export const useAccountEmailVerification = () =>
  useContext(AccountEmailVerificationContext);

// warn only when the signed-in account has an explicitly unverified email
export const hasUnverifiedEmail = (
  profile: AccountEmailVerification | null
): boolean => Boolean(profile?.email && profile.verified === false);
