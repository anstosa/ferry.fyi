import fs from "node:fs";

import { describe, expect, it } from "vitest";

import { backendEffectInventory } from "../../server/contracts/backendEffects";
import {
  backendHttpOperations,
  backendJobDefinitions,
  backendPublicApiEffectReferences,
  backendPublicApiOperations,
  backendRouteGuards,
} from "../../shared/contracts/backendOperations";

describe("backend effect ledger", () => {
  // prove stable identifiers and complete review fields
  it("has unique semantic IDs and complete recovery contracts", () => {
    const ids = backendEffectInventory.effects.map((effect) => effect.id);

    expect(new Set(ids).size).toBe(ids.length);
    expect(
      backendEffectInventory.effects
        .filter((effect) => effect.operationIds.length === 0)
        .map((effect) => effect.id)
    ).toEqual([
      "effect.db.schema-migration",
      "effect.process.ota-git-inspection",
      "effect.process.runtime-termination",
    ]);
    // validate every reviewed effect row
    for (const effect of backendEffectInventory.effects) {
      expect(effect.id).toMatch(/^effect\.[a-z0-9.-]+$/);
      expect(effect.evidence.length).toBeGreaterThan(0);
      expect(effect.parityTests.length).toBeGreaterThan(0);
      // require concrete existing parity evidence
      for (const parityTest of effect.parityTests) {
        expect(fs.existsSync(parityTest), `${effect.id}:${parityTest}`).toBe(
          true
        );
      }
      expect(effect.initiationBoundary).not.toHaveLength(0);
      expect(effect.dbCommitBoundary).not.toHaveLength(0);
      expect(effect.fenceTokenPropagation).not.toHaveLength(0);
      expect(effect.idempotencyKeyScope).not.toHaveLength(0);
      expect(effect.retry).not.toHaveLength(0);
      expect(effect.timeout).not.toHaveLength(0);
      expect(effect.cancellation).not.toHaveLength(0);
      expect(effect.lease).not.toHaveLength(0);
      expect(effect.takeover).not.toHaveLength(0);
      expect(effect.quarantine).not.toHaveLength(0);
      expect(effect.recovery).not.toHaveLength(0);
      expect(effect.manualReconciliation).not.toHaveLength(0);
      expect(effect.ordering).not.toHaveLength(0);
      expect(effect.shutdown).not.toHaveLength(0);
    }
  });

  // prove high-risk effects retain honest uncertainty
  it("does not turn scheduler ownership into external exactly-once claims", () => {
    const byId = new Map(
      backendEffectInventory.effects.map((effect) => [effect.id, effect])
    );

    expect(byId.get("effect.provider.fcm-send")).toMatchObject({
      effectClass: "at-least-once-ambiguous",
      outcomeCertainty: "unknown-after-handoff",
    });
    expect(byId.get("effect.provider.openai-response")).toMatchObject({
      effectClass: "at-least-once-ambiguous",
      outcomeCertainty: "unknown-after-handoff",
    });
    expect(byId.get("effect.provider.auth0-management-mutation")).toMatchObject(
      {
        effectClass: "at-least-once-ambiguous",
        outcomeCertainty: "unknown-after-handoff",
      }
    );
    expect(byId.get("effect.db.admin-operation-lease")?.target).toContain(
      "lease"
    );
    expect(byId.get("effect.timer.scheduler")?.takeover).toContain(
      "effect quarantine"
    );
    expect(byId.get("effect.process.diagnostic-owner-probe")).toMatchObject({
      effectClass: "read-only-external",
      outcomeCertainty: "certain-after-return",
      shutdown:
        "none; signal zero does not terminate or signal the observed process",
    });
    expect(
      byId.get("effect.process.diagnostic-owner-probe")?.operationIds
    ).toEqual(
      expect.arrayContaining([
        "http.api-admin-camera-ai.get.api-admin-camera-detection-ai",
        "http.api-admin-camera-ai.post.api-admin-camera-detection-ai-runs",
      ])
    );
    expect(
      byId.get("effect.process.diagnostic-owner-probe")?.operationIds
    ).not.toContain(
      "http.api-admin-camera-ai.post.api-admin-camera-detection-crop-preview"
    );
    expect(byId.get("effect.process.runtime-termination")).toMatchObject({
      effectClass: "at-least-once-ambiguous",
      operationIds: [],
      outcomeCertainty: "unknown-after-handoff",
    });
  });

  // prove only concrete reconcile commits claim token fencing
  it("separates supporter local writes from token-fenced commits", () => {
    const byId = new Map(
      backendEffectInventory.effects.map((effect) => [effect.id, effect])
    );
    const fenced = byId.get("effect.db.supporter-commit");
    const local = byId.get("effect.db.supporter-local-write");
    const supporterSource = fs.readFileSync("server/lib/supporter.ts", "utf8");
    const commitStart = supporterSource.indexOf(
      "const commitSupporterReconcile"
    );
    const failureStart = supporterSource.indexOf(
      "const failSupporterReconcile"
    );
    const preferenceStart = supporterSource.indexOf(
      "export const setSupporterAdsEnabled"
    );
    const reconcileStart = supporterSource.indexOf(
      "export const reconcileSupporterSubject"
    );
    const commitSource = supporterSource.slice(commitStart, failureStart);
    const preferenceSource = supporterSource.slice(
      preferenceStart,
      reconcileStart
    );
    const runtimeCase = JSON.parse(
      fs.readFileSync(
        "tests/fixtures/backend-effects/supporter-stale-token-rejection.json",
        "utf8"
      )
    );

    expect(fenced).toMatchObject({
      effectClass: "transactionally-fenced",
      parityTests: ["tests/server/backend-effects-inventory.test.ts"],
    });
    expect(fenced?.operationIds).not.toContain(
      "http.api-supporter.get.api-supporter"
    );
    expect(fenced?.operationIds).not.toContain(
      "http.api-supporter.put.api-supporter-preferences"
    );
    expect(local).toMatchObject({
      effectClass: "at-least-once-ambiguous",
      fenceTokenPropagation: expect.stringContaining(
        "no reconcile fence protects these writes"
      ),
    });
    expect(local?.operationIds).toEqual(
      expect.arrayContaining([
        "http.api-supporter.get.api-supporter",
        "http.api-supporter.put.api-supporter-preferences",
      ])
    );
    expect(commitSource).toContain("work.leaseToken !== leaseToken");
    expect(commitSource).toContain("work.claimedGeneration !== generation");
    expect(commitSource.indexOf("work.leaseToken !== leaseToken")).toBeLessThan(
      commitSource.indexOf("SupporterSubscription.destroy")
    );
    expect(preferenceSource).not.toContain("leaseToken");
    expect(preferenceSource).not.toContain("claimedGeneration");
    expect(runtimeCase).toMatchObject({
      caseId: "supporter-reconcile-stale-token-rejection-v1",
      effectId: "effect.db.supporter-commit",
      executionStatus: "planned-runtime-validation",
      warning:
        "scenario definition only; no database execution is claimed by the static inventory",
    });
    expect(runtimeCase.assertions).toEqual(
      expect.arrayContaining([
        "runner A commit returns false",
        "runner B subscription and entitlement projection remains unchanged",
      ])
    );
  });

  // prove source bindings never use line numbers as identities
  it("uses stable file, symbol, and kind bindings", () => {
    // validate every source binding tuple
    for (const effect of backendEffectInventory.effects) {
      // validate every binding within the effect
      for (const binding of effect.sourceBindings) {
        expect(binding.path).toMatch(/^server\//);
        expect(binding.symbols.length).toBeGreaterThan(0);
        expect(binding.kinds.length).toBeGreaterThan(0);
        expect(binding).not.toHaveProperty("line");
      }
    }
  });

  // prove the independently owned ledgers form a complete many-to-many join
  it("matches every operation effect reference in both directions", () => {
    const effectsById = new Map<
      string,
      (typeof backendEffectInventory.effects)[number]
    >(backendEffectInventory.effects.map((effect) => [effect.id, effect]));
    const operations: Array<{
      effectIds: readonly string[];
      id: string;
    }> = [
      ...backendHttpOperations,
      ...backendRouteGuards,
      ...backendJobDefinitions,
      ...backendPublicApiEffectReferences.map((reference) => ({
        effectIds: reference.effectIds,
        id: reference.operationId,
      })),
    ];

    expect(
      backendPublicApiEffectReferences.map((reference) => reference.operationId)
    ).toEqual(
      backendPublicApiOperations.map((operation) => operation.operationId)
    );
    // validate every forward reference and reverse membership
    for (const operation of operations) {
      expect(Array.isArray(operation.effectIds)).toBe(true);
      // validate every effect attached to the operation
      for (const effectId of operation.effectIds) {
        const effect = effectsById.get(effectId);
        expect(effect, `${operation.id}:${effectId}`).toBeDefined();
        expect(effect?.operationIds).toContain(operation.id);
      }
    }

    // rebuild the reverse join from operation authority
    for (const effect of backendEffectInventory.effects) {
      const expectedOperationIds = operations
        .filter((operation) => operation.effectIds.includes(effect.id))
        .map((operation) => operation.id)
        .sort();
      expect([...effect.operationIds].sort()).toEqual(expectedOperationIds);
    }
  });
});
