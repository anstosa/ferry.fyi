# syntax=docker/dockerfile:1

ARG NODE_IMAGE=node:24-bookworm-slim

FROM ${NODE_IMAGE} AS dependencies

WORKDIR /app
ENV CI=true \
    NODE_ENV=production

RUN corepack enable && corepack prepare yarn@1.22.22 --activate

COPY migration-runtime/package.json ./package.json
COPY yarn.lock ./
RUN yarn install --frozen-lockfile --production=true --ignore-platform --ignore-scripts --network-timeout 600000 \
    && yarn cache clean

FROM ${NODE_IMAGE} AS migration

WORKDIR /app
ENV NODE_ENV=production

COPY --chown=node:node .sequelizerc sequelize.config.json ./
COPY --chown=node:node server/migrations ./server/migrations
COPY --chown=node:node shared/data/wsf-core.json ./shared/data/wsf-core.json
COPY --from=dependencies --chown=node:node /app/node_modules ./node_modules

USER node
CMD ["node", "node_modules/sequelize-cli/lib/sequelize", "db:migrate"]
