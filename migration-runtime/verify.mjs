import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const directory = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(directory, "..");
const dockerfile = fs.readFileSync(path.join(directory, "Dockerfile"), "utf8");
const dockerignore = fs.readFileSync(
  path.join(directory, "Dockerfile.dockerignore"),
  "utf8"
);
const appPackage = JSON.parse(
  fs.readFileSync(path.join(root, "package.json"), "utf8")
);
const migrationPackage = JSON.parse(
  fs.readFileSync(path.join(directory, "package.json"), "utf8")
);
const inventory = JSON.parse(
  fs.readFileSync(
    path.join(root, "docs/backend-inventory/persistence-current.json"),
    "utf8"
  )
);

// require the exact narrow dependency surface
assert.deepEqual(Object.keys(migrationPackage.dependencies).sort(), [
  "pg",
  "pg-hstore",
  "sequelize",
  "sequelize-cli",
]);
assert.deepEqual(
  migrationPackage.dependencies,
  Object.fromEntries(
    Object.keys(migrationPackage.dependencies).map((name) => [
      name,
      appPackage.dependencies[name],
    ])
  )
);
assert.equal(migrationPackage.engines.node, appPackage.engines.node);
assert.equal(migrationPackage.version, appPackage.version);
assert.equal(
  migrationPackage.resolutions["sequelize/uuid"],
  appPackage.resolutions["sequelize/uuid"]
);
assert.equal(migrationPackage.scripts, undefined);

// send only the one-shot inputs to the builder
assert.equal(dockerignore.split("\n")[0], "*");
assert.deepEqual(
  dockerignore
    .split("\n")
    .filter((entry) => entry.startsWith("!"))
    .sort(),
  [
    "!.sequelizerc",
    "!migration-runtime",
    "!migration-runtime/package.json",
    "!sequelize.config.json",
    "!server",
    "!server/migrations",
    "!server/migrations/**",
    "!shared",
    "!shared/data",
    "!shared/data/wsf-core.json",
    "!yarn.lock",
  ].sort()
);

const migrationStage = dockerfile.split("FROM ${NODE_IMAGE} AS migration\n")[1];

// reject packaging any legacy application or renderer source
assert.ok(migrationStage, "missing migration stage");
assert.match(
  migrationStage,
  /COPY --chown=node:node server\/migrations \.\/server\/migrations/u
);
assert.match(
  migrationStage,
  /COPY --chown=node:node \.sequelizerc sequelize\.config\.json \.\//u
);
assert.match(
  migrationStage,
  /COPY --chown=node:node shared\/data\/wsf-core\.json \.\/shared\/data\/wsf-core\.json/u
);
assert.doesNotMatch(migrationStage, /(?:COPY|ADD)\s+(?:\.\s|server\s|dist\s)/u);
assert.doesNotMatch(migrationStage, /renderer|server\.js|start:prod/u);
assert.match(migrationStage, /USER node/u);
assert.match(
  migrationStage,
  /CMD \["node", "node_modules\/sequelize-cli\/lib\/sequelize", "db:migrate"\]/u
);

const migrationPaths = fs
  .readdirSync(path.join(root, "server/migrations"), { withFileTypes: true })
  .filter((entry) => entry.isFile() && /\.(?:cjs|cts|js|ts)$/u.test(entry.name))
  .map((entry) => `server/migrations/${entry.name}`)
  .sort();
const orderHash = crypto
  .createHash("sha256")
  .update(`${migrationPaths.join("\n")}\n`)
  .digest("hex");

// bind the image input to the reviewed migration inventory
assert.equal(migrationPaths.length, inventory.migrations.count);
assert.equal(orderHash, inventory.migrations.orderHash);
assert.deepEqual(
  migrationPaths,
  inventory.migrations.migrations.map((migration) => migration.path)
);

process.stdout.write(
  `${JSON.stringify({
    migrationCount: migrationPaths.length,
    migrationOrderSha256: orderHash,
    runtimeFiles: [
      ".sequelizerc",
      "sequelize.config.json",
      "server/migrations",
      "shared/data/wsf-core.json",
      "node_modules",
    ],
  })}\n`
);
