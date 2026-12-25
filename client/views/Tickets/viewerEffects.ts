interface ViewerNativeEffects {
  getBrightness: () => Promise<{ brightness: number }>;
  setBrightness: (brightness: number) => Promise<unknown>;
  keepAwake: () => Promise<unknown>;
  allowSleep: () => Promise<unknown>;
}

// share one coordinator across viewer mounts because the native plugins are process-wide
export const createTicketViewerEffects = (native: ViewerNativeEffects) => {
  let desiredOwner: symbol | undefined;
  let originalBrightness: number | undefined;
  let wakeAttempted = false;
  let serial = Promise.resolve();
  // keep release and reacquisition ordered even when a platform plugin rejects
  const enqueue = (effect: () => Promise<void>): Promise<void> => {
    serial = serial.then(effect, effect);
    return serial;
  };
  return {
    // create a scoped lease which an obsolete component cannot use to release a later viewer
    acquire: (useBrightness: boolean) => {
      const owner = Symbol();
      desiredOwner = owner;
      const ready = enqueue(async () => {
        // disposal can cancel a queued acquisition before any native call
        if (desiredOwner !== owner) {
          return;
        }
        // preserve the first owner's original brightness through overlapping viewer mounts
        if (useBrightness && originalBrightness === undefined) {
          try {
            const { brightness } = await native.getBrightness();
            // a late get must not brighten a viewer which has already disappeared
            if (desiredOwner !== owner) {
              return;
            }
            // android uses minus one to represent the normal system brightness setting
            if (
              originalBrightness === undefined &&
              Number.isFinite(brightness) &&
              (brightness === -1 || (brightness >= 0 && brightness <= 1))
            ) {
              originalBrightness = brightness;
              await native.setBrightness(1);
            }
          } catch {
            // unavailable brightness control does not prevent showing a ticket
          }
        }
        // late brightness writes are compensated after their promise settles
        if (desiredOwner !== owner || wakeAttempted) {
          return;
        }
        wakeAttempted = true;
        try {
          await native.keepAwake();
        } catch {
          // teardown still runs because native effects may precede a rejected bridge response
        }
      });
      let closing: Promise<void> | undefined;
      return {
        ready,
        // release only this lease and keep global cleanup behind every in-flight native operation
        release: (): Promise<void> => {
          if (closing) {
            return closing;
          }
          // a stale component's cleanup must not cancel the currently visible viewer
          if (desiredOwner === owner) {
            desiredOwner = undefined;
          }
          closing = enqueue(async () => {
            // transfer native ownership without resetting brightness while another viewer is visible
            if (desiredOwner !== undefined) {
              return;
            }
            const brightness = originalBrightness;
            originalBrightness = undefined;
            // restore the actual saved value including android's system-default sentinel
            if (brightness !== undefined) {
              try {
                await native.setBrightness(brightness);
              } catch {
                // platform failure must not prevent releasing the wake lock
              }
            }
            // do not release a lock which this viewer coordinator never attempted to acquire
            if (wakeAttempted) {
              wakeAttempted = false;
              try {
                await native.allowSleep();
              } catch {
                // native teardown is best effort when the plugin is unavailable
              }
            }
          });
          return closing;
        },
      };
    },
  };
};
