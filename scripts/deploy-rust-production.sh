#!/usr/bin/env bash
# serial deployment of an already active Rust scheduler
set -euo pipefail
umask 077
: "${DEPLOY_DIR:?}" "${ECS_CLUSTER:?}" "${WEB_SERVICE:?}" "${WEB_TASK_DEFINITION_FAMILY:?}" "${WEB_IMAGE:?}" "${MIGRATION_IMAGE:?}" "${GITHUB_SHA:?}"
test "${GITHUB_REF}" = refs/heads/production
test "${BASE_URL}" = https://ferry.fyi
mkdir -p "$DEPLOY_DIR"

# fetch the exact production release, never infer it from a branch
release() {
  curl --fail --silent --show-error --max-time 25 -H 'Cache-Control: no-cache' "${BASE_URL}/about?release-check=${GITHUB_RUN_ID}" |
    grep -oE '<meta name="ferry-fyi-release" content="[0-9a-f]{40}"' |
    cut -d'"' -f4
}

# collect the actual service and one running task without exposing configuration
describe_service() {
  aws ecs describe-services --cluster "$ECS_CLUSTER" --services "$WEB_SERVICE" > "$1"
  jq -e '.failures == [] and (.services | length) == 1' "$1" >/dev/null
}

# list the current service tasks
running_tasks() {
  aws ecs list-tasks --cluster "$ECS_CLUSTER" --service-name "$WEB_SERVICE" --desired-status RUNNING --output json
}

# inspect a task without printing raw configuration or logs
describe_task() {
  aws ecs describe-tasks --cluster "$ECS_CLUSTER" --tasks "$1" > "$2"
  jq -e '.failures == [] and (.tasks | length) == 1' "$2" >/dev/null
}

# require a healthy active service task with the intended immutable digest
require_task() {
  jq -e --arg definition "$1" --arg digest "$2" '
    .tasks[0] | .taskDefinitionArn == $definition and .lastStatus == "RUNNING" and
    .healthStatus == "HEALTHY" and
    any(.containers[]; .name == "web" and .imageDigest == $digest and .healthStatus == "HEALTHY" and .lastStatus == "RUNNING") and
    any(.containers[]; .name == "cloudflared" and .lastStatus == "RUNNING")
  ' "$3" >/dev/null
}

# ECS's stability waiter does not require rolloutState or container health
wait_for_final_task() {
  local definition="$1" digest="$2" candidate attempt
  for attempt in {1..30}; do
    if describe_service "$DEPLOY_DIR/service-final.json" && jq -e --arg definition "$definition" '
      .services[0] | .taskDefinition == $definition and .desiredCount == 1 and .runningCount == 1 and
      .pendingCount == 0 and (.deployments | length) == 1 and .deployments[0].rolloutState == "COMPLETED"
    ' "$DEPLOY_DIR/service-final.json" >/dev/null &&
       candidate="$(running_tasks | jq -er '.taskArns | select(length == 1) | .[0]')"; then
      # retry only until the exact new task and native health are observable
      if describe_task "$candidate" "$DEPLOY_DIR/new-task.json" && require_task "$definition" "$digest" "$DEPLOY_DIR/new-task.json"; then
        printf '%s\n' "$candidate"
        return 0
      fi
    fi
    sleep 10
  done
  echo "Timed out waiting for the intended healthy, completed Rust deployment" >&2
  return 1
}

# verify billing and Firebase secrets still refer to the production app secret
verify_identity() {
  jq -e '
    [.taskDefinition.containerDefinitions[] | select(.name == "web") | .secrets[]] as $secrets |
    ($secrets | map(select(.name == "FIREBASE_PROJECT_ID")) | .[0].valueFrom | sub(":FIREBASE_PROJECT_ID::$"; "")) as $root |
    ($root | type == "string" and length > 0) and
    all(["FIREBASE_PROJECT_ID", "FIREBASE_SERVICE_ACCOUNT", "REVENUECAT_PROJECT_ID",
         "REVENUECAT_PRODUCTION_WEBHOOK_AUTHORIZATION", "REVENUECAT_PRODUCTION_WEBHOOK_HMAC_SECRET",
         "REVENUECAT_SANDBOX_WEBHOOK_AUTHORIZATION", "REVENUECAT_SANDBOX_WEBHOOK_HMAC_SECRET",
         "REVENUECAT_V2_SECRET_API_KEY", "SUPPORTER_ACTION_HMAC_SECRET",
         "SUPPORTER_ANDROID_CHECKOUT_ENABLED", "SUPPORTER_IOS_CHECKOUT_ENABLED", "SUPPORTER_WEB_CHECKOUT_ENABLED"][];
      . as $name | any($secrets[]; .name == $name and .valueFrom == ($root + ":" + $name + "::")))
  ' "$1" >/dev/null
}

case "${1:?deployment phase required}" in
  prepare)
    previous="$(release)"
    [[ "$previous" =~ ^[0-9a-f]{40}$ ]]
    git merge-base --is-ancestor "$previous" "$GITHUB_SHA"
    # require separate compatibility review for schema or detector changes
    if ! git diff --quiet "$previous" "$GITHUB_SHA" -- server/migrations migration-runtime detector-runtime; then
      # admit only the exact reviewed change set recorded against this serving release
      receipt=scripts/rust-compatibility-receipt.json
      jq -e --arg previous "$previous" '.previousRelease == $previous' "$receipt" >/dev/null
      for tree in server/migrations migration-runtime detector-runtime; do
        test "$(jq -er --arg tree "$tree" '.trees[$tree]' "$receipt")" = "$(git rev-parse "$GITHUB_SHA:$tree")"
      done
      test -f "$(jq -er '.review' "$receipt")"
    fi
    describe_service "$DEPLOY_DIR/service.json"
    old_definition="$(jq -er '.services[0].taskDefinition' "$DEPLOY_DIR/service.json")"
    aws ecs describe-task-definition --task-definition "$old_definition" --include TAGS > "$DEPLOY_DIR/task.json"
    verify_identity "$DEPLOY_DIR/task.json"
    node scripts/prepare-rust-deployment.mjs --family "$WEB_TASK_DEFINITION_FAMILY" \
      --migration-image "$MIGRATION_IMAGE" --web-image "$WEB_IMAGE" \
      --service "$DEPLOY_DIR/service.json" --task "$DEPLOY_DIR/task.json" --output-dir "$DEPLOY_DIR"
    old_task="$(running_tasks | jq -er '.taskArns | select(length == 1) | .[0]')"
    describe_task "$old_task" "$DEPLOY_DIR/old-task.json"
    old_image="$(jq -er '.servingWebImage' "$DEPLOY_DIR/recovery.json")"
    require_task "$old_definition" "${old_image#*@}" "$DEPLOY_DIR/old-task.json"
    jq -e '.services[0].networkConfiguration' "$DEPLOY_DIR/service.json" > "$DEPLOY_DIR/network.json"
    # record only redacted identifiers before any production mutation
    jq --arg oldTask "$old_task" --arg previous "$previous" --arg release "$GITHUB_SHA" \
      '. + {oldTask: $oldTask, previousRelease: $previous, release: $release,
        alreadyServing: ($previous == $release and .servingWebImage == .targetWebImage)}' "$DEPLOY_DIR/recovery.json" > "$DEPLOY_DIR/recovery.next.json"
    mv "$DEPLOY_DIR/recovery.next.json" "$DEPLOY_DIR/recovery.json"
    # verify scheduler evidence read access before any mutation
    aws logs get-log-events --log-group-name "/ecs/$ECS_CLUSTER/web" --log-stream-name "ecs/web/${old_task##*/}" --limit 1 --query 'events[].timestamp' >/dev/null
    ;;
  migrate)
    # register exact revisions before the service is touched
    migration_definition="$(aws ecs register-task-definition --cli-input-json "file://$DEPLOY_DIR/migration-task.json" --query 'taskDefinition.taskDefinitionArn' --output text)"
    # a retry of the same serving release and digest must not replace its owner
    if jq -e '.alreadyServing' "$DEPLOY_DIR/recovery.json" >/dev/null; then
      web_definition="$(jq -er '.servingTaskDefinitionArn' "$DEPLOY_DIR/recovery.json")"
    else
      web_definition="$(aws ecs register-task-definition --cli-input-json "file://$DEPLOY_DIR/web-task.json" --query 'taskDefinition.taskDefinitionArn' --output text)"
    fi
    [[ "$migration_definition" == *":task-definition/$WEB_TASK_DEFINITION_FAMILY-migration:"* ]]
    [[ "$web_definition" == *":task-definition/$WEB_TASK_DEFINITION_FAMILY:"* ]]
    printf '%s\n' "$web_definition" > "$DEPLOY_DIR/web-definition"
    aws ecs run-task --cluster "$ECS_CLUSTER" --task-definition "$migration_definition" \
      --launch-type FARGATE --network-configuration "file://$DEPLOY_DIR/network.json" \
      --started-by "github-${GITHUB_RUN_ID}-${GITHUB_RUN_ATTEMPT}" --count 1 > "$DEPLOY_DIR/migration-run.json"
    migration_task="$(jq -er 'select(.failures == [] and (.tasks | length) == 1) | .tasks[0].taskArn' "$DEPLOY_DIR/migration-run.json")"
    aws ecs wait tasks-stopped --cluster "$ECS_CLUSTER" --tasks "$migration_task"
    describe_task "$migration_task" "$DEPLOY_DIR/migration-result.json"
    jq -e --arg definition "$migration_definition" --arg digest "${MIGRATION_IMAGE#*@}" '
      .tasks[0] | .lastStatus == "STOPPED" and .taskDefinitionArn == $definition and
      (.containers | length) == 1 and .containers[0].name == "migration" and
      .containers[0].imageDigest == $digest and .containers[0].exitCode == 0
    ' "$DEPLOY_DIR/migration-result.json" >/dev/null
    ;;
  deploy)
    old_task="$(jq -er '.oldTask' "$DEPLOY_DIR/recovery.json")"
    old_definition="$(jq -er '.servingTaskDefinitionArn' "$DEPLOY_DIR/recovery.json")"
    old_image="$(jq -er '.servingWebImage' "$DEPLOY_DIR/recovery.json")"
    web_definition="$(cat "$DEPLOY_DIR/web-definition")"
    # fail closed if the live service changed after preparation
    describe_service "$DEPLOY_DIR/service-before-stop.json"
    jq -e --arg definition "$old_definition" '
      .services[0] | .taskDefinition == $definition and .desiredCount == 1 and .runningCount == 1 and
      .pendingCount == 0 and (.deployments | length) == 1 and .deployments[0].rolloutState == "COMPLETED" and
      .deploymentConfiguration.maximumPercent == 100 and .deploymentConfiguration.minimumHealthyPercent == 0 and
      .deploymentConfiguration.deploymentCircuitBreaker.enable and (.deploymentConfiguration.deploymentCircuitBreaker.rollback | not)
    ' "$DEPLOY_DIR/service-before-stop.json" >/dev/null
    test "$(running_tasks | jq -er '.taskArns | select(length == 1) | .[0]')" = "$old_task"
    describe_task "$old_task" "$DEPLOY_DIR/old-task-recheck.json"
    require_task "$old_definition" "${old_image#*@}" "$DEPLOY_DIR/old-task-recheck.json"
    # no service mutation is necessary when this exact digest already serves the release
    if jq -e '.alreadyServing' "$DEPLOY_DIR/recovery.json" >/dev/null; then
      test "$old_definition" = "$web_definition"
      test "$old_image" = "$WEB_IMAGE"
      echo "The intended release and digest are already serving; skipping replacement."
      exit 0
    fi
    # drain the old owner; never automatically restart on ambiguous shutdown
    aws ecs update-service --cluster "$ECS_CLUSTER" --service "$WEB_SERVICE" --desired-count 0 >/dev/null
    aws ecs wait services-stable --cluster "$ECS_CLUSTER" --services "$WEB_SERVICE"
    aws ecs wait tasks-stopped --cluster "$ECS_CLUSTER" --tasks "$old_task"
    describe_task "$old_task" "$DEPLOY_DIR/stopped-task.json"
    jq -e '.tasks[0] | .lastStatus == "STOPPED" and any(.containers[]; .name == "web" and .exitCode == 0)' "$DEPLOY_DIR/stopped-task.json" >/dev/null
    describe_service "$DEPLOY_DIR/drained-service.json"
    jq -e '.services[0] | .desiredCount == 0 and .runningCount == 0 and .pendingCount == 0' "$DEPLOY_DIR/drained-service.json" >/dev/null
    running_tasks | jq -e '.taskArns == []' >/dev/null
    # native runtime starts passive and acquires the quarantined owner before scheduling
    aws ecs update-service --cluster "$ECS_CLUSTER" --service "$WEB_SERVICE" \
      --task-definition "$web_definition" --desired-count 1 >/dev/null
    aws ecs wait services-stable --cluster "$ECS_CLUSTER" --services "$WEB_SERVICE"
    ;;
  verify)
    web_definition="$(cat "$DEPLOY_DIR/web-definition")"
    new_task="$(wait_for_final_task "$web_definition" "${WEB_IMAGE#*@}")"
    # verify ownership in the exact new task's log stream, not just readiness
    active=false
    for attempt in {1..30}; do
      # the task log stream can appear after ECS first reports readiness
      if ! aws logs get-log-events --log-group-name "/ecs/$ECS_CLUSTER/web" --log-stream-name "ecs/web/${new_task##*/}" --start-from-head --output json > "$DEPLOY_DIR/scheduler-log.json"; then
        sleep 10
        continue
      fi
      jq -e 'all(.events[]; (.message | contains("\"component\":\"ferry_scheduler\"") and (contains("\"phase\":\"failed\"") or contains("\"phase\":\"lost\""))) | not)' "$DEPLOY_DIR/scheduler-log.json" >/dev/null
      if jq -e 'any(.events[]; .message | contains("{\"component\":\"ferry_scheduler\",\"phase\":\"active\"}"))' "$DEPLOY_DIR/scheduler-log.json" >/dev/null; then
        active=true
        break
      fi
      sleep 10
    done
    test "$active" = true
    # wait for the new tunnel to serve this exact release
    served=""
    for attempt in {1..30}; do
      served="$(release || true)"
      if [[ "$served" == "$GITHUB_SHA" ]]; then break; fi
      sleep 10
    done
    test "$served" = "$GITHUB_SHA"
    node scripts/smoke-public-contracts.mjs --base-url "$BASE_URL" --phase final --output "$DEPLOY_DIR/deployed-public-contract-receipt.json"
    # ensure the same owner still serves after smoke, and describe the actual rollout path
    test "$(running_tasks | jq -er '.taskArns | select(length == 1) | .[0]')" = "$new_task"
    old_owner="stopped-cleanly"
    if [[ -f "$DEPLOY_DIR/recovery.json" ]] && jq -e '.alreadyServing' "$DEPLOY_DIR/recovery.json" >/dev/null; then
      old_owner="already-active"
    fi
    jq -n --arg release "$served" --arg task "$new_task" --arg definition "$web_definition" --arg image "$WEB_IMAGE" --arg oldOwner "$old_owner" \
      '{release:$release, task:$task, taskDefinition:$definition, image:$image, scheduler:"active", migration:"passed", oldOwner:$oldOwner, publicContracts:"passed"}' > "$DEPLOY_DIR/deployment-receipt.json"
    ;;
  *) echo "Unknown deployment phase" >&2; exit 1 ;;
esac
