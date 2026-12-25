import { describe, expect, it, vi } from "vitest";

import { createTicketViewerEffects } from "../../client/views/Tickets/viewerEffects";

// hold a platform bridge response until a close or replacement has happened
const deferred = <T>() => {
  let resolve: (value: T) => void = () => undefined;
  const promise = new Promise<T>((complete) => {
    resolve = complete;
  });
  return { promise, resolve };
};

// let only already-queued native acquisition steps begin
const flush = async (): Promise<void> => {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
};

// isolate every simulated global native service from actual device APIs
const fixture = () => {
  const native = {
    getBrightness: vi.fn().mockResolvedValue({ brightness: 0.4 }),
    setBrightness: vi.fn().mockResolvedValue(undefined),
    keepAwake: vi.fn().mockResolvedValue(undefined),
    allowSleep: vi.fn().mockResolvedValue(undefined),
  };
  return { native, effects: createTicketViewerEffects(native) };
};

describe("ticket viewer native leases", () => {
  // delayed reads must not brighten the screen after the viewer has closed
  it("cancels a pending brightness read before changing any device state", async () => {
    const { native, effects } = fixture();
    const brightness = deferred<{ brightness: number }>();
    native.getBrightness.mockReturnValueOnce(brightness.promise);
    const lease = effects.acquire(true);
    await flush();
    const closed = lease.release();
    brightness.resolve({ brightness: 0.4 });
    await Promise.all([lease.ready, closed]);
    expect(native.setBrightness).not.toHaveBeenCalled();
    expect(native.keepAwake).not.toHaveBeenCalled();
  });

  // compensation must wait for a write which might already have reached native code
  it("restores brightness after an in-flight maximum brightness write settles", async () => {
    const { native, effects } = fixture();
    const writing = deferred<void>();
    native.setBrightness.mockReturnValueOnce(writing.promise);
    const lease = effects.acquire(true);
    await flush();
    expect(native.setBrightness).toHaveBeenCalledWith(1);
    const closed = lease.release();
    writing.resolve();
    await Promise.all([lease.ready, closed]);
    expect(
      native.setBrightness.mock.calls.map(([brightness]) => brightness)
    ).toEqual([1, 0.4]);
    expect(native.keepAwake).not.toHaveBeenCalled();
  });

  // delayed wake acquisition must finish before the matching release is attempted
  it("releases a wake lock that completes after closing", async () => {
    const { native, effects } = fixture();
    const waking = deferred<void>();
    native.keepAwake.mockReturnValueOnce(waking.promise);
    const lease = effects.acquire(false);
    await flush();
    const closed = lease.release();
    expect(native.allowSleep).not.toHaveBeenCalled();
    waking.resolve();
    await Promise.all([lease.ready, closed]);
    expect(native.allowSleep).toHaveBeenCalledOnce();
  });

  // normal android system-controlled brightness must be restored as the native sentinel
  it("maximizes and restores the android system brightness mode", async () => {
    const { native, effects } = fixture();
    native.getBrightness.mockResolvedValueOnce({ brightness: -1 });
    const lease = effects.acquire(true);
    await lease.ready;
    await lease.release();
    expect(
      native.setBrightness.mock.calls.map(([brightness]) => brightness)
    ).toEqual([1, -1]);
    expect(native.allowSleep).toHaveBeenCalledOnce();
  });

  // a disposed route must not release the lock already transferred to its replacement
  it("preserves global ownership across overlapping component mounts", async () => {
    const { native, effects } = fixture();
    const old = effects.acquire(true);
    await old.ready;
    const next = effects.acquire(true);
    await next.ready;
    await old.release();
    expect(native.getBrightness).toHaveBeenCalledOnce();
    expect(native.keepAwake).toHaveBeenCalledOnce();
    expect(native.allowSleep).not.toHaveBeenCalled();
    expect(
      native.setBrightness.mock.calls.map(([brightness]) => brightness)
    ).toEqual([1]);
    await next.release();
    expect(
      native.setBrightness.mock.calls.map(([brightness]) => brightness)
    ).toEqual([1, 0.4]);
    expect(native.allowSleep).toHaveBeenCalledOnce();
  });

  // replacement during a pending read must acquire fresh state through the same queue
  it("serializes a close and reopen around an old pending native response", async () => {
    const { native, effects } = fixture();
    const brightness = deferred<{ brightness: number }>();
    native.getBrightness.mockReturnValueOnce(brightness.promise);
    const old = effects.acquire(true);
    await flush();
    const closed = old.release();
    const next = effects.acquire(true);
    brightness.resolve({ brightness: 0.2 });
    await Promise.all([old.ready, closed, next.ready]);
    expect(
      native.setBrightness.mock.calls.map(([brightness]) => brightness)
    ).toEqual([1]);
    await next.release();
    expect(
      native.setBrightness.mock.calls.map(([brightness]) => brightness)
    ).toEqual([1, 0.4]);
    expect(native.allowSleep).toHaveBeenCalledOnce();
  });

  // unsupported native features must not block a normal web ticket viewer
  it("still releases wake ownership if brightness control fails", async () => {
    const { native, effects } = fixture();
    native.getBrightness.mockRejectedValueOnce(new Error("plugin unavailable"));
    const lease = effects.acquire(true);
    await lease.ready;
    await lease.release();
    await lease.release();
    expect(native.keepAwake).toHaveBeenCalledOnce();
    expect(native.allowSleep).toHaveBeenCalledOnce();
    expect(native.setBrightness).not.toHaveBeenCalled();
  });
});
