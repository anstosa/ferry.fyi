# Ferry FYI agent guide

TypeScript web/Capacitor Android app for Washington State Ferries (WSF) schedules, route status, vehicle-capacity forecasts, bulletins, traffic cameras, tickets, account alerts, and native conveniences. Web: AWS ECS Fargate and PostgreSQL on Amazon RDS.

## Layout and contracts

- `client/`: React/Vite, SCSS/Tailwind, PWA service worker, browser/native integration, and views. Keep `client/lib/api.ts`, server routes, and `shared/contracts/*` in sync; type frontend/API boundaries through `shared/contracts` where possible.
- `server/`: Express, Sequelize models/migrations, WSF refreshes, weather/tide ingestion, Auth0/Firebase, and notifications. `server/server.ts` mounts API controllers at `/api` and static client rendering at `/`, and starts WSF, weather, tide, and schedule refresh jobs after `dbInit`.
- `shared/`: cross-runtime contracts, canonical ferry data, and pure utilities. Update route, terminal, vessel, and camera facts in `shared/data` instead of duplicating them. Prefer pure `shared/lib` helpers for testable time/ferry logic.
- `tests/`: Vitest split by `client`, `server`, and `shared`. `android/`: Capacitor/Gradle. `docs/`: durable notes including weather forecasting. `scripts/`: dev, DB, and runtime helpers.
- Auth0 redirects: `client/entry-client.tsx`, `client/clientRuntime.tsx`, and `client/App.tsx`; native login also uses Capacitor `App` and `Browser`.

## Local setup and commands

1. Use Node 24 (honor the minimum in `package.json`) and Yarn classic. Install with `yarn`.
2. Copy `.envrc.sample` to `.envrc` and fill required local credentials; `scripts/start-dev.js` loads it automatically on Unix-like systems.
3. Run `yarn db:start` (Docker PostgreSQL at `postgres://test:testing@localhost:5432/ferryfyi`), then `yarn db:migrate` (Sequelize).
4. Run `yarn start` or `yarn start:dev`; open `http://localhost:4040`.

- Dev: `yarn start` runs both sides via `scripts/start-dev.js`; `yarn start:client` serves only Vite on all interfaces; `yarn start:server` runs only Express via `scripts/register-esbuild.js`.
- Production builds: `yarn build` (both), `yarn build:client` or `yarn build:server` (one side).
- Checks: `yarn test` (once), `yarn test:watch`, `yarn test:coverage`, `yarn type-check` (client/server), `yarn lint` (SCSS/TypeScript), `yarn lint:fix` (CSS/JS).
- DB: `yarn db:stop` stops Docker PostgreSQL; `yarn db:reset` resets local data via `scripts/resetdb.sh`.

Environment:
- Server/DB: `BASE_URL`, `PORT`, `DATABASE_URL`, `PGSSLMODE`; live WSF refreshes require `WSDOT_API_KEY`.
- Auth0 login/API: `AUTH0_DOMAIN`, `AUTH0_CLIENT_ID`, `AUTH0_CLIENT_AUDIENCE`, `AUTH0_CLIENT_REDIRECT`, `AUTH0_SERVER_ID`, `AUTH0_SERVER_SECRET`, `AUTH0_SERVER_AUDIENCE`.
- Push: `FCM_PUBLIC_KEY`, `GCM_SENDER_ID`, Firebase credentials. Maps/analytics/errors: `MAPBOX_ACCESS_TOKEN`, `GOOGLE_ANALYTICS`, `GTM_CONTAINER_ID`, `SENTRY_DSN`.
- Never commit filled `.envrc`, keystores, signing passwords, or production secrets.

## Android and releases

- `capacitor.config.ts` sets package id `fyi.ferry`; `android/variables.gradle` sets the target SDK; use `android/gradlew`. Capacitor 8 uses official `@capacitor/barcode-scanner` for native ticket scanning.
- Regenerate Capacitor files with `npx cap sync android`; run it after JS/native plugin dependency changes and include generated Android updates in the authorized commit. Exclude `android/local.properties`, Gradle caches, `android/app/build/`, `android/build/`, and packaged web assets unless intentionally generated and tracked.
- Device testing: `yarn start:android` for web build/sync, or `yarn android` (runs `npx cap run android`) after SDK/JDK setup.
- Before `Publish apps` or any Android/iOS release action, confirm the exact version name and target platform with the user. Ask if missing or ambiguous; never infer, increment, or change it. Dispatch only the confirmed version; report it and the source commit/ref at launch, then report the workflow result.
- Local edits and checks are allowed. Commit or push only when explicitly asked.

## Production deployment and camera config sync

Every authorized production deploy includes automatic promotion of the saved development camera configs. Do this without a separate camera-sync request or confirmation, before selecting the release SHA, building images, or pushing `production` (which starts deployment automatically).

1. Use the development checkout serving `https://dev.ferry.fyi` as the source of truth for `shared/data/camera-detection-areas.json` (polygons, exclusions, review flags, detection enablement) and `shared/data/cameras.json` (display, ordering, capacity, camera-position overrides). Include saved, uncommitted editor changes; browser-only unsaved drafts are not deployable config. When using a separate release checkout, copy these two files there and inspect the diff while preserving unrelated work. Stop on unavailable source files or conflicting camera edits instead of silently deploying stale settings.
2. Regenerate and verify the derived artifacts with the supported commands:

   ```sh
   node rust/tools/generate-camera-detection-config.mjs --write
   node scripts/generate-wsf-seed-catalog.mjs --write
   node rust/tools/generate-camera-detection-config.mjs --check
   node scripts/generate-wsf-seed-catalog.mjs --check
   ```

   Include resulting changes to `rust/src/contract/generated_camera_detection_config.rs` and `rust/runtime/data/wsf-seed-catalog.json` in the same release; never edit them by hand. Run focused camera tests and the normal deployment checks before pushing or dispatching `.github/workflows/deploy-aws.yml`.
3. Verify that the exact release commit contains the synced configs and generated artifacts. Rust embeds camera config at build time; a restart or file copy after building cannot update an existing image. The workflow builds its checked-out release commit and does not fetch configs from dev. Existing commit/push authorization rules still apply; this instruction alone authorizes neither a deployment nor Git writes.
4. After deployment, verify the serving release SHA, affected camera metadata through `/api/terminals` (`body[terminalId].cameras[]`, matched by camera id against the saved overrides), and `/api/cameras/line-detection` under existing operational gates. Report the release SHA, synced config hashes, and verification result. Failed sync, generation, or verification blocks a successful deployment report.

Promote only the canonical camera configs and derived artifacts. Keep development database/cache contents, benchmark labels, captured frames, diagnostic history, trial archives, credentials, and provider enablement settings out of the sync; production retains its own runtime state and paid-inference controls.

## Development and verification

- Reuse patterns, aliases, scripts, models, and contracts before adding abstractions or dependencies. Do not reformat unrelated files or remove existing dirty work outside scope.
- Update `client/static/llms.txt` when public pages, user-facing features, or AI-useful API endpoints change. Describe Ferry FYI directly, link only to Ferry FYI pages, and document auth, freshness, and safety constraints for listed APIs.
- Keep owner admin operations, notification send paths, public content/SEO controls, `docs/admin-operations.md`, `docs/leaderboards.md`, and `client/static/llms.txt` aligned. Route new privileged jobs through the owner admin boundary and new sends through the final shared policy boundary.
- DB changes need a Sequelize migration and corresponding model/test coverage. Scheduled ingestion or forecast changes need focused `tests/server` or `tests/shared` cases before claiming safe behavior.
- After making changes, rebuild and restart the local development release before handoff: rebuild browser and SSR artifacts together and the server binary if server code changed. Verify via `https://dev.ferry.fyi`; source or fixture tests alone do not update the tunnel.

| Change | Validation |
| --- | --- |
| Client UI/browser | Render visible UI when practical; otherwise use the narrowest relevant client tests, type-check, and lint. Run `yarn type-check:client`, `yarn lint:js:client`, and targeted Vitest tests where coverage applies. |
| Server/API/model | `yarn type-check:server`, `yarn lint:js:server`, targeted `tests/server` cases. |
| Shared utilities/contracts | `yarn type-check`, relevant `tests/shared` or client/server contract tests. |
| Android/native | `npx cap sync android`, `yarn type-check:client`, and when practical, `cd android && ./gradlew --no-daemon assembleDebug`. |
| Broad dependency/framework | `yarn type-check`, `yarn lint`, `yarn test`, and production build checks as time allows. |
