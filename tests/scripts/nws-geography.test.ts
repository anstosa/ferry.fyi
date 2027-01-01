import { describe, expect, it } from "vitest";

import geography from "../../shared/data/nws-geography.json";
import routes from "../../shared/data/route-terminal-ids.json";
import overrides from "../../shared/data/terminals.json";
import core from "../../shared/data/wsf-core.json";
import { validateNwsGeography } from "../../scripts/check-nws-geography.mjs";

// exercise the geographic check against the bundled catalog
describe("NWS geography build check", () => {
  // validate active pair coverage from the canonical directories
  it("accepts the reviewed catalog", () => {
    expect(
      validateNwsGeography(geography, routes, core.terminals, overrides)
    ).toEqual({ terminals: 19, pairs: 19 });
  });

  // catch unexplained omissions from a multi-stop route
  it("rejects a missing selected crossing", () => {
    const { "13:18": _, ...pairs } = geography.pairs;
    expect(() =>
      validateNwsGeography(
        { ...geography, pairs },
        routes,
        core.terminals,
        overrides
      )
    ).toThrow("canonical ferry route inventory");
  });

  // catch longitude and latitude order errors
  it("rejects coordinates outside the region", () => {
    const edited = structuredClone(geography);
    edited.pairs["3:7"].paths[0][2].reverse();
    expect(() =>
      validateNwsGeography(edited, routes, core.terminals, overrides)
    ).toThrow("Invalid NWS crossing path for 3:7");
  });

  // catch the wrong path assigned to otherwise valid terminal ids
  it("rejects geographically unrelated dock endpoints", () => {
    const edited = structuredClone(geography);
    edited.pairs["3:7"].paths = edited.pairs["16:21"].paths;
    expect(() =>
      validateNwsGeography(edited, routes, core.terminals, overrides)
    ).toThrow("Invalid NWS crossing path for 3:7");
  });
});
