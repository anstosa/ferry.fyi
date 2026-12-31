import React, { type ReactElement } from "react";

import WarningIcon from "~/static/images/icons/solid/exclamation-triangle.svg";

export const ACCOUNT_EMAIL_WARNING = "Email needs verification";

// keep the warning overlay out of the menu button's layout and focus order
export const AccountMenuWarning = (): ReactElement => (
  <span
    aria-hidden="true"
    className="pointer-events-none absolute -right-2 -top-2 rounded-full bg-blue-dark p-0.5 text-yellow-medium"
  >
    <WarningIcon className="h-3 w-3" />
  </span>
);
