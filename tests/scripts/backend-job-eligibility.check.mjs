import assert from "node:assert/strict";
import console from "node:console";
import {createHash} from "node:crypto";
import {readFileSync} from "node:fs";
import {createRequire} from "node:module";
import path from "node:path";
import process from "node:process";
import {runInNewContext} from "node:vm";

const DEFAULT_INPUT="shared/contracts/backendOperations.ts";
const V2_SHA="4f6c57bbad28dc6e64804203bfca82ab9916398cffe44890b4e644dcf2b1ec19";
const V4_SHA="4ebc43ec60beaaee11dcee82a84ac0c318d3b7568cc0e3cf4fc701021a459c84";
// pin the current operation source without changing boot selectors or job rows
const CURRENT_SHA="2f4ab2dd496c98f9a67f185c38f49c2b621eb0170c10bd753c10733b7b7dc9fd";
const CURRENT_MANIFEST="p2-f82677cc8089cd31079a62ec7cf86a2b59b6a14b7a788401376fc624b01b7c30";
const ACCOUNT_PARSER_SERVER_SHA="d6fa877916e130c4345f57866fe7d13571192e73c033ad545a0bcd2544e196fd";
const REVIEWED_NWS_PACKAGE_SHA="01692c1a4c063ecfa1d01d4d44a5ead6798516ac0e06ec8fa97e44254010c185";
const FILES={main:"server/server.ts",dev:"server/development.ts",runtime:"server/lib/serverRuntime.ts",camera:"server/lib/openaiCameraSchedule.ts"};
const PINS={
  [FILES.main]:"ff68eb336286d32ded30fd68f34d5a8a198cb9e6153bb524e61989a210ece517",
  [FILES.dev]:"896824d9af005f6004bf006030a21e914b2ba4bd6c396dd99c3fe7be1b15de0b",
  [FILES.runtime]:"ceb21bfaa08eb8c01ab474f4fd8b9c3360571c19c77f5553a8ec1ac65923ab5f",
  [FILES.camera]:"1bbec9021298392a6da86877aa63cee665088faa9f66b0eea057b9e2d1828046",
  "server/main.ts":"f55b67b17e0b97cf5117e74b37f21dbfe6754a76c8b58a3416c952316f81159e",
  "server/devServer.ts":"14cf245af80c35697c9e2bcec6d75239a73a7ec985670664e4684144c82d63af",
  "server/vite.config.ts":"d2022813c679cc441db3632b92856025ceff057967beaee8b84385ee898555d0",
  "package.json":"63726e9061154433a9a13b6a5066fe5ecfd9fa95b1d52c57dc5135b713d29a27",
};
const FROZEN_SSR_SCRIPTS='    "test:e2e:ssr": "yarn build && yarn build:e2e:ssr && playwright test --config playwright.ssr.config.ts",\n'+'    "test:e2e:accessibility": "playwright test --config playwright.ssr.config.ts --grep @accessibility",\n';
const TELEMETRY_OFF_SSR_SCRIPTS='    "test:e2e:ssr": "node scripts/run-telemetry-off.mjs -- yarn test:e2e:ssr:artifacts",\n'+'    "test:e2e:ssr:artifacts": "yarn build && yarn build:e2e:ssr && playwright test --config playwright.ssr.config.ts",\n'+'    "test:e2e:accessibility": "node scripts/run-telemetry-off.mjs -- playwright test --config playwright.ssr.config.ts --grep @accessibility",\n';
const GOOGLE_KEYS=["GOOGLE_MONITORING_PROJECT_ID","GOOGLE_WORKLOAD_IDENTITY_PROVIDER","AWS_REGION"];
const BOOT_KINDS=new Set(["startup","deferred-startup","scheduled"]);
const NON_BOOT_KINDS=new Set(["admin-request","deferred-request","nested-best-effort","nested-notification","request","request-notification"]);
const SEED_SOURCES=["server/server.ts:startServer:initializeWsfSeed","server/development.ts:startDevelopmentServer:initializeWsfSeed"];
const DEFERRED_CADENCE="60,000 ms after production-entrypoint startup; timer unref'd";
const STARTUP_IDS=[
  "invoke.startup.initialize-wsf-seed","invoke.startup.wsf-notifying-refresh","invoke.startup.wsf-refresh-fallback",
  "invoke.deferred.fare-catalog-active","invoke.deferred.fare-catalog-fallback","invoke.deferred.demand-events",
  "invoke.deferred.camera-line-detection","invoke.deferred.automatic-leaderboard-cleanup",
];

// keep the twenty-one recurring registrations independent of candidate selectors
const SCHEDULES=[
  ["daily fare catalog warmup","invoke.schedule.scheduleTodayFareCatalogWarmup.daily-fare-catalog-warmup","always","job.fare-catalog-refresh",231,'{ hour: 0, minute: 5, second: 0, tz: "America/Los_Angeles" }',"America/Los_Angeles"],
  ["expired ad exposure cleanup","invoke.schedule.scheduleAdExposureCleanup.expired-ad-exposure-cleanup","always","job.ad-exposure-cleanup",240,"{ minute: 45, second: 0 }","server local time"],
  ["supporter reconciliation recovery","invoke.schedule.scheduleSupporterMaintenance.supporter-reconciliation-recovery","always","job.supporter-entitlement-reconcile",259,"{ second: 20 }","server local time"],
  ["supporter action window cleanup","invoke.schedule.scheduleSupporterMaintenance.supporter-action-window-cleanup","always","job.supporter-provider-action-window-cleanup",265,"{ minute: 35, second: 30 }","server local time"],
  ["automatic leaderboard cleanup","invoke.schedule.scheduleAutomaticLeaderboardCleanup.automatic-leaderboard-cleanup","always","job.automatic-leaderboard-cleanup",297,"{ hour: 3, minute: 30, second: 0 }","server local time"],
  ["daily WSF schedule refresh","invoke.schedule.startWsfCacheRefreshJobs.daily-wsf-schedule-refresh","scheduler-fallback","job.schedule-refresh",315,"{ hour: 4, minute: 5, second: 0 }","server local time"],
  ["long WSF refresh","invoke.schedule.startWsfCacheRefreshJobs.long-wsf-refresh","scheduler-fallback","job.wsf-long-refresh",322,"{ minute: [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55], second: 0 }","server local time"],
  ["short WSF cache refresh","invoke.schedule.startWsfCacheRefreshJobs.short-wsf-cache-refresh","scheduler-fallback","job.wsf-short-refresh",329,"{ second: 0 }","server local time"],
  ["daily in-memory cache purge","invoke.schedule.startWsfCacheRefreshJobs.daily-in-memory-cache-purge","scheduler-fallback","job.clear-wsf-memory-cache",336,"{ hour: 4, minute: 0, second: 0 }","server local time"],
  ["daily WSF route-vessel inference","invoke.schedule.startScheduler.daily-wsf-route-vessel-inference","scheduler-active","job.wsf-daily-refresh",367,"{ hour: 4, minute: 10, second: 0 }","server local time"],
  ["hourly fare catalog cache refresh","invoke.schedule.startScheduler.hourly-fare-catalog-cache-refresh","scheduler-active","job.fare-catalog-refresh",374,"{ minute: 15, second: 0 }","server local time"],
  ["daily WSF schedule refresh","invoke.schedule.startScheduler.daily-wsf-schedule-refresh","scheduler-active","job.schedule-refresh",381,"{ hour: 4, minute: 5, second: 0 }","server local time"],
  ["long WSF refresh","invoke.schedule.startScheduler.long-wsf-refresh","scheduler-active","job.wsf-long-refresh",388,"{ minute: [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55], second: 0 }","server local time"],
  ["short WSF refresh","invoke.schedule.startScheduler.short-wsf-refresh","scheduler-active","job.wsf-short-notifying-refresh",395,"{ second: 0 }","server local time"],
  ["camera line detection refresh","invoke.schedule.startScheduler.camera-line-detection-refresh","scheduler-active","job.camera-line-detection-refresh",402,"{ second: 30 }","server local time"],
  ["OpenAI camera pipeline","invoke.schedule.startScheduler.openai-camera-pipeline","scheduler-active","job.openai-camera-line-detection-refresh",409,"{ minute: OPENAI_CAMERA_SCHEDULE_MINUTES, second: 0 }","server local time"],
  ["daily in-memory cache purge","invoke.schedule.startScheduler.daily-in-memory-cache-purge","scheduler-active","job.clear-wsf-memory-cache",416,"{ hour: 4, minute: 0, second: 0 }","server local time"],
  ["daily demand event refresh","invoke.schedule.startScheduler.daily-demand-event-refresh","scheduler-active","job.demand-events-refresh",423,"{ hour: 4, minute: 20, second: 0 }","server local time"],
  ["capacity observation retention","invoke.schedule.scheduleBoatMaintenance.capacity-observation-retention","always","job.capacity-observation-retention",438,'{ hour: 4, minute: 35, second: 0, tz: "America/Los_Angeles" }',"America/Los_Angeles"],
  ["Google Routes usage export","invoke.schedule.scheduleBoatMaintenance.google-routes-usage-export","always","job.google-routes-usage-export",452,"{ minute: [0, 5, 10, 15, 20, 25, 30, 35, 40, 45, 50, 55], second: 15 }","server local time"],
  ["Google Routes billing month reset","invoke.schedule.scheduleBoatMaintenance.google-routes-billing-month-reset","always","job.google-routes-usage-export",458,'{ hour: 0, minute: 0, second: 0, tz: "America/Los_Angeles" }',"America/Los_Angeles"],
].map(([label,id,mode,operationId,line,cadence,timezone])=>({label,id,mode,operationId,line,cadence,timezone,source:`server/server.ts:${id.split(".")[2]}:scheduleJob@${line}`}));

const require=createRequire(path.resolve("package.json"));
const ts=require("typescript");

// hash bytes without interpreting them
function sha(bytes){return createHash("sha256").update(bytes).digest("hex");}

// read a source only after its reviewed hash is known
function pinned(file){
  const bytes=readFileSync(file);
  const source=bytes.toString("utf8");
  // the exact account parser import and mount leave startup and schedules unchanged
  if(file===FILES.main&&sha(bytes)===ACCOUNT_PARSER_SERVER_SHA)return source;
  // recognize the exact live manifest alongside the isolated frozen package
  if(file==="package.json"&&sha(bytes)===REVIEWED_NWS_PACKAGE_SHA)return source;
  // remove only the reviewed package changes
  if(file==="package.json"&&sha(bytes)!==PINS[file]){
    const suffix=" && NODE_ENV=production vite build --config server/vite.renderer.config.ts";
    assert.equal(source.split(suffix).length,2,file);
    assert.equal(source.split(TELEMETRY_OFF_SSR_SCRIPTS).length,2,file);
    const pushDependency='    "@capacitor/push-notifications": "8.1.4",\n';
    const manifest=JSON.parse(source);
    // require the approved push addition in runtime dependencies
    if(source.includes(pushDependency)) assert.equal(manifest.dependencies?.["@capacitor/push-notifications"],"8.1.4");
    const withoutRenderer=source.replace(suffix,"").replace(pushDependency,"");
    const projected=withoutRenderer.replace(TELEMETRY_OFF_SSR_SCRIPTS,FROZEN_SSR_SCRIPTS);
    assert.equal(sha(projected),PINS[file],file);
    const active=manifest.scripts;
    const original=JSON.parse(projected).scripts;
    assert.deepEqual(active,{
      ...original,
      "build:server":original["build:server"]+suffix,
      "test:e2e:ssr":"node scripts/run-telemetry-off.mjs -- yarn test:e2e:ssr:artifacts",
      "test:e2e:ssr:artifacts":original["test:e2e:ssr"],
      "test:e2e:accessibility":"node scripts/run-telemetry-off.mjs -- "+original["test:e2e:accessibility"],
    });
    return projected;
  }
  assert.equal(sha(bytes),PINS[file],file);
  return source;
}

// select exactly one declaration without importing its module
function select(file,name){
  const source=pinned(file);
  const ast=ts.createSourceFile(file,source,ts.ScriptTarget.Latest,true);
  const matches=ast.statements.filter(statement=>
    ts.isFunctionDeclaration(statement)&&statement.name?.text===name ||
    ts.isVariableStatement(statement)&&statement.declarationList.declarations.length===1&&statement.declarationList.declarations[0].name.getText(ast)===name
  );
  assert.equal(matches.length,1,name);
  return matches[0].getText(ast).replace(/^export /u,"");
}

// replace one reviewed source fragment
function replaceOne(source,before,after){
  assert.equal(source.split(before).length,2,before);
  return source.replace(before,after);
}

// decode static primary data without executing the candidate module
function literal(node){
  // unwrap type-only syntax
  if(ts.isAsExpression(node)||ts.isSatisfiesExpression(node)||ts.isParenthesizedExpression(node))return literal(node.expression);
  // retain primitives exactly
  if(ts.isStringLiteral(node)||ts.isNoSubstitutionTemplateLiteral(node)||ts.isNumericLiteral(node))return node.text;
  if(node.kind===ts.SyntaxKind.TrueKeyword)return true;
  if(node.kind===ts.SyntaxKind.FalseKeyword)return false;
  if(node.kind===ts.SyntaxKind.NullKeyword)return null;
  if(ts.isArrayLiteralExpression(node))return node.elements.map(literal);
  assert.ok(ts.isObjectLiteralExpression(node),`unsupported static syntax: ${ts.SyntaxKind[node.kind]}`);
  const entries=[];
  // reject executable, computed and duplicate fields
  for(const property of node.properties){
    assert.ok(ts.isPropertyAssignment(property));
    assert.ok(ts.isIdentifier(property.name)||ts.isStringLiteral(property.name));
    const key=property.name.text;
    assert.notEqual(key,"__proto__");
    assert.ok(!entries.some(([existing])=>existing===key),`duplicate field ${key}`);
    entries.push([key,literal(property.initializer)]);
  }
  return Object.fromEntries(entries);
}

// read one exported static initializer
function readStatic(ast,name){
  const matches=ast.statements.filter(ts.isVariableStatement).flatMap(statement=>[...statement.declarationList.declarations])
    .filter(declaration=>ts.isIdentifier(declaration.name)&&declaration.name.text===name);
  assert.equal(matches.length,1,name);
  assert.ok(matches[0].initializer,name);
  return literal(matches[0].initializer);
}

// parse only the canonical rows and closed selector tables
function parseContract(source){
  const ast=ts.createSourceFile("backendOperations.ts",source,ts.ScriptTarget.Latest,true);
  assert.deepEqual(ast.parseDiagnostics,[]);
  return {
    format:readStatic(ast,"BACKEND_OPERATIONS_FORMAT_VERSION"),
    manifest:readStatic(ast,"BACKEND_OPERATIONS_MANIFEST_VERSION"),
    rows:readStatic(ast,"backendJobInvocations"),
    selectors:readStatic(ast,"backendBootJobSelectors"),
  };
}

const runtimeNames=["DISABLED_ENV_PATTERN","ENABLED_ENV_PATTERN","readEnvFlag","shouldRunScheduler"];
const timerNames=["STARTUP_MAINTENANCE_DELAY_MS","scheduleJob","scheduleTodayFareCatalogWarmup","scheduleAdExposureCleanup","scheduleSupporterMaintenance","scheduleAutomaticLeaderboardCleanup","startWsfCacheRefreshJobs","startScheduler","scheduleBoatMaintenance","startServer"];
const selected=[
  ...runtimeNames.map(name=>select(FILES.runtime,name)),
  ...["SLOT_MINUTES","OPENAI_CAMERA_SCHEDULE_MINUTES"].map(name=>select(FILES.camera,name)),
  ...timerNames.map(name=>select(FILES.main,name)),
  replaceOne(select(FILES.main,"deferStartupMaintenance"),"function deferStartupMaintenance","function savedDeferStartupMaintenance"),
  replaceOne(select(FILES.dev,"startDevelopmentServer"),'await import("vite")',"await viteFixture()"),
  "function deferStartupMaintenance(name, task) {return tagDeferred(name, () => savedDeferStartupMaintenance(name, task));}",
].join("\n");
const transpiled=ts.transpileModule(selected,{reportDiagnostics:true,compilerOptions:{target:ts.ScriptTarget.ESNext,module:ts.ModuleKind.ESNext}});
assert.deepEqual(transpiled.diagnostics,[]);
assert.doesNotMatch(transpiled.outputText,/^\s*(?:import|export)\s/mu);

// project the reviewed cadence expression to its runtime object
function cadence(row){
  return JSON.parse(JSON.stringify(runInNewContext(`(${row.cadence})`,{OPENAI_CAMERA_SCHEDULE_MINUTES:[0,5,10,15,20,25,30,35,40,45,50,55]},
    {timeout:250,codeGeneration:{strings:false,wasm:false}})));
}

const byLabel=new Map();
// index independent registration identities by their source label
for(const row of SCHEDULES)byLabel.set(row.label,[...(byLabel.get(row.label)??[]),row]);
const deferredByLabel={
  "fare catalog cache":["invoke.deferred.fare-catalog-active","invoke.deferred.fare-catalog-fallback"],
  "demand events":["invoke.deferred.demand-events"],
  "camera line detection":["invoke.deferred.camera-line-detection"],
  "automatic leaderboard cleanup":["invoke.deferred.automatic-leaderboard-cleanup"],
};

// inertly execute one real boot declaration profile
async function observe(entrypoint,active,mask,{exact}={}){
  const env=exact??{NODE_ENV:entrypoint,RUN_SCHEDULER:active?"1":"0",...Object.fromEntries(GOOGLE_KEYS.filter((_key,index)=>mask&(1<<index)).map(key=>[key,"fixture"]))};
  const mode=active?"scheduler-active":"scheduler-fallback";
  const recurring=[],deferred=[],immediate=[],order=[],tracked=new Set(),pending=new Set(),labels=new Map();
  let deferredLabel=null;
  const db=Promise.withResolvers();
  const arrived=Promise.withResolvers();
  const listener={inert:true};
  // forbid every delegate outside boot registration
  function forbidden(){throw Error("external delegate unexpectedly invoked");}
  const context={
    entrypoint,path,clientDirectory:"/inert-client",__dirname:"/inert-server",
    process:Object.freeze({env:Object.freeze(env),exit:forbidden,kill:forbidden}),
    db:Object.freeze({query:forbidden,close:forbidden}),
    dbInit:{then(resolve,reject){order.push("db-wait");arrived.resolve();return db.promise.then(resolve,reject);}},
    serverBackgroundRegistry:{trackJob(job){assert.ok(pending.delete(job));tracked.add(job);return job;},trackTimer(timer){assert.ok(timer.unrefWitness);return timer;}},
    // verify notification ownership follows the notifying scheduler only
    configureCompatibilityNotificationRunner(owner){assert.equal(owner,context.serverBackgroundRegistry);order.push("notification-runner");},
    safeScheduledTask(label,callback){assert.equal(typeof callback,"function");const token=forbidden;labels.set(token,label);return token;},
    createScheduledJob(spec,token){
      const label=labels.get(token);
      assert.ok(label);
      const candidates=byLabel.get(label).filter(row=>row.mode==="always"||row.mode===mode);
      assert.equal(candidates.length,1,label);
      const row=candidates[0];
      assert.deepEqual(JSON.parse(JSON.stringify(spec)),cadence(row),row.id);
      recurring.push(row.id);
      const job={};pending.add(job);return job;
    },
    tagDeferred(name,make){assert.equal(deferredLabel,null);deferredLabel=name;try{return make();}finally{deferredLabel=null;}},
    setTimeout(callback,delay){
      assert.equal(typeof callback,"function");assert.equal(delay,60_000);
      const ids=deferredByLabel[deferredLabel].filter(id=>id.includes("-active")?active:id.includes("-fallback")?!active:true);
      assert.equal(ids.length,1,deferredLabel);deferred.push(ids[0]);return {unref(){this.unrefWitness=true;}};
    },
    initializeWsfSeed(){order.push("seed");immediate.push("invoke.startup.initialize-wsf-seed");},
    beginOperationInBackground(name){order.push("owner-start");assert.ok(name==="wsf-notifying-refresh"||name==="wsf-refresh");immediate.push(name==="wsf-notifying-refresh"?"invoke.startup.wsf-notifying-refresh":"invoke.startup.wsf-refresh-fallback");},
    runOperationInBackground:forbidden,runAutomaticLeaderboardCleanup:forbidden,processPendingSupporterWork:forbidden,cleanupProviderActionWindows:forbidden,
    loadProductionSsrArtifacts:async()=>({}),createSsrRuntime:async()=>forbidden,readFile:async()=>"",
    viteFixture:async()=>({createServer:async()=>({middlewares:forbidden})}),getOpenaiCameraDiagnosticsService:async()=>({initialize:async()=>undefined}),
    createReadinessController:()=>({markInitialized(){order.push("ready");}}),reportRuntimeLifecycleTelemetry:()=>{},logger:{info:()=>{},error:forbidden},console:{info:forbidden,error:forbidden},
    Router:()=>({use:()=>{}}),createStaticPolicyRouter:()=>forbidden,createCameraDetectionDebuggerPageRouter:()=>forbidden,createStaticRouter:()=>forbidden,
    createApp:()=>({listen(){order.push("inert-listen");return listener;}}),createServerLifecycle(args){assert.equal(args.server,listener);return args;},attachProcessSignalHandlers(){order.push("inert-signals");},
  };
  const started=runInNewContext('"use strict";\n'+transpiled.outputText+'\nentrypoint === "production" ? startServer() : startDevelopmentServer()',context,{timeout:1000,codeGeneration:{strings:false,wasm:false}});
  await Promise.race([arrived.promise,started.then(()=>{throw Error("boot never awaited readiness");})]);
  assert.deepEqual([recurring.length,deferred.length,immediate.length],[0,0,0]);
  db.resolve();
  await started;
  assert.equal(pending.size,0);assert.equal(tracked.size,recurring.length);
  assert.deepEqual(order,["db-wait","seed","ready","inert-listen","inert-signals",...(active?["notification-runner"]:[]),"owner-start"]);
  const observed=[...recurring,...deferred,...immediate];
  assert.equal(new Set(observed).size,observed.length);
  return {entrypoint,active,mask,recurring,deferred,immediate,observed:[...observed].sort()};
}

// exhaust the entrypoint, scheduler and raw key-presence product
async function observeMatrix(){
  const profiles=[];
  // keep the profile order deterministic
  for(const entrypoint of ["production","development"]){
    // cover both scheduler ownership modes
    for(const active of [false,true]){
      // cover every google key subset
      for(let mask=0;mask<8;mask++)profiles.push(await observe(entrypoint,active,mask));
    }
  }
  const zero=await observe("production",true,7,{exact:{RUN_SCHEDULER:"unexpected",...Object.fromEntries(GOOGLE_KEYS.map(key=>[key,"0"]))}});
  const empty=await observe("production",false,5,{exact:{RUN_SCHEDULER:"oFf",...Object.fromEntries(GOOGLE_KEYS.map((key,index)=>[key,index===1?"":"0"]))}});
  assert.deepEqual(zero.observed,profiles.find(row=>row.entrypoint==="production"&&row.active&&row.mask===7).observed);
  assert.deepEqual(empty.observed,profiles.find(row=>row.entrypoint==="production"&&!row.active&&row.mask===5).observed);
  const mismatchedProd=await observe("production",true,7,{exact:{NODE_ENV:"development",RUN_SCHEDULER:"true",...Object.fromEntries(GOOGLE_KEYS.map(key=>[key,"fixture"]))}});
  const mismatchedDev=await observe("development",false,7,{exact:{NODE_ENV:"production",RUN_SCHEDULER:"false",...Object.fromEntries(GOOGLE_KEYS.map(key=>[key,"fixture"]))}});
  assert.deepEqual(mismatchedProd.observed,profiles.find(row=>row.entrypoint==="production"&&row.active&&row.mask===7).observed);
  assert.deepEqual(mismatchedDev.observed,profiles.find(row=>row.entrypoint==="development"&&!row.active&&row.mask===7).observed);
  return profiles;
}

// resolve one candidate row without consulting its selector tables
function applies(row,profile){
  const mode=row.mode==="always"||row.mode===(profile.active?"scheduler-active":"scheduler-fallback");
  const entrypoint=row.entrypointSelector==="all-web-entrypoints"||row.entrypointSelector==="production-entrypoint"&&profile.entrypoint==="production";
  const configuration=row.configurationSelector==="none"||row.configurationSelector==="google-monitoring-all-three-truthy"&&profile.mask===7;
  return mode&&entrypoint&&configuration;
}

// assert the candidate primary rows match real inert boot behavior
function validateContract(contract,profiles){
  assert.equal(contract.format,"ferry-fyi-backend-operations-v5");
  assert.equal(contract.manifest,CURRENT_MANIFEST);
  assert.deepEqual(contract.selectors,{configuration:{none:[],"google-monitoring-all-three-truthy":GOOGLE_KEYS},entrypoint:{"all-web-entrypoints":["production","development"],"production-entrypoint":["production"]}});
  assert.equal(contract.rows.length,60);
  const boot=contract.rows.filter(row=>BOOT_KINDS.has(row.kind));
  const excluded=contract.rows.filter(row=>!BOOT_KINDS.has(row.kind));
  assert.equal(boot.length,29);assert.equal(excluded.length,31);
  assert.deepEqual([...new Set(boot.map(row=>row.id))].sort(),[...STARTUP_IDS,...SCHEDULES.map(row=>row.id)].sort());
  assert.ok(excluded.every(row=>NON_BOOT_KINDS.has(row.kind)&&!("entrypointSelector" in row)&&!("configurationSelector" in row)&&!("startupSources" in row)));
  assert.ok(boot.every(row=>["all-web-entrypoints","production-entrypoint"].includes(row.entrypointSelector)&&["none","google-monitoring-all-three-truthy"].includes(row.configurationSelector)));
  assert.equal(boot.filter(row=>row.entrypointSelector==="production-entrypoint").length,8);
  assert.equal(boot.filter(row=>row.entrypointSelector==="all-web-entrypoints").length,21);
  assert.equal(boot.filter(row=>row.configurationSelector==="google-monitoring-all-three-truthy").length,2);
  const seed=boot.find(row=>row.id==="invoke.startup.initialize-wsf-seed");
  assert.deepEqual(seed.startupSources,SEED_SOURCES);
  assert.match(select(FILES.main,"startServer"),/initializeWsfSeed\(\);/u);
  assert.match(select(FILES.dev,"startDevelopmentServer"),/initializeWsfSeed\(\);/u);
  assert.equal(boot.find(row=>row.id==="invoke.deferred.automatic-leaderboard-cleanup").cadence,DEFERRED_CADENCE);
  // the pinned parser-only delta adds three lines before every scheduler declaration
  const scheduleLineOffset=sha(pinned(FILES.main))===ACCOUNT_PARSER_SERVER_SHA?3:0;
  // keep every recurring primary row byte-for-byte semantic
  for(const expected of SCHEDULES){
    const actual=boot.find(row=>row.id===expected.id);
    assert.deepEqual({cadence:actual.cadence,environment:actual.environment,id:actual.id,kind:actual.kind,mode:actual.mode,operationId:actual.operationId,source:actual.source,timezone:actual.timezone},
      {cadence:expected.cadence,environment:"all",id:expected.id,kind:"scheduled",mode:expected.mode,operationId:expected.operationId,source:expected.source.replace(`@${expected.line}`,`@${expected.line+scheduleLineOffset}`),timezone:expected.timezone});
  }
  // compare exact ids rather than counts for all thirty-two profiles
  for(const profile of profiles){
    const expected=boot.filter(row=>applies(row,profile)).map(row=>row.id).sort();
    assert.deepEqual(expected,profile.observed,`${profile.entrypoint}/${profile.active}/${profile.mask}`);
  }
  return {bootRows:boot.length,excludedRows:excluded.length,productionOnlyRows:8,allEntrypointRows:21,googleGuardRows:2,schedules:SCHEDULES.length,profiles:profiles.length};
}

// capture a deterministic rejection label
function rejection(callback){
  try{callback();}catch(error){return String(error.message).split("\n",1)[0];}
  throw Error("expected rejection");
}

// clone static contract data for hostile controls
function clone(value){return JSON.parse(JSON.stringify(value));}

// consume a detached candidate without assuming blocking pipe reads
async function readStdin(){
  process.stdin.setEncoding("utf8");
  let source="";
  // join the bounded canonical source stream
  for await(const chunk of process.stdin)source+=chunk;
  return source;
}

assert.equal(process.version,"v24.16.0");
assert.equal(ts.version,"6.0.3");
// strengthen local evidence when node permission mode is enabled
if(process.permission)assert.equal(process.permission.has("fs.write",path.resolve(DEFAULT_INPUT)),false);
const scripts=JSON.parse(pinned("package.json")).scripts;
assert.match(scripts["build:server"],/--config server\/vite\.config\.ts/u);
assert.equal(scripts["start:prod"],"cd dist/server && node server.js");
assert.match(pinned("server/vite.config.ts"),/server: path.resolve\(configDir, "main\.ts"\)/u);
assert.match(pinned("server/main.ts"),/startServer\(\)\.catch/u);
assert.match(scripts["start:server"],/devServer\.ts/u);
assert.match(pinned("server/devServer.ts"),/script: "development\.ts"/u);
assert.equal(SCHEDULES.length,21);
const profiles=await observeMatrix();
const args=new Set(process.argv.slice(2));
assert.ok([...args].every(arg=>arg==="--stdin"||arg==="--expect-red"));

// exercise the exact historical v2 red input explicitly
if(args.has("--expect-red")){
  const source=readFileSync(DEFAULT_INPUT,"utf8");
  assert.equal(sha(source),V2_SHA);
  const red=rejection(()=>validateContract(parseContract(source),profiles));
  console.log(JSON.stringify({schema:"ferry-p2-operations-v5-canonical-test-v1",mode:"expected-v2-red",input_sha256:V2_SHA,rejection:red,profiles:32,no_effects:true}));
}else{
  const source=args.has("--stdin")?await readStdin():readFileSync(DEFAULT_INPUT,"utf8");
  assert.equal(sha(source),CURRENT_SHA);
  const contract=parseContract(source);
  const result=validateContract(contract,profiles);
  const swapped=clone(contract);
  const fare=swapped.rows.find(row=>row.id==="invoke.schedule.scheduleTodayFareCatalogWarmup.daily-fare-catalog-warmup");
  const ads=swapped.rows.find(row=>row.id==="invoke.schedule.scheduleAdExposureCleanup.expired-ad-exposure-cleanup");
  [fare.entrypointSelector,ads.entrypointSelector]=[ads.entrypointSelector,fare.entrypointSelector];
  const equalCountWrongIds=rejection(()=>validateContract(swapped,profiles));
  const unguarded=clone(contract);
  unguarded.rows.filter(row=>row.operationId==="job.google-routes-usage-export"&&row.kind==="scheduled").forEach(row=>{row.configurationSelector="none";});
  const missingGoogleGuard=rejection(()=>validateContract(unguarded,profiles));
  const missingField=clone(contract);
  delete missingField.rows.find(row=>BOOT_KINDS.has(row.kind)).configurationSelector;
  const missingSelectorField=rejection(()=>validateContract(missingField,profiles));
  const frozen=readFileSync(DEFAULT_INPUT,"utf8");
  const frozenSha=sha(frozen);
  assert.ok(args.has("--stdin")?[V4_SHA,CURRENT_SHA].includes(frozenSha):frozenSha===CURRENT_SHA);
  const frozenV4Rejection=args.has("--stdin")&&frozenSha===V4_SHA
    ? rejection(()=>validateContract(parseContract(frozen),profiles))
    : null;
  console.log(JSON.stringify({schema:"ferry-p2-operations-v5-canonical-test-v1",mode:args.has("--stdin")?"detached-transition-or-current":"canonical",input_sha256:CURRENT_SHA,frozen_sha256:frozenSha,frozen_v4_rejection:frozenV4Rejection,...result,selector_excluded_rows:31,google_keys:GOOGLE_KEYS,seed_sources:SEED_SOURCES,deferred_cadence:DEFERRED_CADENCE,mutations:{equal_count_wrong_ids:equalCountWrongIds,missing_google_guard:missingGoogleGuard,missing_selector_field:missingSelectorField},node_env_controls:2,raw_presence_controls:2,source_pins:PINS,execution_model:"selected declarations in an inert vm",no_effects:true}));
}
