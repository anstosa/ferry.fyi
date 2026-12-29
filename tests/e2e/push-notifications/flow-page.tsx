import React, { useEffect, useMemo, useState } from "react";
import { createRoot } from "react-dom/client";
import type { Terminal } from "../../../shared/contracts/terminals";
import type { Vessel } from "../../../shared/contracts/vessels";
import { hasFreshForegroundLocation, useGeo } from "../../../client/lib/geo";
import { requestBrowserNotification } from "../../../client/lib/notificationApi";
import { browserNotificationStorage } from "../../../client/lib/notificationBrowserStorage";
import {
  createNotificationRuntime,
  initialNotificationSnapshot,
} from "../../../client/lib/notificationRuntime";
import {
  getNotificationTripHint,
  getOnboardSailing,
} from "../../../client/lib/onboardSailing";
import { createBrowserNotificationAdapter } from "../../../client/lib/pushBrowser";
import { initializeServiceWorker } from "../../../client/lib/worker";

// read public publications from the same actor as the actual enrollment API
const readPublication = async <T,>(path: string): Promise<T[]> => {
  const response = await fetch(path);
  if (!response.ok) throw new Error("Fixture publication unavailable");
  const { body } = (await response.json()) as { body: Record<string, T> };
  return Object.values(body);
};

// compose only the app's normal browser inputs without mounting account flows
const Flow = ({ target, detector }: { target: string; detector: boolean }) => {
  const [location, updateLocation] = useGeo();
  const [vessels, setVessels] = useState<Vessel[]>([]);
  const [terminals, setTerminals] = useState<Terminal[]>([]);
  const [snapshot, setSnapshot] = useState(initialNotificationSnapshot);
  const [enrollment, setEnrollment] = useState("Waiting to enroll");
  const runtime = useMemo(
    () =>
      createNotificationRuntime({
        adapter: {
          ...createBrowserNotificationAdapter(),
          // supply the synthetic provider destination in place of an FCM token
          target: async () => target,
        },
        storage: browserNotificationStorage,
        api: requestBrowserNotification,
        publish: setSnapshot,
        openUrl: () => undefined,
      }),
    [target]
  );

  // consume real WSF HTTP data only for the device with foreground location
  useEffect(() => {
    if (!detector) return;
    void readPublication<Vessel>("/api/vessels").then(setVessels);
    void readPublication<Terminal>("/api/terminals").then(setTerminals);
  }, [detector]);

  const fresh = hasFreshForegroundLocation(location);
  const match = useMemo(() => {
    if (!detector || !fresh) return null;
    return getOnboardSailing({
      terminals,
      vessels,
      userLocation: location,
      simulatedVesselId: null,
    });
  }, [detector, fresh, location, vessels, terminals]);
  const hint = useMemo(
    () => getNotificationTripHint(match, fresh),
    [match, fresh]
  );

  // preserve the same visible and verified gates as the onboarding banner
  useEffect(() => {
    if (
      !hint ||
      snapshot.status !== "ready" ||
      document.visibilityState !== "visible"
    )
      return;
    void runtime.enrollTrip(hint).then((trip) => {
      setEnrollment(
        trip?.status === "active" ? "Trip active" : "Trip unavailable"
      );
    });
  }, [hint, runtime, snapshot.status]);

  return (
    <main>
      {detector && (
        <button onClick={() => updateLocation(false)}>
          Use foreground location
        </button>
      )}
      <output
        data-testid="detection"
        data-fresh={fresh}
        data-terminal-count={terminals.length}
        data-vessel-count={vessels.length}
        data-matched={Boolean(match)}
      >
        {hint ? "Detected underway" : "Waiting for detection"}
      </output>
      <button
        onClick={() => {
          void runtime.requestPermission();
        }}
      >
        Enable current-sailing notifications
      </button>
      <output data-testid="readiness">{snapshot.status}</output>
      <output data-testid="enrollment">{enrollment}</output>
    </main>
  );
};

// mount a new fixture document in either isolated profile
Object.assign(window, {
  mountFixtureFlow: (input: { target: string; detector: boolean }) => {
    initializeServiceWorker();
    createRoot(document.querySelector("main")!).render(<Flow {...input} />);
  },
});
