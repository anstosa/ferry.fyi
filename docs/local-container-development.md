# Local container development

Use `docker-compose.dev.yml` to run a prod-like local stack with the app, detector runtime, and Postgres on a private Compose network.

The full-stack commands below are for standalone development, not incident recovery. Do not run them against an active native ticket-mail custody stack; use a reviewed recovery rollout that leaves custody intact.

## Quick start

```sh
yarn dev:up
```

This builds the app and detector images when needed, starts Postgres and the detector, applies Sequelize migrations, and waits until the app is healthy. Open the app at <http://localhost:4040>. The detector health endpoint is available at <http://localhost:8001/health> and the API is available to the app at `http://detector:8000/detect` inside the Compose network.

The Node services use a non-root, read-only image with locked dependencies and a temporary cache. They do not mount the repository or share a dependency volume. After editing source, rebuild with `yarn dev:up`; the container will not live-reload host changes. The Vite listener is published only on loopback; do not forward it through a public tunnel.

Both the Compose wrapper and the ticket-email development supervisor refuse to start Node services while `~/.config/ferry-fyi/dev-node-quarantine.json` exists. Incident recovery must complete before using either restart path. Never restart a quarantined container or reattach its dependencies.

In the current incident, the public development email ingress is offline while the existing native mail custody remains running locally. Keeping custody up preserves retained work; it does not make the public forwarding endpoint reachable.

The Compose wrapper also refuses to replace legacy Node containers after quarantine is lifted. A reviewed recovery must archive incident evidence and explicitly approve replacing the old containers. Renaming a container alone does not release it from Compose ownership, which also follows project and service labels.

## Commands

- `yarn container:build` builds the app and detector images.
- `yarn dev:up` builds as needed, starts the full stack, applies migrations, and waits for the long-running services to become healthy.
- `yarn container:up` remains an alias for `yarn dev:up`.
- `yarn container:down` stops the stack and keeps the Postgres volume.
- `yarn container:logs` follows stack logs.
- `yarn container:migrate` manually reruns Sequelize migrations against the already-running container Postgres database.
- `yarn container:reset` removes the Postgres volume, restarts dependencies, reruns migrations, and starts the app. Do not run this if you need to keep local container data.

## Environment overrides

Compose uses safe local defaults directly from `docker-compose.dev.yml`. Only settings explicitly listed for a service are interpolated from the optional root `.env`; the file itself is not mounted or passed to the containers. The browser app has no database credentials or server-side API secrets. The database and detector URLs always use the Compose network.

To customize ports, browser configuration, or server credentials, copy the example to `.env`:

```sh
cp local-container.env.example .env
yarn dev:up
```

Do not copy `.envrc` to the Compose `.env` file; it can contain shell syntax Compose does not parse. The migration container runs automatically before the app starts and can be rerun with `yarn container:migrate` after rebuilding the development image with a new migration.

Set `WSDOT_API_KEY` in `.env` when you need the stack to refresh live ferry data. The stack still boots without it, but live WSF refresh requests will be unauthorized.

## Database

The container database matches local development defaults:

```text
postgres://test:testing@localhost:5434/ferryfyi
```

Inside Compose, services use:

```text
postgres://test:testing@postgres:5432/ferryfyi
```

Postgres data is stored in the `postgres-data` Docker volume.

## QA overlays against the containerized API

With the app running on the default port, render camera line-detection QA overlays against the containerized API:

```sh
python3 scripts/render-camera-line-detection-results.py --api-url http://localhost:4040/api/cameras/line-detection
```

## Ticket-mail custody frontend

When native ticket-mail custody is already installed, do not run full-stack
Compose replacement. The ticket-mail supervisor serves rebuilt client assets
with Vite preview on loopback port 4040 instead of exposing the development
module graph through the tunnel. This avoids minute-long cold browser starts.
Preview retains the native account/mail/PDF proxy, private-document frame
headers, and the retired PDF upload rejection.

A frontend-only image can be selected with
`python3 scripts/start-ticket-email-dev.py --publish-setup --client-image <hardened-image>`.
Build browser and SSR artifacts together using the intended public configuration
before selecting that image. The existing compatibility API is validated against
the original hardened image independently; it and native custody are not replaced.
The publish command still verifies inbox routing before enabling setup copy.
