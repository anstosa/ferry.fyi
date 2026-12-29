import React, {
  type ReactElement,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import { Navigate } from "react-router-dom";

import { Splash } from "~/components/Splash";
import { assertCurrentLogoutOwner, logoutWithAppFlow } from "~/lib/auth";
import { useRequiredAuth0 } from "~/lib/auth0";
import { clearCameraDetectionDebuggerAuthorization } from "~/lib/cameraDetectionDebugger";
import { disableAutomaticLeaderboardAccount } from "~/lib/leaderboardAutomatic";

type LogoutState = "complete" | "failed" | "running";

// forced local logout route
export const Logout = (): ReactElement => {
  const {
    getAccessTokenSilently,
    getIdTokenClaims,
    isAuthenticated,
    isLoading,
    logout,
    user,
  } = useRequiredAuth0();
  const [state, setState] = useState<LogoutState>("running");
  const hasStartedRef = useRef(false);
  // track the current cleanup owner across asynchronous auth changes
  const subjectRef = useRef<string | null>(user?.sub ?? null);
  subjectRef.current = user?.sub ?? null;

  // local logout attempt
  const runLogout = useCallback(async (): Promise<void> => {
    const subject = subjectRef.current;
    const owner = {
      expectedSubject: isAuthenticated ? subject : null,
      getIdTokenClaims,
      // fence a react session change while this route waits
      isCurrent: () => subjectRef.current === subject,
    };
    setState("running");
    try {
      await assertCurrentLogoutOwner(owner);
      await disableAutomaticLeaderboardAccount(
        "identity_lost",
        subjectRef.current ?? "",
        // recheck the active auth owner at every teardown boundary
        () => subjectRef.current,
        getAccessTokenSilently
      );
      clearCameraDetectionDebuggerAuthorization();
      await logoutWithAppFlow({
        framed: true,
        logout,
        owner,
        notificationExit: {
          subject: subject ?? undefined,
          forced: !isAuthenticated,
        },
      });
      setState("complete");
    } catch (error) {
      // logout failure report
      console.error("Local logout failed", error);
      setState("failed");
    }
  }, [getAccessTokenSilently, getIdTokenClaims, isAuthenticated, logout]);

  // clear local authentication
  useEffect(() => {
    // duplicate effect guard
    if (isLoading || hasStartedRef.current) {
      return;
    }
    hasStartedRef.current = true;
    runLogout();
  }, [isLoading, runLogout]);

  // completed redirect
  if (state === "complete") {
    return <Navigate replace to="/" />;
  }
  // retry state
  if (state === "failed") {
    return (
      <Splash>
        <div className="text-center">
          <p role="alert">
            Logout is incomplete. Reconnect and retry to disconnect this device
            from account alerts.
          </p>
          <button
            className="button button-primary mt-4"
            // retry the complete teardown
            onClick={runLogout}
            type="button"
          >
            Try logout again
          </button>
        </div>
      </Splash>
    );
  }
  return <Splash>Logging out…</Splash>;
};
