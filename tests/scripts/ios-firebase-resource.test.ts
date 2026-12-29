import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  unlinkSync,
  writeFileSync
} from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";

import { afterEach, describe, expect, it } from "vitest";

const helper = join(process.cwd(), "ios/App/bundle-firebase-config.sh");
const project = "ios/App/Ferry FYI.xcodeproj/project.pbxproj";
const fixturePlist = `<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>BUNDLE_ID</key><string>fixture.invalid</string></dict></plist>
`;
const fixtures: string[] = [];

// remove only the synthetic build fixtures
afterEach(() => {
  fixtures.splice(0).forEach((path) => rmSync(path, { recursive: true }));
});

// provide xcode's source and product settings without a real config
const fixture = () => {
  const root = mkdtempSync(join(tmpdir(), "ferry-ios-firebase-"));
  fixtures.push(root);
  const sourceRoot = join(root, "iOS project");
  const buildDir = join(root, "Build products");
  const bundle = "Ferry FYI.app";
  const source = join(sourceRoot, "App", "GoogleService-Info.plist");
  const destination = join(buildDir, bundle, "GoogleService-Info.plist");
  const tools = join(root, "tools");
  mkdirSync(join(sourceRoot, "App"), { recursive: true });
  mkdirSync(join(buildDir, bundle), { recursive: true });
  mkdirSync(tools);

  // use the standard plist reader on hosts without apple's plutil
  if (process.platform !== "darwin") {
    writeFileSync(
      join(tools, "plutil"),
      `#!/bin/sh
test "$#" -eq 4 && test "$1" = -lint && test "$2" = -s && test "$3" = -- || exit 2
exec python3 -c 'import plistlib, sys; plistlib.load(open(sys.argv[1], "rb"))' "$4"
`,
      { mode: 0o700 }
    );
  }

  return {
    source,
    destination,
    // execute the same helper used by the app target
    build: () =>
      spawnSync("/bin/sh", [helper], {
        encoding: "utf8",
        env: {
          ...process.env,
          PATH: [tools, process.env.PATH].join(delimiter),
          SRCROOT: sourceRoot,
          TARGET_BUILD_DIR: buildDir,
          UNLOCALIZED_RESOURCES_FOLDER_PATH: bundle
        }
      })
  };
};

describe("optional iOS Firebase configuration", () => {
  // verify app-target placement and the generated resource path
  it("runs its resource helper after the app's resource phase", () => {
    const pbx = readFileSync(project, "utf8");
    const app = pbx.split("/* Ferry FYI */ = {")[1]?.split("buildRules = (")[0];
    expect(app).toMatch(
      /\/\* Resources \*\/,\s+\w+ \/\* Bundle Firebase configuration \*\//u
    );
    expect(pbx).toContain("alwaysOutOfDate = 1");
    expect(pbx).toContain(
      "$(TARGET_BUILD_DIR)/$(UNLOCALIZED_RESOURCES_FOLDER_PATH)/GoogleService-Info.plist"
    );
    expect(pbx).toContain("bundle-firebase-config.sh");
  });

  // retain the supplied plist bytes at the bundle lookup path
  it("copies a supplied valid plist into the built bundle", () => {
    const { source, destination, build } = fixture();
    writeFileSync(source, fixturePlist);
    expect(build().status).toBe(0);
    expect(readFileSync(destination, "utf8")).toBe(fixturePlist);
  });

  // cover a fresh build and incremental removal of a previously copied file
  it("builds without a plist and purges stale bundle output", () => {
    const { source, destination, build } = fixture();
    expect(build().status).toBe(0);
    expect(existsSync(destination)).toBe(false);
    writeFileSync(source, fixturePlist);
    expect(build().status).toBe(0);
    unlinkSync(source);
    expect(build().status).toBe(0);
    expect(existsSync(destination)).toBe(false);
  });

  // reject malformed input without logging its contents or retaining old data
  it("fails a malformed plist even when a prior build was provisioned", () => {
    const { source, destination, build } = fixture();
    writeFileSync(source, fixturePlist);
    expect(build().status).toBe(0);
    writeFileSync(source, "<plist>synthetic-invalid-content");
    const result = build();
    expect(result.status).toBe(1);
    expect(result.stderr).toContain("invalid GoogleService-Info.plist");
    expect(result.stderr).not.toContain("synthetic-invalid-content");
    expect(existsSync(destination)).toBe(false);
  });
});
