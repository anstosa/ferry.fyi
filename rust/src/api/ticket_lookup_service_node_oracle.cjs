"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { compileFunction } = require("node:vm");
const ts = require("typescript");

const root = path.resolve(__dirname, "../../..");
const NOW = 1795608000456;
const SUBJECT = "fixture-subject";
const A = "fixture-a";
const B = "fixture-b";

// Read exact source declarations without application/provider imports.
function parse(relative) {
  const filename = path.join(root, relative);
  return ts.createSourceFile(
    filename,
    fs.readFileSync(filename, "utf8"),
    ts.ScriptTarget.Latest,
    true
  );
}

// Extract one named variable from the canonical shared helper.
function declaration(source, name) {
  const matches = source.statements.filter(
    (statement) =>
      ts.isVariableStatement(statement) &&
      statement.declarationList.declarations.some(
        (item) => item.name.getText(source) === name
      )
  );
  assert.equal(matches.length, 1, name);
  return matches[0].getText(source);
}

// Compile only actual source with closed fixture effects.
function compile(source, bindings) {
  const result = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    reportDiagnostics: true,
  });
  assert.equal(result.diagnostics?.length ?? 0, 0);
  const exports = {};
  compileFunction(result.outputText, ["exports", ...Object.keys(bindings)])(
    exports,
    ...Object.values(bindings)
  );
  return exports;
}

// Keep the actual source's typed unavailable branch distinct from unrelated errors.
class FixtureUnavailable extends Error {
  constructor() {
    super("fixture unavailable");
    this.status = 503;
  }
}

// Construct the same synthetic ticket shape as the Rust fixture.
function ticket(id) {
  return {
    description: "fixture",
    expirationDate: null,
    id,
    name: "fixture",
    plu: "",
    price: "0",
    status: "fixture",
    usesRemaining: 1,
  };
}

// One fresh isolated copy of the actual process-local source.
function fixture(plan) {
  const state = {
    now: NOW,
    trace: [],
    persisted: new Map(),
    plan: [...plan],
    readError: false,
    writeError: false,
    pending: false,
    release: null,
  };
  const shared = parse("shared/lib/tickets.ts");
  const source = parse("server/lib/wsf/ticketLookup.ts");
  const settings = parse("server/lib/wsf/ticketSettings.ts");
  const { getTicketLookupId } = compile(
    [
      declaration(shared, "TICKET_LOOKUP_ID_PARAMETERS"),
      declaration(shared, "getTicketLookupId"),
    ].join("\n"),
    {}
  );
  const { TICKET_LOOKUP_CACHE_TTL_SECONDS } = compile(
    declaration(settings, "TICKET_LOOKUP_CACHE_TTL_SECONDS"),
    {}
  );
  const service = compile(
    source.statements
      .filter((statement) => !ts.isImportDeclaration(statement))
      .map((statement) => statement.getText(source))
      .join("\n"),
    {
      Date: { now: () => state.now },
      TICKET_LOOKUP_CACHE_TTL_SECONDS,
      getTicketLookupId,
      TicketLookupUnavailableError: FixtureUnavailable,
      async getTicketLookupUserAgent() {
        state.trace.push("settings");
        return "FerryFYI/1.0";
      },
      async fetchTicket(id, { userAgent }) {
        assert.equal(userAgent, "FerryFYI/1.0");
        state.trace.push(`provider:${id}`);
        state.now += 1000;
        assert.ok(state.plan.length);
        const value = state.plan.shift();
        // Hold one synthetic in-progress provider call for reset testing.
        if (state.pending) {
          await new Promise((resolve) => {
            state.release = resolve;
          });
        }
        // Preserve typed and untyped provider rejection independently.
        if (value instanceof Error) {
          throw value;
        }
        return value;
      },
      async readUserTicket(subject, id, maximumAge) {
        assert.equal(subject, SUBJECT);
        state.trace.push(`read:${id}`);
        // Script a read failure without changing stored rows.
        if (state.readError) {
          throw new Error("read");
        }
        const row = state.persisted.get(id);
        return (
          row && {
            ...row,
            fresh: row.sourceUpdatedAt + maximumAge > state.now / 1000,
          }
        );
      },
      async writeUserTicket(subject, id, result) {
        assert.equal(subject, SUBJECT);
        state.trace.push(`write:${id}`);
        // Script a write failure without mutating persisted fixture state.
        if (state.writeError) {
          throw new Error("write");
        }
        state.persisted.set(id, result);
      },
      async deleteUserTicket(subject, id) {
        assert.equal(subject, SUBJECT);
        state.trace.push(`delete:${id}`);
        state.persisted.delete(id);
      },
      console: {
        error(message) {
          assert.ok(
            message === "Failed to read account ticket cache" ||
              message === "Failed to write account ticket cache"
          );
          state.trace.push(
            message.includes("read") ? "diagnostic:Read" : "diagnostic:Write"
          );
        },
      },
    }
  );
  return { service, state };
}

// Match Rust result projection while excluding sensitive payload data.
function resultLabel(result) {
  return result.ticket
    ? `hit:${result.ticket.id}:${result.sourceUpdatedAt}`
    : `miss:${result.sourceUpdatedAt}`;
}

// Distinguish source typed unavailability from other failure.
async function observeResult(promise) {
  try {
    return resultLabel(await promise);
  } catch (error) {
    return error instanceof FixtureUnavailable ? "unavailable" : "failed";
  }
}

// Emit only deterministic synthetic result and effect-order categories.
function emit(name, results, state) {
  process.stdout.write(
    `TICKET_LOOKUP\t${name}\t${results.join("|")}\t${state.trace.join("|")}\n`
  );
}

// Exercise all changed source service branches without an external effect.
async function main() {
  {
    const { service, state } = fixture([]);
    state.persisted.set(A, {
      ticket: ticket(A),
      sourceUpdatedAt: (NOW - 1000) / 1000,
    });
    emit(
      "fresh-persisted",
      [await observeResult(service.lookupTicket(A, SUBJECT))],
      state
    );
  }
  for (const [name, value] of [
    ["stale-unavailable", new FixtureUnavailable()],
    ["stale-other", new Error("other")],
    ["stale-miss", null],
  ]) {
    const { service, state } = fixture([value]);
    state.persisted.set(A, {
      ticket: ticket(A),
      sourceUpdatedAt: (NOW - 1800000) / 1000,
    });
    emit(name, [await observeResult(service.lookupTicket(A, SUBJECT))], state);
  }
  {
    const { service, state } = fixture([ticket(A), ticket(B)]);
    const first = service.lookupTicket(A);
    const duplicate = service.lookupTicket(A);
    const second = service.lookupTicket(B);
    const results = await Promise.all(
      [first, duplicate, second].map(observeResult)
    );
    results.push(await observeResult(service.lookupTicket(A)));
    emit("fifo", results.slice(1), state);
  }
  {
    const { service, state } = fixture([ticket(A)]);
    const first = await observeResult(service.lookupTicket(A));
    state.readError = true;
    state.writeError = true;
    emit(
      "cache-failure",
      [first, await observeResult(service.lookupTicket(A, SUBJECT))],
      state
    );
  }
  {
    const { service, state } = fixture([ticket(A)]);
    state.pending = true;
    const first = service.lookupTicket(A);
    // Let the actual Promise tail start and reach the controlled provider.
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(typeof state.release, "function");
    service.resetTicketLookupRuntime();
    state.release();
    emit(
      "reset-active",
      [
        await observeResult(first),
        await observeResult(service.lookupTicket(A)),
      ],
      state
    );
  }
  {
    const { service, state } = fixture([new FixtureUnavailable(), ticket(B)]);
    const [first, second] = await Promise.all([
      observeResult(service.lookupTicket(A)),
      observeResult(service.lookupTicket(B)),
    ]);
    emit("rejected-tail", [first, second], state);
  }
  {
    const { service, state } = fixture([ticket(A)]);
    const first = await observeResult(service.lookupTicket(A, SUBJECT));
    await service.forgetTicket(A, SUBJECT);
    assert.equal(state.persisted.size, 0);
    emit(
      "forget",
      [first, await observeResult(service.lookupTicket(A))],
      state
    );
  }
}

// Run the canonical shared lookup helper and saved QR wrapper against closed inputs.
function observeLookupIds() {
  const shared = parse("shared/lib/tickets.ts");
  const { getTicketLookupId, getSavedTicketLookupId } = compile(
    [
      "TICKET_LOOKUP_ID_PARAMETERS",
      "QR_SAVED_TICKET_PREFIX",
      "getTicketLookupId",
      "parseSavedTicketCode",
      "getSavedTicketLookupId",
    ]
      .map((name) => declaration(shared, name))
      .join("\n"),
    {}
  );
  const fixtures = [
    ["plain", "  fixture  "],
    ["empty", "\uFEFF\u00A0"],
    [
      "priority",
      "https://example.invalid/path/a%2Fb?ticketId=low&VisualID=%20preferred%20",
    ],
    [
      "blank-duplicate",
      "https://example.invalid/path/a%2Fb?VisualID=+&VisualID=ignored&id=next",
    ],
    ["path", "https://example.invalid/path/a%2Fb/"],
    ["invalid-path", "https://example.invalid/path/%FF"],
    ["empty-path", "https://example.invalid/"],
    ["form", "?id=other&VisualID=a+b%2Bc"],
    ["lossy", "https://example.invalid/?VisualID=%EF%BF%BD%FF"],
    ["malformed", "https://example.invalid/?VisualID=%ZZ"],
    ["path-plus", "https://example.invalid/path/a+b"],
    ["non-special", "mailto:fixture@example.invalid"],
    ["case-sensitive", "visualid=lower&id=selected"],
    ["saved-barcode", "  fixture "],
    ["saved-qr", "qr:%3FVisualID%3Dabc%252Bdef"],
    ["saved-malformed", "qr:%ZZ"],
    ["saved-empty", "qr:"],
  ];
  // Use raw bytes for output so whitespace and replacement characters remain exact.
  for (const [name, raw] of fixtures) {
    const result = name.startsWith("saved-")
      ? getSavedTicketLookupId(raw)
      : getTicketLookupId(raw);
    process.stdout.write(
      `TICKET_ID\t${name}\t${Buffer.from(result).toString("hex")}\n`
    );
  }
}

main()
  .then(observeLookupIds)
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
