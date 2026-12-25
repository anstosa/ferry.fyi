import React, { type ReactElement, useState } from "react";

interface TicketEmailResumeProps {
  onResume: () => Promise<void>;
}

// require explicit consent before reopening an erased mailbox
export const TicketEmailResume = ({
  onResume,
}: TicketEmailResumeProps): ReactElement => {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<"complete" | "failed" | null>(null);

  // never reopen a mailbox as a page-load side effect
  const resume = async (): Promise<void> => {
    // keep each confirmation single-flight
    if (busy) {
      return;
    }
    setBusy(true);
    setResult(null);
    // keep identity and provider failures out of rendered diagnostics
    try {
      await onResume();
      setResult("complete");
    } catch {
      setResult("failed");
    } finally {
      setBusy(false);
    }
  };

  return (
    <details className="mt-3 text-sm">
      <summary className="cursor-pointer font-semibold">
        Re-enable email imports after deletion
      </summary>
      <p className="mt-2">
        If you previously erased retained email tickets, you can enable future
        imports for your current verified account email. Previously erased
        receipts stay erased.
      </p>
      <button
        className="button button-secondary mt-3"
        type="button"
        onClick={resume}
        disabled={busy}
      >
        {busy ? "Enabling…" : "Enable future email imports"}
      </button>
      {/* disclose no mailbox state beyond the authorized action */}
      {result ? (
        <p className="mt-2" role={result === "failed" ? "alert" : "status"}>
          {result === "complete"
            ? "Future imports are enabled for your verified email."
            : "Could not enable imports. Sign in with your verified email and try again when email import is available."}
        </p>
      ) : null}
    </details>
  );
};
