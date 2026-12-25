import React, { type ReactElement, useState } from "react";

interface TicketEmailDevEraseProps {
  onErase: () => Promise<void>;
}

// erase retained development mail only after an explicit verified account action
export const TicketEmailDevErase = ({
  onErase,
}: TicketEmailDevEraseProps): ReactElement => {
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<"complete" | "failed" | null>(null);
  // keep destructive confirmation single flight without displaying private provider errors
  const erase = async (): Promise<void> => {
    if (busy) {
      return;
    }
    setBusy(true);
    setResult(null);
    try {
      await onErase();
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
        Erase retained development email tickets
      </summary>
      <p className="mt-2">
        Erase receipt emails and pending tickets for your verified email in dev
        and pause future email imports. Tickets already saved in your wallet
        stay there. This does not delete your Ferry FYI account.
      </p>
      <button
        type="button"
        className="button button-secondary mt-3"
        disabled={busy}
        onClick={erase}
      >
        {busy ? "Erasing…" : "Erase retained dev mail and pending tickets"}
      </button>
      {/* never reveal a mailbox state before verified authorization */}
      {result ? (
        <p className="mt-2" role={result === "failed" ? "alert" : "status"}>
          {result === "complete"
            ? "Retained dev mail and pending tickets erased. Existing wallet tickets are unchanged. Future imports are paused until you re-enable them."
            : "Could not erase retained mail. Sign in with your verified email and try again."}
        </p>
      ) : null}
    </details>
  );
};
