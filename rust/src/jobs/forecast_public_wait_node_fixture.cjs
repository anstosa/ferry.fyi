"use strict";

const fs = require("node:fs");
const path = require("node:path");

const root = path.resolve(__dirname, "../../..");
const source = fs.readFileSync(
  path.join(root, "server/services/public/schedules.ts"),
  "utf8"
);

// extract one declaration without recreating its promise ordering
const extractDeclaration = (startMarker, endMarker) => {
  const start = source.indexOf(startMarker);
  const end = source.indexOf(endMarker, start);
  // missing or reversed markers invalidate the source oracle
  if (start < 0 || end <= start) {
    throw new Error(`cannot extract ${startMarker}`);
  }
  return source.slice(start, end).trim();
};

const waitMilliseconds = Number(
  source.match(/const SCHEDULE_REFRESH_WAIT_MS = (\d+);/)?.[1]
);
// the Rust constant must remain tied to the actual request wait
if (waitMilliseconds !== 800) {
  throw new Error(`unexpected public schedule wait: ${waitMilliseconds}`);
}

const waitSource = extractDeclaration(
  "const wait =",
  "\n\nconst timestamp"
).replace("(milliseconds: number): Promise<void>", "(milliseconds)");
const raceSource = extractDeclaration(
  "const waitForRefresh =",
  "\n\n// return one schedule"
)
  .replace("refreshPromise: Promise<unknown>", "refreshPromise")
  .replace("): Promise<boolean>", ")");

// execute the extracted functions with a deterministic callback queue
const createRace = () => {
  const timers = [];
  const compileRace = new Function(
    "setTimeout",
    "SCHEDULE_REFRESH_WAIT_MS",
    `"use strict";\n${waitSource}\n${raceSource}\nreturn waitForRefresh;`
  );
  const waitForRefresh = compileRace((callback, milliseconds) => {
    timers.push({ callback, milliseconds });
  }, waitMilliseconds);
  return { timers, waitForRefresh };
};

// settle both source event orders before observing the promise result
const run = async () => {
  const completionFirst = createRace();
  let finishCompletionFirst;
  const completionFirstWorker = new Promise((resolve) => {
    finishCompletionFirst = resolve;
  });
  const completionFirstResult = completionFirst.waitForRefresh(
    completionFirstWorker
  );
  finishCompletionFirst();
  await Promise.resolve();
  completionFirst.timers[0].callback();

  const timeoutFirst = createRace();
  let finishTimeoutFirst;
  const timeoutFirstWorker = new Promise((resolve) => {
    finishTimeoutFirst = resolve;
  });
  const timeoutFirstResult = timeoutFirst.waitForRefresh(timeoutFirstWorker);
  timeoutFirst.timers[0].callback();
  await Promise.resolve();
  finishTimeoutFirst();

  // both extracted timer registrations must use the source constant
  if (
    completionFirst.timers[0].milliseconds !== waitMilliseconds ||
    timeoutFirst.timers[0].milliseconds !== waitMilliseconds
  ) {
    throw new Error("public schedule timer duration changed");
  }
  const completionFirstOutcome = (await completionFirstResult)
    ? "Finished"
    : "TimedOut";
  const timeoutFirstOutcome = (await timeoutFirstResult)
    ? "Finished"
    : "TimedOut";
  process.stdout.write(
    "forecast public wait oracle begin\n" +
      `completion-before-timeout=${completionFirstOutcome}\n` +
      `timeout-before-completion=${timeoutFirstOutcome}\n` +
      "forecast public wait oracle end\n"
  );
};

run().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
