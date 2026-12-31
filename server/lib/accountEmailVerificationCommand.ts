import { json } from "express";

// retain actual command bytes before the general json parser normalizes them
export const parseAccountEmailVerificationCommand = json({
  inflate: false,
  limit: 256,
  // reject an empty framed body before it can become an empty command object
  verify: (_request, _response, bytes) => {
    // both fixed-length and chunked empty requests lack an explicit command
    if (bytes.length === 0) {
      throw Object.assign(new Error("An explicit JSON command is required"), {
        status: 400,
      });
    }
  },
});
