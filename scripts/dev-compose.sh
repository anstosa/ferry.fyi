#!/usr/bin/env bash
set -euo pipefail

# stop before loading credentials while node recovery is quarantined
quarantine="${HOME}/.config/ferry-fyi/dev-node-quarantine.json"
if [[ -e "$quarantine" || -L "$quarantine" ]]; then
  printf '%s\n' 'Development Node stack is quarantined; complete incident recovery before starting it.' >&2
  exit 1
fi

# compose still owns renamed containers by label, so protect those identities too
require_hardened_containers() {
  local old_volume_consumers rows id name project service image boundary
  old_volume_consumers="$(docker container ls --all --filter volume=ferryfyi_app-node-modules --format '{{.ID}}')" || return 1
  # never reuse a consumer of the known contaminated volume
  if [[ -n "$old_volume_consumers" ]]; then
    printf '%s\n' 'Legacy Node volume containers are preserved; complete reviewed evidence archival and replacement first.' >&2
    return 1
  fi
  rows="$(docker container ls --all --no-trunc --format '{{.ID}}|{{.Names}}|{{.Label "com.docker.compose.project"}}|{{.Label "com.docker.compose.service"}}')" || return 1
  # inspect only the known local node services and their actual image ids
  while IFS='|' read -r id name project service; do
    case "$name:$project:$service" in
      ferryfyi-app-1:*|ferryfyi-server-1:*|ferryfyi-migrate-1:*|*:ferryfyi:app|*:ferryfyi:server|*:ferryfyi:migrate) ;;
      *) continue ;;
    esac
    image="$(docker container inspect --format '{{.Image}}' "$id")" || return 1
    boundary="$(docker image inspect --format '{{index .Config.Labels "fyi.ferry.dev-node-boundary"}}' "$image")" || return 1
    # do not allow compose to remove or restart incident evidence
    if [[ "$boundary" != 2 ]]; then
      printf 'Unhardened Node container %s is preserved; complete reviewed evidence archival and replacement first.\n' "$name" >&2
      return 1
    fi
  done <<< "$rows"
}

# refusal must precede environment loading and compose service changes
require_hardened_containers

# load local development credentials
if [[ -f ./.envrc ]]; then
  set -a
  # shellcheck disable=SC1091
  source ./.envrc
  set +a
fi

# recheck the docker context actually selected by the local environment
require_hardened_containers

# require the checked entrypoint for compose interpolation
export FERRY_DEV_NODE_BOUNDARY=2
exec docker compose -f docker-compose.dev.yml "$@"
