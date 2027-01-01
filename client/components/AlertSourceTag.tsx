/* eslint prettier/prettier: ["error", { "trailingComma": "none" }] */
import React, { type ReactElement } from "react";

const alertTagClassName =
  "rounded-full border border-blue-dark px-2 py-1 text-xs font-bold text-blue-dark dark:border-[#6fb8c8] dark:text-[#b8e4f0]";

// identify the publisher consistently across the combined alert list
export const AlertSourceTag = ({
  source
}: {
  source: "WSF" | "Ferry FYI" | "NWS";
}): ReactElement => <span className={alertTagClassName}>{source}</span>;

// distinguish systemwide notices from alerts scoped to the selected route
export const AllTerminalsTag = (): ReactElement => (
  <span className={alertTagClassName}>All terminals</span>
);
