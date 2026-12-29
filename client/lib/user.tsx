import { Capacitor } from "@capacitor/core";
import React, {
  type FunctionComponent,
  type PropsWithChildren,
  useEffect,
  useRef,
  useState,
} from "react";
import { useLocation } from "react-router-dom";
import type { CurrentUser } from "shared/contracts/user";

import { ApiError, del, get, post } from "~/lib/api";
import {
  getConfiguredAuth0RedirectUri,
  loginWithAppFlow,
  prepareNotificationAccountExit,
} from "~/lib/auth";
import { useRequiredAuth0 } from "~/lib/auth0";
import {
  type AccessTokenOptions as GetAccessTokenOptions,
  type UserActions as Actions,
  UserContext,
  type UserResponse as Response,
  type UserState as State,
} from "~/lib/userContext";

export { useUser } from "~/lib/userContext";

const USER_AUTH_SCOPE = "openid profile email read:current_user offline_access";
const USER_LOAD_TIMEOUT_MS = 12_000;

let userPromise: Promise<CurrentUser> | null = null;
let userPromiseSubject: string | null = null;

interface Auth0ErrorLike {
  error?: unknown;
  error_description?: unknown;
  message?: unknown;
  name?: unknown;
}

// auth error text
const getAuthErrorText = (error: unknown): string => {
  // native error guard
  if (error instanceof Error) {
    const authError = error as Error & Auth0ErrorLike;
    return [
      authError.name,
      authError.message,
      authError.error,
      authError.error_description,
    ]
      .filter(Boolean)
      .map(String)
      .join(" ");
  }
  // object error guard
  if (typeof error === "object" && error !== null) {
    return Object.values(error as Record<string, unknown>)
      .filter(Boolean)
      .map(String)
      .join(" ");
  }
  return String(error);
};

// interactive auth guard
const requiresInteractiveAuth = (error: unknown): boolean => {
  return /consent_required|consent required|login_required|login required|missing refresh token|missing_refresh_token/i.test(
    getAuthErrorText(error)
  );
};

// api authorization guard
const isApiUnauthorized = (error: unknown): boolean =>
  error instanceof ApiError && error.status === 401;

// friendly auth error
const getUserError = (error: unknown): Error => {
  const userError = error instanceof Error ? error : new Error(String(error));
  const authErrorText = getAuthErrorText(error);
  // consent recovery copy
  if (/consent_required|consent required/i.test(authErrorText)) {
    return new Error(
      "Account permissions need approval. Sign in again to continue."
    );
  }
  // login recovery copy
  if (/login_required|login required/i.test(authErrorText)) {
    return new Error("Your login session expired. Sign in again to continue.");
  }
  // refresh-token recovery copy
  if (/missing refresh token|missing_refresh_token/i.test(authErrorText)) {
    return new Error(
      "Your login session needs to be refreshed. Sign in again to continue."
    );
  }
  // api session recovery copy
  if (isApiUnauthorized(error)) {
    return new Error("Your login session expired. Sign in again to continue.");
  }
  return userError;
};

// clear matching cache
const clearUserPromise = (cachedUserPromise: Promise<CurrentUser>): void => {
  // stale cache guard
  if (userPromise === cachedUserPromise) {
    userPromise = null;
    userPromiseSubject = null;
  }
};

// user response guard
const isCurrentUser = (input: unknown): input is CurrentUser => {
  return typeof input === "object" && input !== null;
};

// bound the shared profile read across web and native
const fetchUser = async (
  subject: string,
  token: string
): Promise<CurrentUser> => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  // expire the read before installing any profile
  const deadline = new Promise<never>((_resolve, reject) => {
    // report a retryable account error
    timer = setTimeout(() => {
      reject(new Error("Account details took too long to load. Try again."));
    }, USER_LOAD_TIMEOUT_MS);
  });
  try {
    const response: unknown = await Promise.race([
      get("/user", token),
      deadline,
    ]);
    // verify the profile belongs to the requesting account
    if (!isCurrentUser(response) || response.user_id !== subject) {
      throw new Error("User profile response was empty or invalid");
    }
    return response;
  } finally {
    clearTimeout(timer);
  }
};

// synchronize account state
const _useUser = (): Response => {
  const location = useLocation();
  const [user, setUser] = useState<CurrentUser | null>(null);
  const [isUserLoading, setUserLoading] = useState<boolean>(false);
  const [hasRequestedUser, setHasRequestedUser] = useState<boolean>(false);
  const [userError, setUserError] = useState<Error | null>(null);
  const {
    user: auth0User,
    getAccessTokenSilently,
    loginWithPopup,
    loginWithRedirect,
    isAuthenticated,
    isLoading: isAuthLoading,
  } = useRequiredAuth0();
  const [tokenState, setTokenState] = useState<{
    subject: string;
    token: string;
  } | null>(null);
  const subject = isAuthenticated ? auth0User?.sub : undefined;
  const activeSubjectRef = useRef(subject);
  activeSubjectRef.current = subject;
  const accessToken =
    tokenState?.subject === subject ? tokenState?.token : undefined;
  const isInteractiveAuthLaunchingRef = useRef<boolean>(false);
  // capture the native callback platform synchronously
  const platform = Capacitor.getPlatform();

  // load account profile
  const loadUser = async (token: string) => {
    // subject readiness guard
    if (!subject || activeSubjectRef.current !== subject) {
      return;
    }
    setHasRequestedUser(true);
    setUserLoading(true);
    setUserError(null);
    // share one deadline for concurrent reads of the same profile
    const nextUserPromise =
      userPromiseSubject === subject && userPromise
        ? userPromise
        : fetchUser(subject, token);
    userPromise = nextUserPromise;
    userPromiseSubject = subject;
    try {
      const loaded = await nextUserPromise;
      // only the current subject can install a newly fetched snapshot
      if (
        userPromise === nextUserPromise &&
        activeSubjectRef.current === subject
      ) {
        setUser(loaded);
      }
    } catch (error) {
      const ownsRead = userPromise === nextUserPromise;
      clearUserPromise(nextUserPromise);
      // stale auth failures must not launch login for the next account
      if (activeSubjectRef.current !== subject) {
        return;
      }
      // publish a shared read failure once
      if (ownsRead) {
        setUserError(getUserError(error));
        console.error(error);
      }
      // let shared callers renew a rejected token
      if (userPromise === null && isApiUnauthorized(error)) {
        throw error;
      }
    } finally {
      // only settle the current profile read
      if (
        activeSubjectRef.current === subject &&
        (userPromise === nextUserPromise || userPromise === null)
      ) {
        setUserLoading(false);
      }
    }
  };

  // interactive auth redirect
  const requestInteractiveAuth = async (): Promise<void> => {
    const loginOptions = {
      appState: { redirectPath: `${location.pathname}${location.search}` },
      authorizationParams: {
        audience: process.env.AUTH0_CLIENT_AUDIENCE as string,
        // force fresh login before renewed authorization
        prompt: "login" as const,
        redirect_uri: getConfiguredAuth0RedirectUri(platform),
        scope: USER_AUTH_SCOPE,
      },
    };
    // native browser guard
    if (Capacitor.isNativePlatform()) {
      await loginWithRedirect({
        ...loginOptions,
        openUrl: async (url) => {
          const { Browser } = await import("@capacitor/browser");
          await Browser.open({ url });
        },
      });
      return;
    }
    await loginWithAppFlow({
      loginWithPopup,
      loginWithRedirect,
      options: loginOptions,
    });
  };

  // sync access token
  const getAccessToken = async (options: GetAccessTokenOptions = {}) => {
    // auth0 subject guard
    if (!subject || activeSubjectRef.current !== subject) {
      return undefined;
    }
    try {
      const nextAccessToken = await getAccessTokenSilently({
        ...(options.bypassCache ? { cacheMode: "off" as const } : {}),
        authorizationParams: {
          audience: process.env.AUTH0_CLIENT_AUDIENCE as string,
          scope: USER_AUTH_SCOPE,
        },
      });
      // avoid returning credentials for a session that just switched
      if (activeSubjectRef.current !== subject) {
        return undefined;
      }
      setTokenState({ subject, token: nextAccessToken });
      // independent api calls only need the token
      if (!options.skipUserRefresh) {
        await loadUser(nextAccessToken);
      }
      return activeSubjectRef.current === subject ? nextAccessToken : undefined;
    } catch (error) {
      // a departed account cannot request recovery on the current screen
      if (activeSubjectRef.current !== subject) {
        return;
      }
      setHasRequestedUser(true);
      // stale token recovery guard
      if (isApiUnauthorized(error) && !options.bypassCache) {
        return await getAccessToken({
          ...options,
          bypassCache: true,
        });
      }
      // interactive recovery guard
      if (isApiUnauthorized(error) || requiresInteractiveAuth(error)) {
        // duplicate redirect guard
        if (
          isInteractiveAuthLaunchingRef.current &&
          !options.forceInteractive
        ) {
          return;
        }
        setUserLoading(true);
        setUserError(null);
        isInteractiveAuthLaunchingRef.current = true;
        try {
          // preserve a pending device detach during forced auth recovery
          await prepareNotificationAccountExit(subject, true);
          if (activeSubjectRef.current !== subject) {
            return;
          }
          await requestInteractiveAuth();
        } catch (redirectError) {
          setUserLoading(false);
          setUserError(getUserError(redirectError));
          console.error(redirectError);
        }
        return;
      }
      setUserLoading(false);
      setUserError(getUserError(error));
      console.error(error);
    }
  };

  // refresh only while the requesting identity remains current
  const refreshUser = async (inputToken?: string) => {
    // ignore old wallet command completions after an account switch
    if (!subject || activeSubjectRef.current !== subject) {
      return;
    }
    const token = inputToken ?? accessToken;
    // token recovery guard
    if (!token) {
      await getAccessToken({ forceInteractive: true });
      return;
    }
    // bypass the prior account snapshot
    userPromise = null;
    userPromiseSubject = null;
    await loadUser(token);
  };

  // fetch metadata
  useEffect(() => {
    getAccessToken();
  }, [getAccessTokenSilently, subject]);

  const currentUser = subject && user?.user_id === subject ? user : null;
  const state: State = {
    ...currentUser?.app_metadata,
    ...currentUser?.user_metadata,
    favoriteRouteIds: currentUser?.favoriteRouteIds ?? [],
    isAuthenticated,
    isUserLoading:
      isAuthLoading ||
      (isAuthenticated &&
        !currentUser &&
        Boolean(subject) &&
        (!hasRequestedUser || isUserLoading)),
    userError,
    user: currentUser,
  };

  const actions: Actions = {
    // permanently delete account
    deleteAccount: async (confirmation, continuingBillingAcknowledged) => {
      const token = await getAccessToken();
      // authenticated deletion guard
      if (!token) {
        throw new Error("Sign in again before deleting your account.");
      }
      await del(
        "/user",
        { confirmation, continuingBillingAcknowledged },
        token
      );
      userPromise = null;
      userPromiseSubject = null;
      setUser(null);
    },
    getAccessToken,
    // retain profile updates only for the active authenticated subject
    updateUser: async (data) => {
      // adapt the closed payload to the existing JSON transport type
      const nextUser = (await post(
        "/user",
        data as Record<string, unknown>,
        accessToken
      )) as CurrentUser;
      // discard a stale update response rather than changing account state
      if (
        subject &&
        activeSubjectRef.current === subject &&
        nextUser.user_id === subject
      ) {
        userPromise = Promise.resolve(nextUser);
        userPromiseSubject = subject;
        setUser({ ...nextUser });
      }
    },
    refreshUser,
  };

  return [state, actions];
};

export { UserContext } from "~/lib/userContext";
export const UserProvider: FunctionComponent<PropsWithChildren> = ({
  children,
}) => {
  const user = _useUser();
  return <UserContext.Provider value={user}>{children}</UserContext.Provider>;
};
