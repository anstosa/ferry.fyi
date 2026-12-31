import React, { type ReactElement } from "react";

import {
  hasUnverifiedEmail,
  type ResendVerificationState,
  useAccountEmailVerification,
} from "~/lib/accountEmailVerification";

const resendMessages: Partial<Record<ResendVerificationState, string>> = {
  failed: "We couldn’t send a verification email. Try again.",
  "rate-limited": "Please wait a few minutes before requesting another email.",
  sent: "Check your inbox and spam folder for the verification link.",
  unavailable:
    "Verification emails are unavailable right now. Try again later.",
};

// keep unverified status and actions beneath the account id
export const AccountEmailVerification = (): ReactElement => {
  const { checking, checkFailed, profile, refresh, resend, send } =
    useAccountEmailVerification();
  const needsVerification = hasUnverifiedEmail(profile);
  const sending = resend === "sending";
  const message = resendMessages[resend];
  let unknownMessage = "Verification status is unavailable.";
  // distinguish slow and failed status lookups
  if (checking) {
    unknownMessage = "Checking verification status…";
  } else if (checkFailed) {
    unknownMessage = "We couldn’t check your email verification status.";
  }

  return (
    <div className="mt-2 text-sm">
      {needsVerification && (
        <p className="font-semibold text-yellow-medium">Unverified</p>
      )}
      {!profile && <p className="text-white/80">{unknownMessage}</p>}
      {profile && !profile.email && (
        <p className="text-white/80">
          There is no email address on this account.
        </p>
      )}
      <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1">
        {needsVerification && (
          <button
            className="min-h-11 rounded-lg border border-white/40 px-3 py-2 text-xs font-bold text-white hover:bg-white/10 disabled:opacity-60"
            disabled={sending || checking}
            onClick={send}
            type="button"
          >
            {sending
              ? "Sending verification email…"
              : "Resend verification email"}
          </button>
        )}
        <button
          className="min-h-11 text-left text-xs font-bold text-white/90 underline underline-offset-2 disabled:opacity-60"
          disabled={sending || checking}
          onClick={refresh}
          type="button"
        >
          {checking ? "Checking…" : "Check verification status"}
        </button>
      </div>
      {message && (
        <p
          className="mt-2 text-xs text-white/90"
          role={resend === "sent" ? "status" : "alert"}
        >
          {message}
        </p>
      )}
    </div>
  );
};
