// project the actual Luxon-owned Pacific refresh window for inert epoch inputs
const process = require("node:process");
const { createInterface } = require("node:readline");

const {
  getSsrRefreshWindow,
} = require("../../../shared/lib/ssrRefreshWindow.ts");

// serialize one exact canonical refresh-window result
function observe(line) {
  const epochMillis = Number(line);
  if (!Number.isSafeInteger(epochMillis)) {
    throw new Error(`invalid epoch fixture: ${line}`);
  }
  const window = getSsrRefreshWindow(new Date(epochMillis));
  return [
    line,
    window.classification,
    window.id,
    window.start.getTime(),
    window.end.getTime(),
  ].join("\t");
}

const lines = createInterface({ input: process.stdin, crlfDelay: Infinity });

// preserve input order across every boundary fixture
async function main() {
  // emit one observation per bounded epoch input
  for await (const line of lines) {
    process.stdout.write(`${observe(line)}\n`);
  }
}

// surface unexpected fixture failures to the differential checker
main().catch((error) => {
  process.stderr.write(`${error.stack ?? error}\n`);
  process.exitCode = 1;
});
