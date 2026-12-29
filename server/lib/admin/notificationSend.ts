import { readyAccountPushes } from "~/services/notifications/recipients";

import { sendPush } from "../push";

export type AdminNotificationMode = "broadcast" | "targeted" | "test";

export interface AdminNotificationInput {
  body: string;
  mode: AdminNotificationMode;
  subject?: string;
  title: string;
}

export interface AdminNotificationPreview {
  recipientCount: number;
}

// use the exact same verified device and consent filters for preview and send
const recipientsFor = async function* ({
  mode,
  subject,
  title,
  body,
}: AdminNotificationInput) {
  // never turn a missing target into a broadcast
  if (mode !== "broadcast" && !subject) {
    return;
  }
  yield* readyAccountPushes({
    data: {
      body,
      title,
      type: "admin-notice",
      url: process.env.BASE_URL ?? "/",
    },
    expiresAt: new Date(Date.now() + 5 * 60_000),
    subject: mode === "broadcast" ? undefined : subject,
  });
};

// count ready destinations without exposing targets
export const previewAdminNotification = async (
  input: Pick<AdminNotificationInput, "mode" | "subject">
): Promise<AdminNotificationPreview> => {
  let recipientCount = 0;
  const recipients = recipientsFor({ ...input, title: "", body: "" });
  // count pages without composing a provider message
  for (
    let next = await recipients.next();
    !next.done;
    next = await recipients.next()
  ) {
    recipientCount += 1;
  }
  return { recipientCount };
};

// await each verified destination submission through final custody
export const sendAdminNotification = async (
  input: AdminNotificationInput
): Promise<{
  acceptedCount: number;
  delivery: "not-confirmed";
  notSubmittedCount: number;
  recipientCount: number;
  unknownCount: number;
}> => {
  let unknownCount = 0;
  let notSubmittedCount = 0;
  let acceptedCount = 0;
  let recipientCount = 0;
  // preserve bounded sequential fanout for owner notices
  for await (const recipient of recipientsFor(input)) {
    recipientCount += 1;
    const result = await sendPush(recipient);
    // firebase acceptance never asserts device receipt
    if (result.providerSubmission === "accepted") {
      acceptedCount += 1;
    }
    // a lost provider response cannot count as definitively unsubmitted
    else if (result.providerSubmission === "unknown") {
      unknownCount += 1;
    } else {
      notSubmittedCount += 1;
    }
  }
  return {
    acceptedCount,
    delivery: "not-confirmed",
    notSubmittedCount,
    recipientCount,
    unknownCount,
  };
};
