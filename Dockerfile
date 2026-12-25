# syntax=docker/dockerfile:1
# check=skip=SecretsUsedInArgOrEnv

# Public browser config names include KEY/TOKEN but values are client-visible.
FROM --platform=$BUILDPLATFORM node:24-bookworm-slim AS build

WORKDIR /app
ENV CI=true

RUN corepack enable && corepack prepare yarn@1.22.22 --activate

COPY package.json yarn.lock ./
RUN yarn install --frozen-lockfile --network-timeout 600000

COPY . .
ARG AUTH0_CLIENT_AUDIENCE
ARG AUTH0_CLIENT_ID
ARG AUTH0_CLIENT_REDIRECT
ARG AUTH0_DOMAIN
ARG AW_TAG_ID
ARG BASE_URL=https://ferry.fyi
ARG FIREBASE_API_KEY
ARG FIREBASE_APP_ID
ARG FIREBASE_PROJECT_ID
ARG FIREBASE_SENDER_ID
ARG FIREBASE_VAPID_KEY
ARG GOOGLE_ANALYTICS
ARG GTM_CONTAINER_ID
ARG RELEASE_VERSION=DEVELOPMENT
ARG LOG_LEVEL
ARG MAPBOX_ACCESS_TOKEN
ARG NODE_ENV=production
ARG REVENUECAT_ANDROID_PUBLIC_API_KEY
ARG REVENUECAT_IOS_PUBLIC_API_KEY
ARG REVENUECAT_WEB_PUBLIC_API_KEY
ARG SENTRY_DSN
ARG TICKET_EMAIL_SETUP_ENABLED=0
ARG TICKET_PDF_UPLOAD_ENABLED=0
ENV AUTH0_CLIENT_AUDIENCE=${AUTH0_CLIENT_AUDIENCE} \
    AUTH0_CLIENT_ID=${AUTH0_CLIENT_ID} \
    AUTH0_CLIENT_REDIRECT=${AUTH0_CLIENT_REDIRECT} \
    AUTH0_DOMAIN=${AUTH0_DOMAIN} \
    AW_TAG_ID=${AW_TAG_ID} \
    BASE_URL=${BASE_URL} \
    FIREBASE_API_KEY=${FIREBASE_API_KEY} \
    FIREBASE_APP_ID=${FIREBASE_APP_ID} \
    FIREBASE_PROJECT_ID=${FIREBASE_PROJECT_ID} \
    FIREBASE_SENDER_ID=${FIREBASE_SENDER_ID} \
    FIREBASE_VAPID_KEY=${FIREBASE_VAPID_KEY} \
    GOOGLE_ANALYTICS=${GOOGLE_ANALYTICS} \
    GTM_CONTAINER_ID=${GTM_CONTAINER_ID} \
    RELEASE_VERSION=${RELEASE_VERSION} \
    LOG_LEVEL=${LOG_LEVEL} \
    MAPBOX_ACCESS_TOKEN=${MAPBOX_ACCESS_TOKEN} \
    NODE_ENV=${NODE_ENV} \
    REVENUECAT_ANDROID_PUBLIC_API_KEY=${REVENUECAT_ANDROID_PUBLIC_API_KEY} \
    REVENUECAT_IOS_PUBLIC_API_KEY=${REVENUECAT_IOS_PUBLIC_API_KEY} \
    REVENUECAT_WEB_PUBLIC_API_KEY=${REVENUECAT_WEB_PUBLIC_API_KEY} \
    SENTRY_DSN=${SENTRY_DSN} \
    TICKET_EMAIL_SETUP_ENABLED=${TICKET_EMAIL_SETUP_ENABLED} \
    TICKET_PDF_UPLOAD_ENABLED=${TICKET_PDF_UPLOAD_ENABLED}
RUN yarn build

FROM --platform=$BUILDPLATFORM node:24-bookworm-slim AS production-dependencies

WORKDIR /app

RUN corepack enable && corepack prepare yarn@1.22.22 --activate

COPY package.json yarn.lock ./
RUN yarn install --frozen-lockfile --production=true --ignore-platform --network-timeout 600000 \
    && yarn cache clean

FROM node:24-bookworm-slim@sha256:57701ab7c5e907b8a28c043c4ae5dad66156fc2016bc05602f07d688cf2c0202 AS development

WORKDIR /app
ARG BASE_URL=http://localhost:4040

# install from the lock without running package lifecycle code
COPY package.json yarn.lock ./
RUN yarn install --frozen-lockfile --ignore-scripts --non-interactive --network-timeout 600000 \
    && yarn cache clean

# bake only the files needed by the local services
COPY .sequelizerc sequelize.config.json tsconfig.json postcss.config.js tailwind.config.js ./
COPY client ./client
COPY server ./server
COPY shared ./shared
COPY scripts ./scripts
# build matching artifacts for the eager compatibility router before readonly startup
RUN yarn build \
    && chmod -R a+rX /app
ENV HOME=/tmp FERRY_DEV_IMMUTABLE=1 NODE_OPTIONS="" ENV="" BASH_ENV=""
LABEL fyi.ferry.dev-node-boundary=2
USER node

# build the candidate against the same glibc family as the renderer image
FROM rust:1.97.1-bookworm AS rust-native
WORKDIR /app
ARG SOURCE_DATE_EPOCH
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends python3 tzdata \
    && rm -rf /var/lib/apt/lists/*
COPY . .
# fetch only the locked dependency graph; the audited linker itself runs offline
RUN <<'BUILD_RUST'
set -eu
toolchain="$(rustc --print sysroot)"
export PATH="$toolchain/bin:$PATH"
export CARGO_HOME=/root/.cargo
# require one utc second in the cache key
case "$SOURCE_DATE_EPOCH" in ""|*[!0-9]*) exit 1;; esac
export SOURCE_DATE_EPOCH
cargo fetch --locked --manifest-path rust/runtime/Cargo.toml
python3 -I -B - <<'PY'
import runpy
import shutil
import tempfile
from pathlib import Path

output = Path("/out")
output.mkdir()
with tempfile.TemporaryDirectory(prefix="ferry-rust-build-") as scratch:
    binary = runpy.run_path("/app/rust/runtime/launch.py")["build"](
        Path(scratch), optimized=True
    )
    shutil.copyfile(binary, output / "ferry-server")
    (output / "ferry-server").chmod(0o755)
PY
BUILD_RUST

# explicitly selected passive candidate; do not change the legacy default stage
FROM node:24-bookworm-slim AS rust-runtime
WORKDIR /app
ARG RELEASE_VERSION=UNKNOWN
ARG RDS_CA_BUNDLE_SHA256
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates python3 python3-venv \
    && rm -rf /var/lib/apt/lists/*
# install only the bounded mime classifier in the web image
COPY ticket-email-runtime/mime-requirements.txt ticket-email-runtime/classify.py ticket-email-runtime/classify /app/ticket-email-runtime/
RUN python3 -m venv /app/ticket-email-runtime/venv \
    && /app/ticket-email-runtime/venv/bin/pip install --disable-pip-version-check --no-cache-dir --only-binary=:all: --require-hashes -r /app/ticket-email-runtime/mime-requirements.txt \
    && chmod 0444 /app/ticket-email-runtime/classify.py \
    && chmod 0555 /app/ticket-email-runtime/classify
# include the public digest in the cache key so trust rotation cannot reuse stale roots
RUN --mount=type=secret,id=rds_ca_bundle,required=true \
    set -eu; \
    case "$RDS_CA_BUNDLE_SHA256" in *[!0-9a-f]*) exit 1;; esac; \
    test "${#RDS_CA_BUNDLE_SHA256}" -eq 64; \
    printf '%s  %s\n' "$RDS_CA_BUNDLE_SHA256" /run/secrets/rds_ca_bundle | sha256sum -c -; \
    install -m 0644 /run/secrets/rds_ca_bundle /etc/ssl/certs/ferry-rds-ca.pem
COPY --from=rust-native /out/ferry-server ./bin/ferry-server
COPY --from=build /app/dist/client ./dist/client
COPY --from=build /app/dist/ssr/entry-server.mjs ./dist/ssr/entry-server.mjs
COPY --from=build /app/dist/server/renderer-process.mjs ./dist/server/renderer-process.mjs
COPY --from=build /app/dist/server/renderer-process.json ./dist/server/renderer-process.json
ENV NODE_ENV=production \
    PROCESS_ROLE=web \
    RUN_SCHEDULER=false \
    PORT=4040 \
    BASE_URL=https://ferry.fyi \
    RELEASE_VERSION=${RELEASE_VERSION} \
    FERRY_RDS_CA_BUNDLE=/etc/ssl/certs/ferry-rds-ca.pem \
    FERRY_RELEASE_ROOT=/app/dist \
    FERRY_RENDERER_NODE=/usr/local/bin/node
USER node
RUN --network=none /app/bin/ferry-server --verify-disposable-forecast-compute
EXPOSE 4040
CMD ["/app/bin/ferry-server", "--serve-production"]

FROM node:24-bookworm-slim AS runtime

WORKDIR /app
ARG RELEASE_VERSION=UNKNOWN
ENV NODE_ENV=production \
    PORT=4040 \
    RELEASE_VERSION=${RELEASE_VERSION}

RUN corepack enable && corepack prepare yarn@1.22.22 --activate

COPY package.json yarn.lock ./
COPY .sequelizerc sequelize.config.json ./
COPY server/migrations ./server/migrations
COPY shared/data/wsf-core.json ./shared/data/wsf-core.json
COPY scripts/smoke-ssr-artifacts.mjs ./scripts/smoke-ssr-artifacts.mjs
COPY --from=production-dependencies /app/node_modules ./node_modules
COPY --from=build /app/dist ./dist
RUN node dist/server/artifact-smoke.js && node scripts/smoke-ssr-artifacts.mjs

EXPOSE 4040
CMD ["yarn", "start:prod"]
