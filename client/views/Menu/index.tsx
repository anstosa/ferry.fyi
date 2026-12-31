import { Browser } from "@capacitor/browser";
import { Share } from "@capacitor/share";
import clsx from "clsx";
import { AnimatePresence, motion } from "framer-motion";
import React, {
  type ReactElement,
  type SVGAttributes,
  useEffect,
  useState,
} from "react";
import { Link } from "react-router-dom";
import { isNull } from "shared/lib/identity";

import { ACCOUNT_EMAIL_WARNING } from "~/components/AccountMenuWarning";
import {
  hasUnverifiedEmail,
  useAccountEmailVerification,
} from "~/lib/accountEmailVerification";
import { type ShareSurface, trackUsefulEvent } from "~/lib/analytics";
import {
  getBrowserInstallPlatform,
  requestInstallPrompt,
} from "~/lib/appInstall";
import { getConfiguredAuth0RedirectUri, loginWithAppFlow } from "~/lib/auth";
import { useRequiredAuth0 } from "~/lib/auth0";
import { openCameraDetectionDebugger } from "~/lib/cameraDetectionDebugger";
import { isInstalledApp, useDevice } from "~/lib/device";
import { useFeatureFlags } from "~/lib/featureFlags";
import { stripSailingTripAddress } from "~/lib/sailingTrip";
import { colors } from "~/lib/theme";
import { stripTicketEmailCapability } from "~/lib/ticketEmailErase";
import logo from "~/static/images/icon_monochrome-256.png";
import AppStoreIcon from "~/static/images/icons/brands/app-store-ios.svg";
import GooglePlayIcon from "~/static/images/icons/brands/google-play.svg";
import AboutIcon from "~/static/images/icons/solid/address-card.svg";
import TicketIcon from "~/static/images/icons/solid/barcode-alt.svg";
import ScheduleIcon from "~/static/images/icons/solid/calendar-week.svg";
import DownloadIcon from "~/static/images/icons/solid/download.svg";
import SupporterIcon from "~/static/images/icons/solid/hand-heart.svg";
import SupportIcon from "~/static/images/icons/solid/question-circle.svg";
import DetectorIcon from "~/static/images/icons/solid/scanner-image.svg";
import ShareIcon from "~/static/images/icons/solid/share-alt.svg";
import TrophyIcon from "~/static/images/icons/solid/trophy.svg";
import UserIcon from "~/static/images/icons/solid/user.svg";
import AdminIcon from "~/static/images/icons/solid/user-shield.svg";

import { MenuItem } from "./MenuItem";

export interface ShareOptions {
  shareSurface?: ShareSurface;
  sharedText: string;
  shareButtonText: string;
}

interface Props {
  environment?: string;
  hasTopBanner: boolean;
  isOpen: boolean;
  onClose: () => void;
  onOpen: () => void;
  share?: ShareOptions;
  items?: MenuItem[];
}

// menu avatar
const Avatar = ({ className }: SVGAttributes<SVGElement>) => {
  const { user } = useRequiredAuth0();
  const [failedImageUrl, setFailedImageUrl] = useState<string | null>(null);

  // image failure fallback
  const handleImageError = () => setFailedImageUrl(user?.picture ?? null);

  // profile image guard
  if (user?.picture && failedImageUrl !== user.picture) {
    return (
      <img
        alt=""
        src={user.picture}
        className={clsx(
          className,
          "h-6 w-6 rounded object-cover overflow-hidden"
        )}
        onError={handleImageError}
      />
    );
  }
  return <UserIcon className={className} />;
};

// app navigation menu
export const Menu = ({
  environment = process.env.NODE_ENV,
  hasTopBanner,
  isOpen,
  onClose,
  onOpen,
  share,
  items = [],
}: Props): ReactElement | null => {
  const [shareMenuText, setShareMenuText] = useState<string>(
    share?.shareButtonText ?? "Share"
  );
  const [dragStart, setDragStart] = useState<number | null>(null);
  const [dragPosition, setDragPosition] = useState<number | null>(null);
  const device = useDevice();
  const {
    getAccessTokenSilently,
    isAuthenticated,
    loginWithPopup,
    loginWithRedirect,
    user,
  } = useRequiredAuth0();
  const needsVerification = hasUnverifiedEmail(
    useAccountEmailVerification().profile
  );
  const { leaderboardsEnabled } = useFeatureFlags();
  const [canShare, setShare] = useState<boolean>(false);
  const isOwner = user?.email === "anstosa@gmail.com";
  const detectorEnabled = isOwner && environment === "development";

  // detect native share support
  const initShare = async (): Promise<void> => {
    try {
      const { value: canShare } = await Share.canShare();
      setShare(canShare);
    } catch {
      // preserve diagnostics without logging provider errors or private share data
      console.warn("Share availability could not be checked");
      // unavailable share guard
      setShare(false);
    }
  };

  // open the authorized development detector
  const openDetector = async (): Promise<void> => {
    try {
      await openCameraDetectionDebugger(getAccessTokenSilently);
    } catch (error) {
      console.error("Failed to authorize camera detector", error);
    }
  };

  // share the current classified page
  const shareCurrentPage = async (): Promise<void> => {
    // missing share payload guard
    if (!share) {
      return;
    }
    try {
      await Share.share({
        title: "Ferry FYI",
        text: share.sharedText,
        url: `${process.env.BASE_URL}${location.pathname}${location.search}`,
        dialogTitle: share.sharedText,
      });
      // classified share guard
      if (share.shareSurface) {
        trackUsefulEvent("share_completed", {
          method: "share_sheet",
          surface: share.shareSurface,
        });
      }
      setShareMenuText("Shared!");
      // restore the share label
      setTimeout(() => setShareMenuText(share.shareButtonText), 5000);
    } catch (error) {
      console.error("Failed to share", error);
    }
  };

  // login route
  const login = async () => {
    // preserve current controls after url-only edits without router updates
    const authRedirectPath = stripTicketEmailCapability(
      stripSailingTripAddress(
        `${window.location.pathname}${window.location.search}${window.location.hash}`
      )
    );
    // native browser login
    if (device?.isNativeMobile) {
      await loginWithRedirect({
        appState: { redirectPath: authRedirectPath },
        authorizationParams: {
          redirect_uri: getConfiguredAuth0RedirectUri(),
        },
        openUrl: async (url) => {
          await Browser.open({ url });
        },
      });
    } else {
      await loginWithAppFlow({
        loginWithPopup,
        loginWithRedirect,
        options: {
          appState: { redirectPath: authRedirectPath },
          authorizationParams: {
            redirect_uri: getConfiguredAuth0RedirectUri(),
          },
        },
      });
    }
  };

  useEffect(() => {
    initShare();
  }, []);

  const topItems = items.filter(
    (item) => !("isBottom" in item) || !item.isBottom
  );
  const bottomItems = items.filter(
    (item) => "isBottom" in item && item.isBottom
  );

  let accountItem: MenuItem;
  // authenticated account route
  if (isAuthenticated) {
    accountItem = {
      Icon: Avatar,
      label: "Account",
      path: "/account",
      ...(needsVerification ? { warning: ACCOUNT_EMAIL_WARNING } : {}),
    };
  } else if (device?.platform === "ios") {
    // ios password login route
    accountItem = {
      Icon: UserIcon,
      label: "Log In",
      path: "/login",
    };
  } else {
    // direct login action
    accountItem = {
      Icon: UserIcon,
      label: "Log In",
      onClick: login,
    };
  }
  const platform = getBrowserInstallPlatform();
  let InstallIcon = DownloadIcon;
  if (platform === "android") {
    InstallIcon = GooglePlayIcon;
  } else if (platform === "ios") {
    InstallIcon = AppStoreIcon;
  }
  const installItem: MenuItem | null = isInstalledApp()
    ? null
    : {
        Icon: InstallIcon,
        label: "Install Ferry FYI",
        onClick: () => {
          onClose();
          requestInstallPrompt();
        },
      };
  const navigation: MenuItem[] = [
    {
      Icon: ScheduleIcon,
      label: "Schedule",
      path: "/",
    },
    {
      Icon: TicketIcon,
      label: "Tickets",
      path: "/tickets",
    },
    ...(leaderboardsEnabled
      ? [
          {
            Icon: TrophyIcon,
            label: "Leaderboards",
            path: "/leaderboards",
          } satisfies MenuItem,
        ]
      : []),
    ...topItems,
    ...(isOwner
      ? [{ Icon: AdminIcon, label: "Admin", path: "/admin" } satisfies MenuItem]
      : []),
    ...(detectorEnabled
      ? [
          {
            Icon: DetectorIcon,
            label: "Detector",
            onClick: openDetector,
          } satisfies MenuItem,
        ]
      : []),
    { isSpacer: true },
    ...(installItem ? [installItem] : []),
    accountItem,
    ...bottomItems,
    {
      Icon: AboutIcon,
      label: "About",
      path: "/about",
      isBottom: true,
    },
    {
      Icon: SupporterIcon,
      label: "Supporter",
      path: "/supporter",
      isBottom: true,
    },
    {
      Icon: SupportIcon,
      label: "Support",
      path: "/support",
      isBottom: true,
    },
  ];
  return (
    <AnimatePresence>
      <>
        {!isOpen && (
          <motion.div
            drag="x"
            dragElastic={0}
            dragMomentum={false}
            onDragStart={({ pageX }: MouseEvent) => {
              setDragStart(pageX);
              setDragPosition(pageX);
            }}
            onDrag={({ pageX }: MouseEvent) => {
              setDragPosition(pageX);
            }}
            onDragEnd={() => {
              if ((dragPosition ?? 0) > (dragStart ?? 0)) {
                onOpen();
              }
              setDragStart(null);
            }}
            dragConstraints={{
              top: 0,
              left: 0,
              right: 250,
              bottom: 0,
            }}
            className="h-screen w-2 fixed inset-y-0 left-0 z-30"
          />
        )}
        {isOpen && (
          <motion.div
            className={clsx(
              "fixed inset-0",
              isOpen ? "z-30" : "z-bottom pointer-events-none"
            )}
            initial={{ backdropFilter: "blur(0)", background: "transparent" }}
            animate={{
              backdropFilter: "blur(5px)",
              backgroundColor: colors.darken.low,
            }}
            exit={{ backdropFilter: "blur(0)", background: "transparent" }}
            transition={{ ease: "linear", type: "tween" }}
            onClick={onClose}
          />
        )}
        <motion.nav
          drag="x"
          dragElastic={0}
          dragMomentum={false}
          onDragStart={({ pageX, currentTarget }: MouseEvent) => {
            setDragStart(pageX);
            setDragPosition((currentTarget as HTMLElement)?.offsetLeft);
          }}
          onDrag={({ currentTarget }: MouseEvent) => {
            setDragPosition((currentTarget as HTMLElement)?.offsetLeft);
          }}
          onDragEnd={() => {
            if ((dragPosition ?? 0) < (dragStart ?? 0)) {
              onClose();
            }
            setDragStart(null);
            setDragPosition(null);
          }}
          initial={
            isOpen ? { left: `calc(-100% + ${dragPosition ?? 0}px)` } : {}
          }
          animate={
            // eslint-disable-next-line no-nested-ternary
            isNull(dragStart) ? (isOpen ? { left: 0 } : { left: "-100%" }) : {}
          }
          transition={{ ease: "easeOut", type: "tween" }}
          className={clsx(
            "animate",
            "flex flex-col",
            "bg-ferry-gradient text-white shadow-lg",
            "w-full max-w-xs",
            hasTopBanner ? "h-[calc(100vh-80px)]" : "h-screen",
            "fixed top-0 z-30 -left-full",
            // keep device safe insets without reserving space for the covered tab bar
            "pt-safe-top pl-safe-left pb-safe-bottom"
          )}
          style={{
            // align with the banner-adjusted page header
            top: hasTopBanner ? "80px" : 0,
            ...(isNull(dragStart)
              ? {}
              : { left: `calc(-100% + ${dragPosition ?? 0}px)` }),
          }}
          aria-label="Main navigation"
        >
          <div
            className={clsx(
              "h-16 w-full p-4",
              "text-2xl",
              "flex items-center",
              "border-b border-[rgba(255,255,255,0.12)]"
            )}
          >
            <Link to="/" className="flex items-center">
              <img
                alt="Ferry FYI"
                className="inline-block mr-4 w-10"
                height={40}
                src={logo}
                width={40}
              />
              {/* keep navigation branding outside the page heading outline */}
              <span className="font-bold">Ferry FYI</span>
            </Link>
            <div className="flex-grow" />
            {share && canShare && (
              <div
                className="w-10 h-10 cursor-pointer text-md flex justify-center items-center"
                onClick={shareCurrentPage}
                aria-label={shareMenuText}
              >
                <ShareIcon />
              </div>
            )}
          </div>
          <div
            className={clsx(
              "overflow-y-auto scrolling-touch",
              "flex-grow flex flex-col"
            )}
          >
            <ul className="flex flex-col items-start flex-grow">
              {navigation.map((item, index) => (
                <MenuItem item={item} key={index} />
              ))}
            </ul>
          </div>
        </motion.nav>
      </>
    </AnimatePresence>
  );
};
