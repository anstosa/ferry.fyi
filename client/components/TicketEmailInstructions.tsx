import React, { type ReactElement } from "react";

interface TicketEmailInstructionsProps {
  available?: boolean;
  development?: boolean;
}

// keep unqualified delivery settings out of public setup
export const TicketEmailInstructions = ({
  available = process.env.TICKET_EMAIL_SETUP_ENABLED === "1",
  development = process.env.BASE_URL === "https://dev.ferry.fyi",
}: TicketEmailInstructionsProps): ReactElement => (
  <div className="rounded-xl border border-gray-200 p-4 dark:border-white/10">
    <h3 className="text-sm font-extrabold">Email ticket import</h3>
    {/* distinguish implementation from live mailbox availability */}
    {available ? (
      <details className="mt-2 text-sm leading-relaxed">
        <summary className="cursor-pointer font-semibold">
          Add tickets from your Wave2Go ticket PDFs
        </summary>
        {/* do not promise customer delivery from the development runtime */}
        {development ? (
          <p className="mt-3 rounded-lg bg-amber-50 p-3 text-amber-950 dark:bg-amber-950 dark:text-amber-100">
            Development import is enabled. Forward a supported receipt from your
            verified Ferry FYI email to <strong>tickets@ferry.fyi</strong> to
            test it here. Tickets are imported only in development. Outbound
            receipt forwarding is disabled in dev; keep your normal Wave2Go
            delivery email.
          </p>
        ) : null}
        {/* only production setup can promise original receipt forwarding */}
        {development ? null : (
          <ol className="mt-3 list-decimal space-y-2 pl-5">
            <li>
              Sign in to Ferry FYI and verify your email address. Use that same
              address as the customer or billing email in your Wave2Go receipt.
            </li>
            <li>
              In Wave2Go, choose <strong>tickets@ferry.fyi</strong> as the
              ticket delivery email, keeping your own customer or billing email
              unchanged. Only use automatic delivery when those addresses can be
              set separately.
            </li>
            <li>
              We add the ticket codes from eligible attached PDFs to your
              account and forward the original receipt to its customer email. If
              you have not signed up yet, we keep the ticket codes and add them
              after you sign up and verify that email address.
            </li>
          </ol>
        )}
        <p className="mt-3">
          Prefer forwarding? Forward your Wave2Go receipt and its PDF
          attachments to <strong>tickets@ferry.fyi</strong> from your verified
          Ferry FYI email. Forwarded tickets go to the forwarding sender’s
          account.
        </p>
        {/* explain production feedback without promising outbound mail in development */}
        {development ? null : (
          <p className="mt-2">
            If we receive your forward but cannot read all the ticket codes or
            match a verified account, we send a status email with next steps.
            After you verify the same email address, retained tickets import
            automatically; you do not need to forward them again.
          </p>
        )}
        <p className="mt-2 text-xs text-gray-600 dark:text-gray-300">
          Email import reads ticket barcodes and QR codes from eligible Wave2Go
          ticket PDFs, including multiple pages and attachments, and does not
          keep the PDFs. Only numeric ticket numbers are imported from email; QR
          links are not. Screenshots, photos and other ticket providers are not
          supported by email import. Password-protected PDFs and PDFs that do
          not allow printing are not imported.
        </p>
      </details>
    ) : (
      <p className="mt-2 text-sm text-gray-600 dark:text-gray-300">
        Email import is not active yet. Keep your current Wave2Go delivery email
        and use the existing ticket tools until setup becomes available.
      </p>
    )}
  </div>
);
