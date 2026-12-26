#!/usr/bin/env bash
# publish ticket features only through explicit qualified release values
set -euo pipefail
# validate both independent build gates before publishing any customer bundle
for gate in TICKET_EMAIL_SETUP_ENABLED TICKET_PDF_UPLOAD_ENABLED; do
  # reject missing or malformed values instead of silently disabling a feature
  case "${!gate-}" in
    0|1) ;;
    *) echo "$gate must be 0 or 1" >&2; exit 1 ;;
  esac
done
