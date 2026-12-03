import { describe, expect, it, vi } from "vitest";

import { warmDueFareCatalogs } from "../../server/lib/fareCache";
import type { FareCatalogStore, FareQuoteStore } from "../../server/lib/fares";
import type { FareAdapter } from "../../server/lib/wsf/fares";
import { createPublicFareQueryService } from "../../server/services/public/fares";
import type { FareCatalogResult } from "../../shared/contracts/fares";

// require injected stores and an adapter without importing DB or transit I/O
vi.mock("~/models/PersistedFareCatalog", () => ({}));
vi.mock("~/models/PersistedFareQuote", () => ({}));
vi.mock("~/lib/wsf/api", () => ({
  // fail if a test reaches the default upstream adapter
  wsfRequest: () => {
    throw new Error("fare fixture requires an injected adapter");
  },
}));

const now = new Date("2026-07-18T12:00:00.000Z");
const trip = {
  arrivingTerminalId: "21",
  departingTerminalId: "16",
  roundTrip: false,
  tripDate: "2026-07-20" as const,
};
const catalog: FareCatalogResult = {
  collectionDescription: null,
  fares: [],
  freshness: {
    fetchedAt: Math.floor(now.getTime() / 1000),
    policyVersion: "test-v1",
    sourceCacheFlushDate: "generation-1",
    validFrom: "2026-07-01",
    validThrough: "2026-08-31",
  },
  kind: "catalog",
  request: trip,
};

const quoteStore = (): FareQuoteStore => ({
  findExact: vi.fn().mockResolvedValue([]),
  save: vi.fn().mockResolvedValue(undefined),
});

describe("public fare query service", () => {
  it("serves a fresh catalog without an upstream call", async () => {
    const catalogStore: FareCatalogStore = {
      find: vi.fn().mockResolvedValue(catalog),
      findRefreshCandidates: vi.fn(),
      save: vi.fn(),
    };
    const adapter: FareAdapter = { getCatalog: vi.fn(), getQuote: vi.fn() };
    const service = createPublicFareQueryService({
      adapter,
      catalogStore,
      now: () => now,
      quoteStore: quoteStore(),
    });

    await expect(service.getCatalog(trip)).resolves.toEqual({
      catalog,
      kind: "catalog",
    });
    expect(adapter.getCatalog).not.toHaveBeenCalled();
  });

  // keep both callers nonblocking while one refresh owns the trip key
  it("coalesces aged catalog requests and due warming while returning the cached result", async () => {
    const dueBefore = Math.floor(now.getTime() / 1000) - 6 * 60 * 60;
    const agedCatalog: FareCatalogResult = {
      ...catalog,
      freshness: { ...catalog.freshness, fetchedAt: dueBefore },
    };
    const refreshed = Promise.withResolvers<FareCatalogResult>();
    const catalogStore: FareCatalogStore = {
      find: vi.fn().mockResolvedValue(agedCatalog),
      findRefreshCandidates: vi.fn().mockResolvedValue([trip]),
      save: vi.fn().mockResolvedValue(undefined),
    };
    const adapter: FareAdapter = {
      getCatalog: vi.fn().mockReturnValue(refreshed.promise),
      getQuote: vi.fn(),
    };
    const service = createPublicFareQueryService({
      adapter,
      catalogStore,
      // freeze the freshness boundary
      now: () => now,
      quoteStore: quoteStore(),
    });

    try {
      await expect(
        Promise.all([service.getCatalog(trip), service.getCatalog({ ...trip })])
      ).resolves.toEqual([
        { catalog: agedCatalog, kind: "catalog" },
        { catalog: agedCatalog, kind: "catalog" },
      ]);
      await warmDueFareCatalogs(now, { adapter, store: catalogStore });
      expect(
        catalogStore.findRefreshCandidates
      ).toHaveBeenCalledExactlyOnceWith(dueBefore, 12);
      expect(adapter.getCatalog).toHaveBeenCalledExactlyOnceWith(trip);
      expect(catalogStore.save).not.toHaveBeenCalled();

      refreshed.resolve(catalog);
      // wait for the detached owner to persist the official result
      await vi.waitFor(() => {
        expect(catalogStore.save).toHaveBeenCalledExactlyOnceWith(catalog);
      });
    } finally {
      refreshed.resolve(catalog);
    }
  });

  // exercise independent due dispatch without an HTTP request
  it("starts due warming for a selected trip without waiting for its provider", async () => {
    const dueTrip = { ...trip, tripDate: "2026-07-21" as const };
    const dueCatalog = { ...catalog, request: dueTrip };
    const refreshed = Promise.withResolvers<FareCatalogResult>();
    const catalogStore: FareCatalogStore = {
      find: vi.fn(),
      findRefreshCandidates: vi.fn().mockResolvedValue([dueTrip]),
      save: vi.fn().mockResolvedValue(undefined),
    };
    const adapter: FareAdapter = {
      getCatalog: vi.fn().mockReturnValue(refreshed.promise),
      getQuote: vi.fn(),
    };

    try {
      await warmDueFareCatalogs(now, { adapter, store: catalogStore });
      expect(adapter.getCatalog).toHaveBeenCalledExactlyOnceWith(dueTrip);
      expect(catalogStore.save).not.toHaveBeenCalled();

      refreshed.resolve(dueCatalog);
      // wait for the detached warm to reach the store
      await vi.waitFor(() => {
        expect(catalogStore.save).toHaveBeenCalledExactlyOnceWith(dueCatalog);
      });
    } finally {
      refreshed.resolve(dueCatalog);
    }
  });

  it("persists a cold official catalog result but safely exposes unavailable input", async () => {
    const catalogStore: FareCatalogStore = {
      find: vi.fn().mockResolvedValue(undefined),
      findRefreshCandidates: vi.fn(),
      save: vi.fn().mockResolvedValue(undefined),
    };
    const adapter: FareAdapter = {
      getCatalog: vi.fn().mockResolvedValue(catalog),
      getQuote: vi.fn(),
    };
    const service = createPublicFareQueryService({
      adapter,
      catalogStore,
      now: () => now,
      quoteStore: quoteStore(),
    });

    await expect(service.getCatalog(trip)).resolves.toEqual({
      catalog,
      kind: "catalog",
    });
    expect(catalogStore.save).toHaveBeenCalledWith(catalog);
  });
});
