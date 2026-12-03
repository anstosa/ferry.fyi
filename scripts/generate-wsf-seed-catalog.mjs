import { createHash } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";

import { convert } from "html-to-text";

const source = new URL("../shared/data/wsf-core.json", import.meta.url);
const terminalOverrides = new URL(
  "../shared/data/terminals.json",
  import.meta.url
);
const cameraOverrides = new URL("../shared/data/cameras.json", import.meta.url);
const output = new URL(
  "../rust/runtime/data/wsf-seed-catalog.json",
  import.meta.url
);
const write = process.argv[2] === "--write";
const check = process.argv[2] === "--check";
// require an explicit generation or comparison action
if ((!write && !check) || process.argv.length !== 3) {
  throw new Error("Pass exactly --write or --check");
}

// bind generated data to the reviewed literal inputs
const digest = (source) => createHash("sha256").update(source).digest("hex");
const [rawSeed, rawTerminals, rawCameras] = await Promise.all(
  [source, terminalOverrides, cameraOverrides].map((file) => readFile(file))
);
const seed = JSON.parse(rawSeed);
const terminals = JSON.parse(rawTerminals);
const cameras = JSON.parse(rawCameras);
const texts = new Map();
const urls = new Set();
// apply the installed Bulletin.normalizeInput body conversion exactly once per value
for (const terminal of Object.values(seed.terminals)) {
  for (const bulletin of terminal.bulletins) {
    texts.set(
      digest(bulletin.bodyHTML),
      convert(bulletin.bodyHTML, { wordwrap: false })
    );
    // seed URLs are a closed numeric landing shape; do not grant a general URL parser
    if (bulletin.url !== `/${terminal.id}/alerts`) {
      throw new Error(
        "Bundled WSF bulletin URL requires a new reviewed projection"
      );
    }
    urls.add(bulletin.url);
  }
}

// match the checked-in North American seed's localeCompare order, retaining ties
const rank = (values) => {
  const unique = [...new Set(values)].sort((a, b) =>
    a.localeCompare(b, "en-US")
  );
  let rank = 0;
  // Locale-equivalent values keep their stable source order at the caller
  return Object.fromEntries(
    unique.map((text, index) => {
      if (index > 0 && unique[index - 1].localeCompare(text, "en-US") !== 0) {
        rank += 1;
      }
      return [text, rank];
    })
  );
};
const aliases = new Map();
// Node selects the first matching terminal in JS numeric own-key order
for (const terminal of Object.values(seed.terminals)) {
  const effective = { ...terminal, ...terminals[terminal.id] };
  for (const alias of effective.aliases) {
    if (!aliases.has(alias)) {
      aliases.set(alias, effective.abbreviation);
    }
  }
}
const result =
  JSON.stringify(
    {
      sourceSha256: digest(rawSeed),
      terminalOverrideSha256: digest(rawTerminals),
      cameraOverrideSha256: digest(rawCameras),
      html: Object.fromEntries([...texts.entries()].sort()),
      landingUrls: [...urls].sort(),
      terminalNames: rank(
        Object.values(seed.terminals).map(
          (terminal) => terminals[terminal.id]?.name ?? terminal.name
        )
      ),
      cameraTitles: rank(
        Object.values(seed.cameras).map(
          (camera) => cameras[camera.id]?.title ?? camera.title
        )
      ),
      aliases: Object.fromEntries(aliases),
    },
    null,
    2
  ) + "\n";
// check never materializes a changed source in the working tree
if (write) {
  await writeFile(output, result);
} else if ((await readFile(output, "utf8")) !== result) {
  throw new Error("Bundled WSF seed catalog is stale");
}
