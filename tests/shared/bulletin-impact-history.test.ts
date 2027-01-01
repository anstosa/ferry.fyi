import { describe, expect, it } from "vitest";

import { classifyBulletinLevel } from "../../shared/lib/bulletins";
import history from "../fixtures/bulletin-impact-history.json";

// retain the reviewed historical category moves across classifier updates
describe("historical bulletin impact", () => {
  // exercise real titles and bodies after collapsing identical terminal copies
  it.each(history)("$id $category: $title", (bulletin) => {
    expect(classifyBulletinLevel(bulletin)).toBe(bulletin.expectedLevel);
  });
});
