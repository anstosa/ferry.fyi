"use strict";

const fs = require("node:fs");
const process = require("node:process");
const ts = require("typescript");
const { RecurrenceRule } = require("node-schedule");

const serverSource = fs.readFileSync("server/server.ts", "utf8");
const cameraScheduleSource = fs.readFileSync(
  "server/lib/openaiCameraSchedule.ts",
  "utf8"
);
const serverFile = ts.createSourceFile(
  "server.ts",
  serverSource,
  ts.ScriptTarget.ESNext,
  true,
  ts.ScriptKind.TS
);
const slotMatch = cameraScheduleSource.match(/const SLOT_MINUTES = (\d+);/u);
if (!slotMatch) {
  throw new Error("OpenAI camera slot source drifted");
}
const slotMinutes = Number(slotMatch[1]);
const cameraMinutes = Array.from(
  { length: 60 / slotMinutes },
  (_, index) => index * slotMinutes
);

// find one actual top-level function declaration by name
const functionDeclaration = (name) => {
  const found = serverFile.statements.find(
    (statement) =>
      ts.isFunctionDeclaration(statement) && statement.name?.text === name
  );
  if (!found) {
    throw new Error(`scheduler function drifted: ${name}`);
  }
  return found;
};

// parse one current node-schedule spec object without evaluating job callbacks
const scheduleSpec = (call) => {
  const object = call.arguments[0];
  const wrapper = call.arguments[1];
  if (
    !ts.isObjectLiteralExpression(object) ||
    !ts.isCallExpression(wrapper) ||
    wrapper.expression.getText(serverFile) !== "safeScheduledTask" ||
    !ts.isStringLiteral(wrapper.arguments[0])
  ) {
    throw new Error("scheduler call shape drifted");
  }
  const values = {};
  // admit only the four current scheduling fields
  for (const property of object.properties) {
    if (!ts.isPropertyAssignment(property)) {
      throw new Error("scheduler property shape drifted");
    }
    const name = property.name.getText(serverFile);
    const initializer = property.initializer;
    if (name === "tz" && ts.isStringLiteral(initializer)) {
      values.tz = initializer.text;
    } else if (
      (name === "hour" || name === "second") &&
      ts.isNumericLiteral(initializer)
    ) {
      values[name] = Number(initializer.text);
    } else if (name === "minute" && ts.isNumericLiteral(initializer)) {
      values.minute = Number(initializer.text);
    } else if (name === "minute" && ts.isArrayLiteralExpression(initializer)) {
      values.minute = initializer.elements.map((element) => Number(element.getText(serverFile)));
    } else if (
      name === "minute" &&
      initializer.getText(serverFile) === "OPENAI_CAMERA_SCHEDULE_MINUTES"
    ) {
      values.minute = cameraMinutes;
    } else {
      throw new Error(`unsupported scheduler field: ${name}`);
    }
  }
  return { name: wrapper.arguments[0].text, spec: values };
};

const todayFareSpec = (() => {
  const declaration = functionDeclaration("scheduleTodayFareCatalogWarmup");
  let found;
  const visit = (node) => {
    if (
      ts.isCallExpression(node) &&
      node.expression.getText(serverFile) === "scheduleJob"
    ) {
      found = scheduleSpec(node);
      return;
    }
    ts.forEachChild(node, visit);
  };
  visit(declaration);
  if (!found) {
    throw new Error("daily fare schedule drifted");
  }
  return found;
})();

// collect actual recurring registrations in one function's source order
const functionSpecs = (name) => {
  const calls = [];
  const visit = (node) => {
    if (ts.isCallExpression(node)) {
      const callee = node.expression.getText(serverFile);
      if (callee === "scheduleJob" || callee === "scheduleTodayFareCatalogWarmup") {
        calls.push(node);
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(functionDeclaration(name));
  calls.sort((left, right) => left.getStart(serverFile) - right.getStart(serverFile));
  return calls.map((call) =>
    call.expression.getText(serverFile) === "scheduleTodayFareCatalogWarmup"
      ? todayFareSpec
      : scheduleSpec(call)
  );
};

const commonSpecs = [
  ...functionSpecs("scheduleBoatMaintenance"),
  ...functionSpecs("scheduleAdExposureCleanup"),
  ...functionSpecs("scheduleAutomaticLeaderboardCleanup"),
  ...functionSpecs("scheduleSupporterMaintenance"),
];
const passiveSpecs = [...commonSpecs, ...functionSpecs("startWsfCacheRefreshJobs")];
const ownerSpecs = [...commonSpecs, ...functionSpecs("startScheduler")];

// call only RecurrenceRule.nextInvocationDate without registering a job or timer
const nextDue = (spec, baseIso) => {
  const rule = new RecurrenceRule();
  rule.hour = spec.hour ?? null;
  rule.minute = spec.minute ?? null;
  rule.second = spec.second;
  if (spec.tz) {
    rule.tz = spec.tz;
  }
  const due = rule.nextInvocationDate(new Date(baseIso));
  if (!due) {
    throw new Error("current scheduler rule returned no next invocation");
  }
  return due.getTime();
};

const lines = [];
const actualBase = "2026-07-01T00:00:00.123Z";
// preserve source registration order for both actual post-listen branches
for (const [branch, specs] of [
  ["actual-passive", passiveSpecs],
  ["actual-owner", ownerSpecs],
]) {
  specs.forEach(({ name, spec }, index) => {
    lines.push(`${branch}|${index}|${name}|${nextDue(spec, actualBase)}`);
  });
}
lines.push(
  `exact-equality|${nextDue({ second: 0 }, "2026-07-01T00:00:00.000Z")}`
);
lines.push(
  `subsecond|${nextDue({ second: 0 }, "2026-07-01T00:00:59.800Z")}`
);
lines.push(
  `fall-repeated|${nextDue(
    { hour: 1, minute: 0, second: 0, tz: "America/Los_Angeles" },
    "2026-11-01T08:59:59.800Z"
  )}`
);
lines.push(
  `fall-between-occurrences|${nextDue(
    { hour: 1, minute: 0, second: 0, tz: "America/Los_Angeles" },
    "2026-11-01T08:30:00.000Z"
  )}`
);
lines.push(
  `spring-skipped|${nextDue(
    { hour: 2, minute: 0, second: 0, tz: "America/Los_Angeles" },
    "2026-03-08T09:59:59.800Z"
  )}`
);
lines.push(
  `spring-before-gap|${nextDue(
    { hour: 2, minute: 0, second: 0, tz: "America/Los_Angeles" },
    "2026-03-08T09:30:00.000Z"
  )}`
);

if (lines.length !== 35) {
  throw new Error(`current scheduler clock fixture drift: ${lines.length}`);
}
if (process.argv.includes("--emit")) {
  process.stdout.write(`${lines.join("\n")}\n`);
} else {
  process.stdout.write(
    `current scheduler clock oracle: ${lines.length} next-due observations passed\n`
  );
}
