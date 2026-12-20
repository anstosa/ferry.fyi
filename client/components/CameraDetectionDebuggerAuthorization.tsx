import React, { useEffect, useRef, useState } from "react";

import { isWindowFramed, loginWithAppFlow } from "~/lib/auth";
import { useRequiredAuth0 } from "~/lib/auth0";
import {
  CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY,
  CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY,
  CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY,
  CAMERA_DETECTION_DEBUGGER_TOKEN_KEY,
  resolveCameraDetectionDebuggerAuthorization,
} from "~/lib/cameraDetectionDebugger";

// minimal authorization storage boundary
type AuthorizationStorage = Pick<Storage, "setItem">;
type RecoveryStorage = Pick<Storage, "getItem" | "removeItem" | "setItem">;
type DebuggerAuthorization = NonNullable<
  ReturnType<typeof resolveCameraDetectionDebuggerAuthorization>
>;

const authorizationFailureMessage =
  "Camera detector authorization could not be renewed.";

const interactiveAuthorizationErrors = new Set([
  "consent_required",
  "interaction_required",
  "login_required",
  "missing_refresh_token",
]);

// identify errors that require user interaction
const requiresInteractiveAuthorization = (error: unknown): boolean => {
  const errorCode =
    typeof error === "object" && error !== null && "error" in error
      ? (error as { error?: unknown }).error
      : null;
  return (
    typeof errorCode === "string" &&
    interactiveAuthorizationErrors.has(errorCode)
  );
};

// injectable browser authorization inputs
interface Props {
  baseUrl?: string;
  environment?: string;
  framed?: boolean;
  navigate?: (path: string) => void;
  recoveryStorage?: RecoveryStorage;
  search?: string;
  storage?: AuthorizationStorage;
}

// replace the authorization bridge route
const replaceLocation = (path: string): void => window.location.replace(path);

// persist one completed debugger authorization handoff
const completeDebuggerAuthorization = ({
  accessToken,
  authorization,
  navigate,
  recoveryStorage,
  storage,
}: {
  accessToken: string;
  authorization: DebuggerAuthorization;
  navigate: (path: string) => void;
  recoveryStorage: RecoveryStorage;
  storage: AuthorizationStorage;
}): void => {
  storage.setItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, accessToken);
  recoveryStorage.removeItem(CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY);
  recoveryStorage.setItem(
    CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY,
    authorization.refreshedMarker
  );
  navigate(authorization.returnPath);
};

// refresh debugger authorization inside the authenticated app
export const CameraDetectionDebuggerAuthorization = ({
  baseUrl = process.env.BASE_URL,
  environment = process.env.NODE_ENV,
  framed = isWindowFramed(),
  navigate = replaceLocation,
  recoveryStorage = window.sessionStorage,
  search = window.location.search,
  storage = window.sessionStorage,
}: Props) => {
  const {
    getAccessTokenSilently,
    isAuthenticated,
    isLoading,
    loginWithPopup,
    loginWithRedirect,
  } = useRequiredAuth0();
  const authorizationStarted = useRef(false);
  const [authorizationError, setAuthorizationError] = useState<string | null>(
    null
  );
  const [failureReturnPath, setFailureReturnPath] = useState<string | null>(
    null
  );
  const [pendingAuthorization, setPendingAuthorization] =
    useState<DebuggerAuthorization | null>(null);
  const [
    isInteractiveAuthorizationLoading,
    setInteractiveAuthorizationLoading,
  ] = useState(false);

  // expose one validated recovery failure
  const showAuthorizationFailure = (
    authorization: DebuggerAuthorization
  ): void => {
    setAuthorizationError(authorizationFailureMessage);
    setFailureReturnPath(authorization.returnPath);
  };

  // continue framed authorization from a direct user gesture
  const continueFramedAuthorization = async (): Promise<void> => {
    const authorization = pendingAuthorization;
    // pending request guard
    if (!authorization || isInteractiveAuthorizationLoading) {
      return;
    }
    const previousAttempt = recoveryStorage.getItem(
      CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY
    );
    // repeated interactive attempt guard
    if (previousAttempt === authorization.interactiveAttemptId) {
      showAuthorizationFailure(authorization);
      return;
    }
    setAuthorizationError(null);
    setFailureReturnPath(null);
    setInteractiveAuthorizationLoading(true);
    recoveryStorage.setItem(
      CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY,
      authorization.interactiveAttemptId
    );
    try {
      await loginWithAppFlow({
        framed: true,
        loginWithPopup,
        loginWithRedirect,
        options: {
          appState: { redirectPath: authorization.authorizationPath },
        },
      });
      const accessToken = await getAccessTokenSilently({ cacheMode: "off" });
      // missing popup token guard
      if (!accessToken?.trim()) {
        throw new Error("Auth0 popup did not return an access token");
      }
      completeDebuggerAuthorization({
        accessToken,
        authorization,
        navigate,
        recoveryStorage,
        storage,
      });
      setPendingAuthorization(null);
    } catch {
      recoveryStorage.removeItem(
        CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY
      );
      console.error("Camera detector interactive authorization failed");
      showAuthorizationFailure(authorization);
    } finally {
      setInteractiveAuthorizationLoading(false);
    }
  };

  // watch the app authorization route
  useEffect(() => {
    const authorization = resolveCameraDetectionDebuggerAuthorization(
      search,
      recoveryStorage.getItem(CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY)
    );
    // admit the hosted development build without opening production origins
    if (
      (environment !== "development" && baseUrl !== "https://dev.ferry.fyi") ||
      !authorization ||
      isLoading ||
      authorizationStarted.current
    ) {
      return;
    }
    authorizationStarted.current = true;
    setAuthorizationError(null);
    setFailureReturnPath(null);
    setPendingAuthorization(null);

    // expose the validated recovery route
    const showAuthorizationFailure = (): void => {
      setAuthorizationError(authorizationFailureMessage);
      setFailureReturnPath(authorization.returnPath);
    };

    // begin at most one interactive attempt per recovery context
    const startInteractiveAuthorization = async (): Promise<void> => {
      const previousAttempt = recoveryStorage.getItem(
        CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY
      );
      // repeated interactive attempt guard
      if (previousAttempt === authorization.interactiveAttemptId) {
        showAuthorizationFailure();
        return;
      }
      // framed popup gesture guard
      if (framed) {
        setPendingAuthorization(authorization);
        return;
      }
      recoveryStorage.setItem(
        CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY,
        authorization.interactiveAttemptId
      );
      try {
        await loginWithAppFlow({
          framed: false,
          loginWithPopup,
          loginWithRedirect,
          options: {
            appState: { redirectPath: authorization.authorizationPath },
          },
        });
      } catch {
        console.error("Camera detector interactive authorization failed");
        showAuthorizationFailure();
      }
    };

    // complete one debugger authorization handoff
    const authorizeDebugger = async (): Promise<void> => {
      // interactive login fallback
      if (!isAuthenticated) {
        await startInteractiveAuthorization();
        return;
      }
      try {
        const accessToken = await getAccessTokenSilently({ cacheMode: "off" });
        // missing token fallback
        if (!accessToken?.trim()) {
          await startInteractiveAuthorization();
          return;
        }
        completeDebuggerAuthorization({
          accessToken,
          authorization,
          navigate,
          recoveryStorage,
          storage,
        });
      } catch (error) {
        // interactive recovery guard
        if (requiresInteractiveAuthorization(error)) {
          await startInteractiveAuthorization();
          return;
        }
        console.error("Camera detector silent authorization failed");
        showAuthorizationFailure();
      }
    };

    authorizeDebugger().catch(() => {
      console.error("Camera detector authorization recovery failed");
      showAuthorizationFailure();
    });
  }, [
    baseUrl,
    environment,
    framed,
    getAccessTokenSilently,
    isAuthenticated,
    isLoading,
    loginWithPopup,
    loginWithRedirect,
    navigate,
    recoveryStorage,
    search,
    storage,
  ]);

  // framed interactive recovery
  if (pendingAuthorization) {
    return (
      <div>
        {authorizationError && failureReturnPath && (
          <p role="alert">
            {authorizationError}{" "}
            <a href={failureReturnPath}>Return to detector</a>
            {" and retry."}
          </p>
        )}
        <button
          disabled={isInteractiveAuthorizationLoading}
          onClick={continueFramedAuthorization}
          type="button"
        >
          {isInteractiveAuthorizationLoading
            ? "Opening secure login…"
            : "Continue secure owner login"}
        </button>
      </div>
    );
  }

  // visible recovery failure
  if (authorizationError && failureReturnPath) {
    return (
      <p role="alert">
        {authorizationError} <a href={failureReturnPath}>Return to detector</a>
        {" and retry."}
      </p>
    );
  }
  return null;
};
