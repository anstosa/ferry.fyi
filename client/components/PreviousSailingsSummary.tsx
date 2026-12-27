import React, { type ReactElement } from "react";

// keep native history disclosures consistent before and after hydration
export const PreviousSailingsSummary = ({
  count,
}: {
  count: number;
}): ReactElement => (
  <summary className="flex min-h-7 cursor-pointer list-none items-center justify-center px-4 py-1 text-center text-xs font-semibold text-gray-500 focus-visible:outline focus-visible:outline-2 focus-visible:outline-inset dark:text-gray-400 sm:px-6 [&::-webkit-details-marker]:hidden">
    <span className="group-open/older-sailings:hidden">
      Open {count} previous sailings
    </span>
    <span className="hidden group-open/older-sailings:inline">
      Hide previous sailings
    </span>
  </summary>
);
