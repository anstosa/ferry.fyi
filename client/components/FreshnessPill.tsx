import clsx from "clsx";
import React, {
  type ButtonHTMLAttributes,
  type HTMLAttributes,
  type ReactElement,
  useEffect,
  useState,
} from "react";

import { formatUpdatedAt } from "../../shared/lib/freshness";

interface FreshnessPillBaseProps {
  className?: string;
  labelPrefix?: string;
  now?: number;
  passive?: boolean;
  sourceUpdatedAt: number | null;
}

interface FreshnessPillButtonProps
  extends
    FreshnessPillBaseProps,
    Omit<ButtonHTMLAttributes<HTMLButtonElement>, "children" | "onClick"> {
  isRefreshing?: boolean;
  onClick: ButtonHTMLAttributes<HTMLButtonElement>["onClick"];
}

interface FreshnessPillStatusProps
  extends
    FreshnessPillBaseProps,
    Omit<HTMLAttributes<HTMLSpanElement>, "children"> {
  isRefreshing?: never;
  onClick?: never;
}

type FreshnessPillProps = FreshnessPillButtonProps | FreshnessPillStatusProps;

const baseClassName =
  "inline-flex w-fit items-center rounded-full border px-2 py-1 text-2xs font-bold " +
  "border-black bg-white text-black dark:border-white dark:bg-black dark:text-white";

// show source age with an optional precise label and refresh action
export const FreshnessPill = (
  props: FreshnessPillProps
): ReactElement | null => {
  const {
    className,
    labelPrefix = "Updated",
    now: fixedNow,
    passive = false,
    sourceUpdatedAt,
    ...elementProps
  } = props;
  const [currentNow, setCurrentNow] = useState(() => Date.now() / 1000);
  const now = fixedNow ?? currentNow;
  const label = formatUpdatedAt(sourceUpdatedAt, now, labelPrefix);
  const classes = clsx(baseClassName, className);

  // advance the label at each source-age minute boundary
  useEffect(() => {
    // fixed render clocks and unknown times do not need a timer
    if (
      fixedNow !== undefined ||
      sourceUpdatedAt === null ||
      !Number.isFinite(sourceUpdatedAt)
    ) {
      return undefined;
    }

    let timeout: number;
    // reschedule from the actual clock to avoid drift and stale age after polling
    const updateClock = (): void => {
      const clock = Date.now();
      setCurrentNow(clock / 1000);
      const elapsed = Math.max(0, clock - sourceUpdatedAt * 1000);
      const delay = Math.ceil(60_000 - (elapsed % 60_000));
      timeout = window.setTimeout(updateClock, delay);
    };
    updateClock();

    // stop the age clock when the source or component changes
    return () => {
      window.clearTimeout(timeout);
    };
  }, [fixedNow, sourceUpdatedAt]);

  if (!label) {
    return null;
  }

  if ("onClick" in elementProps && elementProps.onClick) {
    const { isRefreshing = false, onClick, ...buttonProps } = elementProps;

    return (
      <button
        {...buttonProps}
        aria-busy={isRefreshing}
        aria-label={`Refresh data. ${label}`}
        className={classes}
        disabled={isRefreshing || buttonProps.disabled}
        onClick={onClick}
        type="button"
      >
        {isRefreshing ? "Refreshing…" : label}
      </button>
    );
  }

  return (
    <span
      {...elementProps}
      aria-label={passive ? undefined : label}
      className={classes}
      role={passive ? undefined : "status"}
    >
      {label}
    </span>
  );
};
