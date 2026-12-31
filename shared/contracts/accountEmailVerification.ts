export interface AccountEmailVerification {
  email: string | null;
  verified: boolean;
}

export interface AccountEmailVerificationResult {
  status: "sent" | "already-verified";
}

// publish the same closed command accepted by both authenticated handlers
export const accountEmailVerificationCommandSchema = {
  additionalProperties: false,
  maxProperties: 0,
  type: "object",
};

// preserve unknown email addresses separately from authoritative verification
export const accountEmailVerificationSchema = {
  additionalProperties: false,
  properties: {
    email: { type: ["string", "null"] },
    verified: { type: "boolean" },
  },
  required: ["email", "verified"],
  type: "object",
};

// provider acceptance remains distinct from a verified mailbox
export const accountEmailVerificationResultSchema = {
  additionalProperties: false,
  properties: {
    status: { enum: ["sent", "already-verified"], type: "string" },
  },
  required: ["status"],
  type: "object",
};
