import React, { useEffect, useRef, useState } from "react";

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
  environment?: string;
  navigate?: (path: string) => void;
  recoveryStorage?: RecoveryStorage;
  search?: string;
  storage?: AuthorizationStorage;
}

// replace the authorization bridge route
const replaceLocation = (path: string): void => window.location.replace(path);

// refresh debugger authorization inside the authenticated app
export const CameraDetectionDebuggerAuthorization = ({
  environment = process.env.NODE_ENV,
  navigate = replaceLocation,
  recoveryStorage = window.sessionStorage,
  search = window.location.search,
  storage = window.sessionStorage,
}: Props) => {
  const {
    getAccessTokenSilently,
    isAuthenticated,
    isLoading,
    loginWithRedirect,
  } = useRequiredAuth0();
  const authorizationStarted = useRef(false);
  const [authorizationError, setAuthorizationError] = useState<string | null>(
    null
  );
  const [failureReturnPath, setFailureReturnPath] = useState<string | null>(
    null
  );

  // watch the app authorization route
  useEffect(() => {
    const authorization = resolveCameraDetectionDebuggerAuthorization(
      search,
      recoveryStorage.getItem(CAMERA_DETECTION_DEBUGGER_RECOVERY_KEY)
    );
    // development recovery guard
    if (
      environment !== "development" ||
      !authorization ||
      isLoading ||
      authorizationStarted.current
    ) {
      return;
    }
    authorizationStarted.current = true;
    setAuthorizationError(null);
    setFailureReturnPath(null);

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
      recoveryStorage.setItem(
        CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY,
        authorization.interactiveAttemptId
      );
      try {
        await loginWithRedirect({
          appState: { redirectPath: authorization.authorizationPath },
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
        storage.setItem(CAMERA_DETECTION_DEBUGGER_TOKEN_KEY, accessToken);
        recoveryStorage.removeItem(
          CAMERA_DETECTION_DEBUGGER_INTERACTIVE_ATTEMPT_KEY
        );
        recoveryStorage.setItem(
          CAMERA_DETECTION_DEBUGGER_AUTHORIZATION_REFRESHED_KEY,
          authorization.refreshedMarker
        );
        navigate(authorization.returnPath);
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
    environment,
    getAccessTokenSilently,
    isAuthenticated,
    isLoading,
    loginWithRedirect,
    navigate,
    recoveryStorage,
    search,
    storage,
  ]);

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
