# Database migration image

This is the one-shot Node artifact that retains the historical Sequelize
migration chain after the web runtime moves to Rust. It contains the migration
configuration, every file under `server/migrations`, the canonical WSF data
read by the historical alert-subscription migration, and only the production
dependency closure rooted at Sequelize, Sequelize CLI, `pg`, and `pg-hstore`.
It does not contain the legacy Node server, React renderer, or built web assets.
Its Dockerfile-specific ignore list also keeps those sources out of the build
context.

Build it independently from the repository root:

```sh
docker build -f migration-runtime/Dockerfile -t ferry-fyi-migrations .
```

Run it with the same `DATABASE_URL`, `NODE_ENV`, and `PGSSLMODE` contract used
by `yarn db:migrate`. The image runs `sequelize db:migrate` once and exits.
Production continues to use the existing `sequelize.config.json` TLS behavior.

```sh
docker run --rm \
  -e DATABASE_URL \
  -e NODE_ENV=production \
  -e PGSSLMODE \
  ferry-fyi-migrations
```

Do not run automatic down migrations during rollback. Inspect
`SequelizeMeta` and the schema receipt after any interrupted or failed run.
Validate the package boundary and reviewed migration order with:

```sh
node migration-runtime/verify.mjs
```
