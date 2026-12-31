import { type AppState, Auth0Provider } from "@auth0/auth0-react";
import { Capacitor } from "@capacitor/core";
import { Settings } from "luxon";
import React, { useEffect } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import type { PublicSsrHostProfile } from "shared/lib/ssrRouteMatch";

import { App } from "~/App";
import { AutomaticEnrollmentIdentityCoordinator } from "~/components/AutomaticEnrollmentIdentityCoordinator";
import { CameraDetectionDebuggerAuthorization } from "~/components/CameraDetectionDebuggerAuthorization";
import { ErrorBoundary } from "~/components/ErrorBoundary";
import { AccountEmailVerificationProvider } from "~/lib/accountEmailVerificationProvider";
import { getAuth0ReturnPath, getConfiguredAuth0RedirectUri } from "~/lib/auth";
import { FeatureFlagProvider } from "~/lib/featureFlags";
import { AppRenderProvider } from "~/lib/renderContext";
import { stripSailingTripAddress } from "~/lib/sailingTrip";
import { SupporterProvider } from "~/lib/supporterProvider";
import { initializeTheme } from "~/lib/theme";
import { stripTicketEmailCapability } from "~/lib/ticketEmailErase";
import { UserProvider } from "~/lib/user";
import { initializeServiceWorker } from "~/lib/worker";

const BrowserRuntimeEffects = (): null => {
  useEffect(() => {
    Settings.defaultZone = "America/Los_Angeles";
    const cleanupTheme = initializeTheme();
    const cleanupWorker = initializeServiceWorker();
    return () => {
      cleanupWorker();
      cleanupTheme();
    };
  }, []);
  return null;
};

const BrowserRenderContext = ({
  children,
  hostProfile,
}: React.PropsWithChildren<{ hostProfile: PublicSsrHostProfile }>) => {
  const location = useLocation();
  return (
    <AppRenderProvider
      value={{
        clock: () => Date.now(),
        hasInjectedRequest: true,
        platform: Capacitor.getPlatform() as "android" | "ios" | "web",
        requestUrl: stripTicketEmailCapability(
          stripSailingTripAddress(window.location.href)
        ),
        runtime: "browser",
        seoBaseUrl: window.location.origin,
        seoHost: hostProfile,
        seoPathname: location.pathname,
      }}
    >
      {children}
    </AppRenderProvider>
  );
};

// mount the authenticated browser application
export const BrowserPhase = ({
  hostProfile,
  suspendInitialRoute,
}: {
  hostProfile: PublicSsrHostProfile;
  suspendInitialRoute: boolean;
}): React.ReactElement => {
  const navigate = useNavigate();
  // restore the route that initiated standalone redirect login
  const handleRedirectCallback = (appState?: AppState): void => {
    navigate(getAuth0ReturnPath(appState), {
      replace: true,
    });
  };
  if (
    !process.env.AUTH0_DOMAIN ||
    !process.env.AUTH0_CLIENT_ID ||
    !process.env.AUTH0_CLIENT_AUDIENCE ||
    !process.env.AUTH0_CLIENT_REDIRECT
  ) {
    throw Error("Auth0 environment variables are not set");
  }
  return (
    <>
      <BrowserRuntimeEffects />
      <ErrorBoundary
        className="m-4"
        fallbackTitle="Ferry FYI crashed"
        fallbackMessage="The app shell hit an unexpected error. Reload the page to start fresh."
      >
        <BrowserRenderContext hostProfile={hostProfile}>
          <Auth0Provider
            domain={process.env.AUTH0_DOMAIN}
            clientId={process.env.AUTH0_CLIENT_ID}
            authorizationParams={{
              audience: process.env.AUTH0_CLIENT_AUDIENCE,
              redirect_uri: getConfiguredAuth0RedirectUri(
                Capacitor.getPlatform()
              ),
              scope: "openid profile email read:current_user offline_access",
            }}
            cacheLocation="localstorage"
            onRedirectCallback={handleRedirectCallback}
            useRefreshTokens
            useRefreshTokensFallback
          >
            <AutomaticEnrollmentIdentityCoordinator />
            <CameraDetectionDebuggerAuthorization />
            <FeatureFlagProvider>
              <UserProvider>
                <AccountEmailVerificationProvider>
                  <SupporterProvider>
                    <App suspendInitialRoute={suspendInitialRoute} />
                  </SupporterProvider>
                </AccountEmailVerificationProvider>
              </UserProvider>
            </FeatureFlagProvider>
          </Auth0Provider>
        </BrowserRenderContext>
      </ErrorBoundary>
    </>
  );
};
