import clsx from "clsx";
import React, { FunctionComponent, PropsWithChildren, useState } from "react";

import {
  ACCOUNT_EMAIL_WARNING,
  AccountMenuWarning,
} from "~/components/AccountMenuWarning";
import { OnboardSailingBanner } from "~/components/OnboardSailingBanner";
import { ReloadButton } from "~/components/ReloadButton";
import {
  hasUnverifiedEmail,
  useAccountEmailVerification,
} from "~/lib/accountEmailVerification";
import { trackEvent } from "~/lib/analytics";
import MenuIcon from "~/static/images/icons/solid/bars.svg";
import { Menu, ShareOptions } from "~/views/Menu";

import { MenuItem } from "./Menu/MenuItem";

interface WrapHeaderProps {
  hasTopBanner: boolean;
}

const WrapHeader: FunctionComponent<PropsWithChildren<WrapHeaderProps>> = ({
  children,
  hasTopBanner,
}) => (
  <header
    className={clsx(
      "fixed inset-x-0 z-20",
      "bg-ferry-header-gradient text-white",
      "w-full border-b border-[rgba(255,255,255,0.12)] shadow-lg h-16",
      "flex justify-center",
      "pr-safe-right pl-safe-left mt-safe-top"
    )}
    style={{ top: hasTopBanner ? "80px" : 0 }}
  >
    <div className={clsx("mx-auto w-full max-w-6xl p-4", "flex items-center")}>
      {children}
    </div>
  </header>
);

interface Props {
  isReloading?: boolean;
  share?: ShareOptions;
  items?: MenuItem[];
}

export const Header: FunctionComponent<PropsWithChildren<Props>> = (props) => {
  const { isReloading, children, share, items } = props;
  const [isMenuOpen, setMenuOpen] = useState<boolean>(false);
  const [hasTopBanner, setHasTopBanner] = useState<boolean>(false);
  const needsVerification = hasUnverifiedEmail(
    useAccountEmailVerification().profile
  );
  const menuLabel = needsVerification
    ? `Open Menu, ${ACCOUNT_EMAIL_WARNING}`
    : "Open Menu";

  // open app navigation from either header control
  const openNav = () => {
    setMenuOpen(true);
    trackEvent("Navigation", "Open Menu");
  };

  return (
    <>
      {/* reserve native top inset */}
      <div className="h-safe-top w-full flex-shrink-0" />
      <div
        className={clsx(
          "fixed top-0 inset-x-0 z-20",
          "h-safe-top",
          "bg-ferry-header-gradient"
        )}
      />
      <Menu
        hasTopBanner={hasTopBanner}
        isOpen={isMenuOpen}
        onClose={() => {
          setMenuOpen(false);
          trackEvent("Navigation", "Close Menu");
        }}
        onOpen={openNav}
        share={share}
        items={items}
      />
      <OnboardSailingBanner onVisibilityChange={setHasTopBanner} />
      <WrapHeader hasTopBanner={hasTopBanner}>
        <div className="relative mr-4 inline-flex shrink-0">
          {isReloading ? (
            <ReloadButton
              ariaLabel={menuLabel}
              isReloading={isReloading}
              onClick={openNav}
            />
          ) : (
            <button
              aria-label={menuLabel}
              className="inline-flex cursor-pointer text-2xl"
              onClick={openNav}
              type="button"
            >
              <MenuIcon aria-hidden="true" />
            </button>
          )}
          {needsVerification && <AccountMenuWarning />}
        </div>
        {children}
      </WrapHeader>
      <div
        className={clsx(
          hasTopBanner ? "h-[144px]" : "h-16",
          "w-full flex-shrink-0",
          "bg-day-normal-light dark:bg-night-normal-dark"
        )}
      />
    </>
  );
};
