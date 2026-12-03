"use strict";

const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const ts = require("typescript");
const { DateTime } = require("luxon");

const ROOT = path.resolve(__dirname, "../../..");
const DEMAND_SOURCE = path.join(ROOT, "server/lib/demandCalendar.ts");
const FORECAST_SOURCE = path.join(ROOT, "server/lib/forecast.ts");
const MATH_SOURCE = path.join(ROOT, "shared/lib/math.ts");
const MODEL_SOURCE = path.join(ROOT, "server/models/DemandEvent.ts");

// parse one authoritative TypeScript source with its original filename
const parseSource = (filename) => {
  const text = fs.readFileSync(filename, "utf8");
  return {
    file: ts.createSourceFile(filename, text, ts.ScriptTarget.Latest, true),
    text,
  };
};

// collect exact variable declarations by identifier name
const variableDeclarations = (parsed, name) => {
  const matches = [];
  // inspect the complete actual source syntax tree
  const visit = (node) => {
    // retain only the requested initialized identifier declaration
    if (
      ts.isVariableDeclaration(node) &&
      ts.isIdentifier(node.name) &&
      node.name.text === name &&
      node.initializer
    ) {
      matches.push(node);
    }
    ts.forEachChild(node, visit);
  };
  visit(parsed.file);
  return matches;
};

// require one exact actual initializer before executing the source module
const uniqueInitializer = (parsed, name) => {
  const matches = variableDeclarations(parsed, name);
  // source duplication or removal invalidates the reviewed fragment
  if (matches.length !== 1) {
    throw new Error(
      `expected one ${name} declaration, found ${matches.length}`
    );
  }
  return matches[0].initializer.getText(parsed.file);
};

// verify the exact source declarations covered by the differential matrix
const verifyDemandSourceShape = (parsed) => {
  const requiredDeclarations = [
    "SCHOOL_BREAK_PRESSURE",
    "SPORTS_EVENT_PRESSURE",
    "SUMMER_WEEKEND_PRESSURE",
    "GATEWAY_TERMINAL_IDS",
    "RECREATION_TERMINAL_IDS",
    "getThirdMonday",
    "isGenericSchoolBreak",
    "getSchoolBreakPressure",
    "isGatewayToRecreation",
    "isRecreationToGateway",
    "getSummerWeekendPressure",
    "getSportsEventPressure",
    "getDemandCalendarProfile",
  ];
  // require each actual pressure or direction declaration exactly once
  for (const name of requiredDeclarations) {
    uniqueInitializer(parsed, name);
  }
  const interfaces = [];
  // locate the held event interface used at the TypeScript boundary
  const visit = (node) => {
    // retain only the exact public event interface
    if (
      ts.isInterfaceDeclaration(node) &&
      node.name.text === "DemandCalendarEvent"
    ) {
      interfaces.push(node);
    }
    ts.forEachChild(node, visit);
  };
  visit(parsed.file);
  // interface duplication or removal invalidates the owned Rust record
  if (interfaces.length !== 1) {
    throw new Error(
      `expected one DemandCalendarEvent interface, found ${interfaces.length}`
    );
  }
  const fields = interfaces[0].members.map((member) =>
    member.getText(parsed.file)
  );
  const expected = [
    "endsAt: number;",
    "eventType: DemandEventType;",
    "pressure: number;",
    "startsAt: number;",
    "title: string;",
  ];
  // exact field order prevents a narrow fixture from masking record drift
  if (JSON.stringify(fields) !== JSON.stringify(expected)) {
    throw new Error(`DemandCalendarEvent shape drifted: ${fields.join(" ")}`);
  }
};

// verify the persisted event union represented by the Rust enum
const verifyEventTypeShape = (parsed) => {
  const aliases = [];
  // inspect the actual model syntax without initializing Sequelize
  const visit = (node) => {
    // retain only the persisted event type alias
    if (
      ts.isTypeAliasDeclaration(node) &&
      node.name.text === "DemandEventType"
    ) {
      aliases.push(node);
    }
    ts.forEachChild(node, visit);
  };
  visit(parsed.file);
  // exact alias ownership must remain unique
  if (aliases.length !== 1) {
    throw new Error(
      `expected one DemandEventType alias, found ${aliases.length}`
    );
  }
  const type = aliases[0].type.getText(parsed.file);
  // reject any new event variant until the held Rust enum is reviewed
  if (type !== '"school-break" | "sports" | "summer-weekend"') {
    throw new Error(`DemandEventType drifted: ${type}`);
  }
};

// verify forecast naming still consumes the same shared travel semantics
const verifyForecastWindowShape = (parsed) => {
  const source = uniqueInitializer(parsed, "isSportsTravelWindow");
  const required = [
    'new Set(["1", "7", "8", "9", "14", "16", "17"])',
    '"3",\n    "4",\n    "5",\n    "10",\n    "11",\n    "12",\n    "13",\n    "15",\n    "18",\n    "20",\n    "21",\n    "22"',
    "hoursFromStart >= -4 && hoursFromStart <= 1",
    "hoursFromStart >= 2 && hoursFromStart <= 7",
  ];
  // require every terminal and inclusive threshold fragment from the actual duplicate
  for (const snippet of required) {
    // missing shared semantics would make reuse by the Rust profile unsafe
    if (!source.includes(snippet)) {
      throw new Error(`forecast sports window drifted: ${snippet}`);
    }
  }
};

// transpile and execute one actual TypeScript module with bounded imports
const loadTypeScriptModule = (filename, requireModule) => {
  const source = fs.readFileSync(filename, "utf8");
  const output = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
    fileName: filename,
    reportDiagnostics: true,
  });
  // reject syntax or erasure failures instead of evaluating a partial oracle
  if (output.diagnostics && output.diagnostics.length !== 0) {
    throw new Error(
      ts.formatDiagnosticsWithColorAndContext(output.diagnostics, {
        getCanonicalFileName: (value) => value,
        getCurrentDirectory: () => ROOT,
        getNewLine: () => "\n",
      })
    );
  }
  const module = { exports: {} };
  vm.compileFunction(output.outputText, ["require", "module", "exports"], {
    filename,
  })(requireModule, module, module.exports);
  return module.exports;
};

// load the actual shared math and demand-calendar modules without server startup
const loadDemandCalendar = () => {
  const demandParsed = parseSource(DEMAND_SOURCE);
  verifyDemandSourceShape(demandParsed);
  verifyEventTypeShape(parseSource(MODEL_SOURCE));
  verifyForecastWindowShape(parseSource(FORECAST_SOURCE));
  const math = loadTypeScriptModule(MATH_SOURCE, (specifier) => {
    throw new Error(`unexpected shared math import: ${specifier}`);
  });
  return loadTypeScriptModule(DEMAND_SOURCE, (specifier) => {
    // supply only the two imports retained by actual demand-calendar JavaScript
    if (specifier === "luxon") {
      return { DateTime, Interval: require("luxon").Interval };
    }
    // bind the actual transpiled shared helper implementation
    if (specifier === "shared/lib/math") {
      return math;
    }
    throw new Error(`unexpected demand-calendar import: ${specifier}`);
  });
};

// decode one exact binary64 payload emitted by the Rust fixture
const numberFromBits = (hex) => {
  const buffer = Buffer.from(hex, "hex");
  // malformed vectors must not reach the actual TypeScript implementation
  if (buffer.length !== 8) {
    throw new Error(`invalid binary64 payload: ${hex}`);
  }
  return buffer.readDoubleBE();
};

// spell one JavaScript number by its exact binary64 payload
const bits = (value) => {
  const buffer = Buffer.allocUnsafe(8);
  buffer.writeDoubleBE(value);
  return buffer.toString("hex");
};

// parse one semicolon-delimited held-event list
const parseEvents = (encoded, caseId) => {
  // an empty field is the source default empty event list
  if (encoded === "") {
    return [];
  }
  return encoded.split(";").map((record, index) => {
    const [eventType, endsAt, pressure, startsAt] = record.split(",");
    // require the exact four-field transport shape
    if (
      [eventType, endsAt, pressure, startsAt].some(
        (value) => value === undefined
      )
    ) {
      throw new Error(`invalid event record for ${caseId}: ${record}`);
    }
    return {
      endsAt: numberFromBits(endsAt),
      eventType,
      pressure: numberFromBits(pressure),
      startsAt: numberFromBits(startsAt),
      title: `held event ${index}`,
    };
  });
};

// project the Rust vector through actual Luxon and verify its explicit local fields
const parseTime = (epochBits, local, caseId) => {
  const epochSeconds = numberFromBits(epochBits);
  const time = DateTime.fromSeconds(epochSeconds, { zone: "UTC" });
  // invalid vectors must remain invalid Luxon values
  if (local === "invalid") {
    if (time.isValid) {
      throw new Error(`expected invalid time for ${caseId}`);
    }
    return time;
  }
  const expected = local.split(",").map(Number);
  // reject malformed valid local observations
  if (
    expected.length !== 5 ||
    expected.some((value) => !Number.isInteger(value))
  ) {
    throw new Error(`invalid local observation for ${caseId}: ${local}`);
  }
  const actual = [time.year, time.month, time.day, time.hour, time.weekday];
  // prove the Rust caller observation matches the exact Luxon instance under test
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(
      `local observation mismatch for ${caseId}: ${actual.join(",")} != ${local}`
    );
  }
  return time;
};

// evaluate every Rust-owned input through the actual held TypeScript export
const evaluate = (vectorText) => {
  const { getDemandCalendarProfile } = loadDemandCalendar();
  const output = [];
  const lines = vectorText.trim().split("\n");
  // retain input order for event-order and matrix comparison
  for (const line of lines) {
    const fields = line.split("\t");
    // require the exact vector transport before executing source logic
    if (fields.length !== 7 || fields[0] !== "V") {
      throw new Error(`invalid demand-calendar vector: ${line}`);
    }
    const [, caseId, epochBits, local, departureId, arrivalId, events] = fields;
    const profile = getDemandCalendarProfile({
      arrivalId,
      departureId,
      events: parseEvents(events, caseId),
      time: parseTime(epochBits, local, caseId),
    });
    output.push(
      [
        "O",
        caseId,
        bits(profile.schoolBreakPressure),
        bits(profile.sportsEventPressure),
        bits(profile.summerWeekendPressure),
        bits(profile.totalPressure),
      ].join("\t")
    );
  }
  return output.join("\n");
};

// emit only when the isolated checker supplies a closed vector file
if (process.argv.length === 4 && process.argv[2] === "--emit") {
  process.stdout.write(evaluate(fs.readFileSync(process.argv[3], "utf8")));
} else {
  throw new Error(
    "usage: forecast_source_demand_calendar_node_fixture.cjs --emit <vectors>"
  );
}
