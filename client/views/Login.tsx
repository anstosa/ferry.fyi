import { useAuth0 } from "@auth0/auth0-react";
import { Browser } from "@capacitor/browser";
import React, { type ReactElement, useState } from "react";
import { Link, Navigate, useLocation } from "react-router-dom";
import { AUTH0_DATABASE_CONNECTION } from "shared/contracts/iosMigration";
import { getSeoMetadata } from "shared/lib/seo";

import { AuthPageShell } from "~/components/AuthPageShell";
import { SeoHelmet } from "~/components/SeoHelmet";
import { getConfiguredAuth0RedirectUri, loginWithAppFlow } from "~/lib/auth";
import { useAppRenderContext } from "~/lib/renderContext";

/** Starts the existing provider flow for account or Tickets sign-in. */
export const Login = (): ReactElement => {
  const { isAuthenticated, isLoading, loginWithPopup, loginWithRedirect } =
    useAuth0();
  const { platform } = useAppRenderContext();
  const location = useLocation();
  const tickets =
    new URLSearchParams(location.search).get("returnTo") === "tickets";
  // retain the default account login and the iOS database connection
  const passwordOnly = platform === "ios" || !tickets;
  const returnPath = tickets ? "/tickets" : "/account";
  const [error, setError] = useState<string>();

  // launch native or browser sign-in with a fixed in-app return target
  const logIn = async (): Promise<void> => {
    setError(undefined);
    try {
      const options = {
        appState: { redirectPath: returnPath },
        authorizationParams: {
          ...(passwordOnly ? { connection: AUTH0_DATABASE_CONNECTION } : {}),
          redirect_uri: getConfiguredAuth0RedirectUri(platform),
        },
      };
      // native auth browser
      if (platform === "ios" || (tickets && platform === "android")) {
        await loginWithRedirect({
          ...options,
          // browser launcher
          openUrl: async (url) => {
            await Browser.open({ url });
          },
        });
        return;
      }
      await loginWithAppFlow({
        loginWithPopup,
        loginWithRedirect,
        options,
      });
    } catch {
      setError("We could not open secure login. Please try again.");
    }
  };

  // authenticated route guard
  if (!isLoading && isAuthenticated) {
    return <Navigate replace to={returnPath} />;
  }

  return (
    <>
      <SeoHelmet seo={getSeoMetadata("/login")} />
      <AuthPageShell title="Welcome back!" titleId="login-title">
        {error && (
          <p
            className="mt-6 rounded-2xl border border-red-200 bg-red-50 p-4 text-sm font-semibold text-red-900"
            role="alert"
          >
            {error}
          </p>
        )}
        <button
          className="button button-primary mt-7 h-14 w-full text-base shadow-lg"
          disabled={isLoading}
          onClick={logIn}
          type="button"
        >
          {passwordOnly ? "Continue with password" : "Continue to sign in"}
        </button>
        {passwordOnly ? (
          <div className="mt-5 rounded-2xl bg-blue-50 p-4 text-sm font-semibold leading-relaxed text-blue-darkest dark:bg-white/10 dark:text-gray-light">
            <p>
              If you previously signed in with Google,{" "}
              <Link
                className="font-black text-green-dark underline decoration-2 underline-offset-2 hover:text-green-light dark:text-green-light"
                to="/ios"
              >
                add a password to your account on the website first
              </Link>
              .
            </p>
          </div>
        ) : null}
      </AuthPageShell>
    </>
  );
};
