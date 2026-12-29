#!/usr/bin/env bash
# serial deployment of an already active Rust scheduler
set -euo pipefail
umask 077
: "${DEPLOY_DIR:?}" "${ECS_CLUSTER:?}" "${WEB_SERVICE:?}" "${WEB_TASK_DEFINITION_FAMILY:?}" "${WEB_IMAGE:?}" "${MIGRATION_IMAGE:?}" "${GITHUB_SHA:?}"
test "${GITHUB_REF}" = refs/heads/production
test "${BASE_URL}" = https://ferry.fyi
mkdir -p "$DEPLOY_DIR"
deployment_run="github-${GITHUB_RUN_ID:?}-${GITHUB_RUN_ATTEMPT:?}"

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

# hash normalized configuration without reflecting secret references in evidence
task_spec_hash() {
  jq -Sec '
    def omit_defaults($defaults):
      with_entries(. as $entry | select(($defaults | has($entry.key) | not) or .value != $defaults[$entry.key]));
    # ecs can reorder named environment entries in its readback
    def normalize_environment:
      if has("environment") then
        .environment |= (
          if type != "array" or any(.[]; type != "object" or (.name | type) != "string") then
            error("invalid task environment entries")
          elif length != (unique_by(.name) | length) then
            error("duplicate task environment names")
          else sort_by(.name)
          end
        )
      else . end;
    omit_defaults({volumes: [], placementConstraints: [], tags: [], enableFaultInjection: false,
      ephemeralStorage: {sizeInGiB: 20}}) |
    .containerDefinitions |= map(
      omit_defaults({cpu: 0, environment: [], mountPoints: [], portMappings: [], volumesFrom: [], systemControls: []}) |
      normalize_environment
    ) |
    if has("tags") then .tags |= sort_by(.key) else . end
  ' "$@" | sha256sum | cut -d' ' -f1
}

# ensure deployment inputs still match the prepared recovery evidence
require_prepared_configuration() {
  local actual_web_hash actual_migration_hash
  web_spec_hash="$(jq -er '.preparedTaskSpecs.web' "$DEPLOY_DIR/recovery.json")"
  migration_spec_hash="$(jq -er '.preparedTaskSpecs.migration' "$DEPLOY_DIR/recovery.json")"
  # reject partial digests if canonicalization fails
  actual_web_hash="$(task_spec_hash "$DEPLOY_DIR/web-task.json")" || return 1
  actual_migration_hash="$(task_spec_hash "$DEPLOY_DIR/migration-task.json")" || return 1
  test "$actual_web_hash" = "$web_spec_hash" || return 1
  test "$actual_migration_hash" = "$migration_spec_hash" || return 1
  test "$(sha256sum < "$DEPLOY_DIR/network.json" | cut -d' ' -f1)" = "$(jq -er '.preparedTaskSpecs.network' "$DEPLOY_DIR/recovery.json")"
}

# bind a later phase to the exact prepared release, images and owner
load_recovery() {
  jq -e --arg run "$deployment_run" --arg release "$GITHUB_SHA" --arg web "$WEB_IMAGE" --arg migration "$MIGRATION_IMAGE" \
    --argjson attempt "$GITHUB_RUN_ATTEMPT" '
    .deploymentRun == $run and .release == $release and
    .targetWebImage == $web and .targetMigrationImage == $migration and
    .alreadyServing == (.previousRelease == $release) and
    (if .alreadyServing then .targetWebImage == .servingWebImage and
      (.priorVerifiedAttempt | type == "number" and . >= 1 and . < $attempt)
      else .priorVerifiedAttempt == null end)
  ' "$DEPLOY_DIR/recovery.json" >/dev/null
  old_task="$(jq -er '.oldTask' "$DEPLOY_DIR/recovery.json")"
  old_definition="$(jq -er '.servingTaskDefinitionArn' "$DEPLOY_DIR/recovery.json")"
  old_image="$(jq -er '.servingWebImage' "$DEPLOY_DIR/recovery.json")"
  service_arn="$(jq -er '.serviceArn' "$DEPLOY_DIR/recovery.json")"
  target_web_image="$(jq -er '.targetWebImage' "$DEPLOY_DIR/recovery.json")"
  require_prepared_configuration
}

# fetch qualification from an earlier immutable artifact of this exact run
find_prior_verified_attempt() {
  local attempt evidence artifact
  [[ "$GITHUB_RUN_ATTEMPT" =~ ^[1-9][0-9]*$ ]] || return 1
  for ((attempt = GITHUB_RUN_ATTEMPT - 1; attempt >= 1; attempt--)); do
    artifact="deployed-public-contracts-${GITHUB_SHA}-${attempt}"
    evidence="$(mktemp -d "$DEPLOY_DIR/prior-attempt-${attempt}.XXXXXX")" || return 1
    # accept files only after the exact named artifact is fetched from this run
    if gh run download "$GITHUB_RUN_ID" --repo "${GITHUB_REPOSITORY:?}" --name "$artifact" --dir "$evidence" >/dev/null 2>&1 &&
      jq -e --arg repository "$GITHUB_REPOSITORY" --arg run "github-${GITHUB_RUN_ID}-${attempt}" --arg release "$GITHUB_SHA" \
        --arg service "$service_arn" --arg definition "$old_definition" --arg task "$old_task" --arg image "$old_image" \
        --arg web "$web_spec_hash" --arg network "$network_hash" '
          .repository == $repository and .deploymentRun == $run and .release == $release and .serviceArn == $service and
          .taskDefinition == $definition and .task == $task and .image == $image and
          .servingConfiguration == {web: $web, network: $network} and
          .scheduler == "active" and .publicContracts == "passed" and .migration == "passed"
        ' "$evidence/deployment-receipt.json" >/dev/null 2>&1; then
      printf '%s\n' "$attempt"
      return 0
    fi
  done
  return 1
}

# require the same service, task definition, rollout and network at each boundary
require_service() {
  local count="$1"
  describe_service "$DEPLOY_DIR/service-recheck.json"
  jq -e --arg arn "$service_arn" --arg definition "$old_definition" --argjson count "$count" --slurpfile network "$DEPLOY_DIR/network.json" '
    .services[0] | .serviceArn == $arn and .status == "ACTIVE" and
    .taskDefinition == $definition and .networkConfiguration == $network[0] and
    .desiredCount == $count and .runningCount == $count and .pendingCount == 0 and
    (.deployments | length) == 1 and
    (.deployments[0] | .status == "PRIMARY" and .taskDefinition == $definition and
      .rolloutState == "COMPLETED" and .desiredCount == $count and .runningCount == $count and .pendingCount == 0) and
    .deploymentConfiguration.maximumPercent == 100 and .deploymentConfiguration.minimumHealthyPercent == 0 and
    .deploymentConfiguration.deploymentCircuitBreaker.enable == true and
    .deploymentConfiguration.deploymentCircuitBreaker.rollback == false
  ' "$DEPLOY_DIR/service-recheck.json" >/dev/null
}

# reobserve the exact healthy singleton before any attempt to stop it
require_running_owner() {
  require_service 1
  test "$(running_tasks | jq -er '.taskArns | select(length == 1) | .[0]')" = "$old_task"
  describe_task "$old_task" "$DEPLOY_DIR/old-task-recheck.json"
  jq -e --arg task "$old_task" '.tasks[0].taskArn == $task' "$DEPLOY_DIR/old-task-recheck.json" >/dev/null
  require_task "$old_definition" "${old_image#*@}" "$DEPLOY_DIR/old-task-recheck.json"
}

# require clean shutdown of the prepared owner and the unchanged service at zero
require_drained_owner() {
  describe_task "$old_task" "$DEPLOY_DIR/stopped-task.json"
  jq -e --arg task "$old_task" --arg definition "$old_definition" --arg digest "${old_image#*@}" '
    .tasks[0] | .taskArn == $task and .taskDefinitionArn == $definition and .lastStatus == "STOPPED" and
    any(.containers[]; .name == "web" and .lastStatus == "STOPPED" and .imageDigest == $digest and .exitCode == 0)
  ' "$DEPLOY_DIR/stopped-task.json" >/dev/null
  require_service 0
  running_tasks | jq -e '.taskArns == []' >/dev/null
}

# retain only the run and immutable identities from the proven drain
drain_evidence() {
  jq '{deploymentRun, release, serviceArn, oldTask, servingTaskDefinitionArn, servingWebImage,
    targetWebImage, targetMigrationImage, preparedTaskSpecs, outcome: "stopped-cleanly"}' "$DEPLOY_DIR/recovery.json"
}

# verify both the retained drain result and the live zero boundary
require_drain_proof() {
  drain_evidence | cmp -s - "$DEPLOY_DIR/drain-receipt.json"
  require_drained_owner
}

# reobserve the exact previously verified owner without initiating migrations or service updates
require_qualified_owner() {
  test "$(release)" = "$GITHUB_SHA"
  require_running_owner
  require_registered_definition "$old_definition" "$web_spec_hash"
}

# bind registered revisions to the intended run so retries cannot recreate them
load_migration_attempt() {
  jq -e --arg run "$deployment_run" --arg release "$GITHUB_SHA" --arg task "$old_task" --arg image "$MIGRATION_IMAGE" \
    --slurpfile recovery "$DEPLOY_DIR/recovery.json" '
    .deploymentRun == $run and .release == $release and .oldTask == $task and .migrationImage == $image and
    .preparedTaskSpecs == $recovery[0].preparedTaskSpecs
  ' "$DEPLOY_DIR/migration-attempt.json" >/dev/null
  migration_definition="$(jq -er '.migrationDefinition' "$DEPLOY_DIR/migration-attempt.json")"
  web_definition="$(jq -er '.webDefinition' "$DEPLOY_DIR/migration-attempt.json")"
  [[ "$migration_definition" == *":task-definition/$WEB_TASK_DEFINITION_FAMILY-migration:"* ]]
  [[ "$web_definition" == *":task-definition/$WEB_TASK_DEFINITION_FAMILY:"* ]]
}

# compare the registered definition to the prepared specification
require_registered_definition() {
  local definition="$1" expected_hash="$2" actual_hash
  # fail with the revision only when aws omits valid configuration evidence
  if ! actual_hash="$(
    aws ecs describe-task-definition --task-definition "$definition" --include TAGS |
      jq -e --arg arn "$definition" '
        . as $response |
        .taskDefinition | select(.taskDefinitionArn == $arn and .status == "ACTIVE") |
        del(.taskDefinitionArn, .status, .revision, .requiresAttributes, .compatibilities,
          .registeredAt, .registeredBy, .deregisteredAt) |
        # describe returns requested tags alongside the task definition
        if $response | has("tags") then .tags = $response.tags else . end
      ' | task_spec_hash
  )"; then
    echo "Could not verify registered task configuration for ${definition##*/}." >&2
    return 1
  fi
  # identify a configuration mismatch without printing the definition
  if [[ "$actual_hash" != "$expected_hash" ]]; then
    echo "Registered task configuration differs from preparation for ${definition##*/}." >&2
    return 1
  fi
}

# prove the same run started the exact migration revision and it exited cleanly
require_migration_task() {
  describe_task "$migration_task" "$DEPLOY_DIR/migration-result.json"
  jq -e --arg task "$migration_task" --arg run "$deployment_run" --arg definition "$migration_definition" --arg digest "${MIGRATION_IMAGE#*@}" '
    .tasks[0] | .taskArn == $task and .startedBy == $run and .lastStatus == "STOPPED" and .taskDefinitionArn == $definition and
    (.containers | length) == 1 and .containers[0].name == "migration" and
    .containers[0].imageDigest == $digest and .containers[0].exitCode == 0
  ' "$DEPLOY_DIR/migration-result.json" >/dev/null
}

# bind successful migration evidence to the task and both registered revisions
migration_evidence() {
  jq --arg task "$migration_task" '. + {migrationTask: $task, outcome: "passed"}' "$DEPLOY_DIR/migration-attempt.json"
}

# recover only the run-task result recorded by this deployment attempt
load_migration_task() {
  migration_task="$(jq -er 'select(.failures == [] and (.tasks | length) == 1) | .tasks[0].taskArn' "$DEPLOY_DIR/migration-run.json")"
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
    # require exact image continuity rather than treating a rebuilt sha as equivalent
    if [[ "$previous" == "$GITHUB_SHA" ]]; then
      serving_image="$(jq -er '.taskDefinition.containerDefinitions[] | select(.name == "web") | .image' "$DEPLOY_DIR/task.json")"
      if [[ "$serving_image" != "$WEB_IMAGE" ]]; then
        echo "Serving release $previous at $old_definition uses a different image from this attempt. Hold deployment and OTA. Reuse the exact verified image or arrange authorized forward recovery." >&2
        exit 1
      fi
    fi
    node scripts/prepare-rust-deployment.mjs --family "$WEB_TASK_DEFINITION_FAMILY" \
      --migration-image "$MIGRATION_IMAGE" --web-image "$WEB_IMAGE" \
      --service "$DEPLOY_DIR/service.json" --task "$DEPLOY_DIR/task.json" --output-dir "$DEPLOY_DIR"
    old_task="$(running_tasks | jq -er '.taskArns | select(length == 1) | .[0]')"
    describe_task "$old_task" "$DEPLOY_DIR/old-task.json"
    old_image="$(jq -er '.servingWebImage' "$DEPLOY_DIR/recovery.json")"
    require_task "$old_definition" "${old_image#*@}" "$DEPLOY_DIR/old-task.json"
    jq -e '.services[0].networkConfiguration' "$DEPLOY_DIR/service.json" > "$DEPLOY_DIR/network.json"
    # record only redacted identifiers before any production mutation
    web_spec_hash="$(task_spec_hash "$DEPLOY_DIR/web-task.json")"
    migration_spec_hash="$(task_spec_hash "$DEPLOY_DIR/migration-task.json")"
    network_hash="$(sha256sum < "$DEPLOY_DIR/network.json" | cut -d' ' -f1)"
    prior_attempt=null
    # health alone cannot qualify a deployment already serving the requested release
    if [[ "$previous" == "$GITHUB_SHA" ]]; then
      service_arn="$(jq -er '.serviceArn' "$DEPLOY_DIR/recovery.json")"
      if ! prior_attempt="$(find_prior_verified_attempt)"; then
        echo "Serving release $previous at $old_definition lacks matching verified evidence from an earlier attempt of run $GITHUB_RUN_ID. Hold deployment and OTA. Reobserve service, scheduler, and effect custody for authorized forward recovery." >&2
        exit 1
      fi
    fi
    jq --arg oldTask "$old_task" --arg previous "$previous" --arg release "$GITHUB_SHA" --arg run "$deployment_run" \
      --argjson prior "$prior_attempt" \
      --arg webSpec "$web_spec_hash" --arg migrationSpec "$migration_spec_hash" --arg network "$network_hash" \
      '. + {oldTask: $oldTask, previousRelease: $previous, release: $release, deploymentRun: $run,
        priorVerifiedAttempt: $prior,
        preparedTaskSpecs: {web: $webSpec, migration: $migrationSpec, network: $network},
        alreadyServing: ($previous == $release)}' "$DEPLOY_DIR/recovery.json" > "$DEPLOY_DIR/recovery.next.json"
    mv "$DEPLOY_DIR/recovery.next.json" "$DEPLOY_DIR/recovery.json"
    # verify scheduler evidence read access before any mutation
    aws logs get-log-events --log-group-name "/ecs/$ECS_CLUSTER/web" --log-stream-name "ecs/web/${old_task##*/}" --limit 1 --query 'events[].timestamp' >/dev/null
    ;;
  migrate)
    load_recovery
    # the prior qualified owner already serves the migrated schema
    if jq -e '.alreadyServing' "$DEPLOY_DIR/recovery.json" >/dev/null; then
      require_qualified_owner
      printf '%s\n' "$old_definition" > "$DEPLOY_DIR/web-definition"
      exit 0
    fi
    # close legacy admission before any migration task can start
    if [[ -e "$DEPLOY_DIR/drain-receipt.json" ]]; then
      require_drain_proof
    else
      require_running_owner
      aws ecs update-service --cluster "$ECS_CLUSTER" --service "$WEB_SERVICE" --desired-count 0 >/dev/null
      aws ecs wait services-stable --cluster "$ECS_CLUSTER" --services "$WEB_SERVICE"
      aws ecs wait tasks-stopped --cluster "$ECS_CLUSTER" --tasks "$old_task"
      require_drained_owner
      drain_evidence > "$DEPLOY_DIR/drain-receipt.next.json"
      mv "$DEPLOY_DIR/drain-receipt.next.json" "$DEPLOY_DIR/drain-receipt.json"
    fi
    # a recorded attempt can only reobserve its original task
    if [[ -e "$DEPLOY_DIR/migration-attempt.json" ]]; then
      load_migration_attempt
      load_migration_task
    else
      test ! -e "$DEPLOY_DIR/migration-run.json"
      test ! -e "$DEPLOY_DIR/migration-receipt.json"
      migration_definition="$(aws ecs register-task-definition --cli-input-json "file://$DEPLOY_DIR/migration-task.json" --query 'taskDefinition.taskDefinitionArn' --output text)"
      web_definition="$(aws ecs register-task-definition --cli-input-json "file://$DEPLOY_DIR/web-task.json" --query 'taskDefinition.taskDefinitionArn' --output text)"
      jq -n --arg run "$deployment_run" --arg release "$GITHUB_SHA" --arg oldTask "$old_task" --arg image "$MIGRATION_IMAGE" \
        --arg migration "$migration_definition" --arg web "$web_definition" --slurpfile recovery "$DEPLOY_DIR/recovery.json" \
        '{deploymentRun: $run, release: $release, oldTask: $oldTask, migrationImage: $image,
          migrationDefinition: $migration, webDefinition: $web, preparedTaskSpecs: $recovery[0].preparedTaskSpecs}' > "$DEPLOY_DIR/migration-attempt.next.json"
      mv "$DEPLOY_DIR/migration-attempt.next.json" "$DEPLOY_DIR/migration-attempt.json"
      load_migration_attempt
      require_registered_definition "$migration_definition" "$migration_spec_hash"
      require_registered_definition "$web_definition" "$web_spec_hash"
      # registration is separate from rechecking custody immediately before launch
      require_drain_proof
      aws ecs run-task --cluster "$ECS_CLUSTER" --task-definition "$migration_definition" \
        --launch-type FARGATE --network-configuration "file://$DEPLOY_DIR/network.json" \
        --started-by "$deployment_run" --count 1 > "$DEPLOY_DIR/migration-run.json"
      load_migration_task
    fi
    aws ecs wait tasks-stopped --cluster "$ECS_CLUSTER" --tasks "$migration_task"
    require_migration_task
    require_drain_proof
    if [[ -e "$DEPLOY_DIR/migration-receipt.json" ]]; then
      migration_evidence | cmp -s - "$DEPLOY_DIR/migration-receipt.json"
    else
      migration_evidence > "$DEPLOY_DIR/migration-receipt.next.json"
      mv "$DEPLOY_DIR/migration-receipt.next.json" "$DEPLOY_DIR/migration-receipt.json"
    fi
    printf '%s\n' "$web_definition" > "$DEPLOY_DIR/web-definition"
    ;;
  deploy)
    load_recovery
    # a matched prior qualification keeps the same owner in place
    if jq -e '.alreadyServing' "$DEPLOY_DIR/recovery.json" >/dev/null; then
      test "$(cat "$DEPLOY_DIR/web-definition")" = "$old_definition"
      require_qualified_owner
      echo "The previously verified release and digest are still serving; skipping replacement."
      exit 0
    fi
    load_migration_attempt
    load_migration_task
    migration_evidence | cmp -s - "$DEPLOY_DIR/migration-receipt.json"
    test "$(cat "$DEPLOY_DIR/web-definition")" = "$web_definition"
    require_migration_task
    require_registered_definition "$migration_definition" "$migration_spec_hash"
    require_registered_definition "$web_definition" "$web_spec_hash"
    require_drain_proof
    # record the intended revision before submission can change the zero boundary
    test ! -e "$DEPLOY_DIR/activation-receipt.json"
    jq --arg service "$service_arn" --arg image "$WEB_IMAGE" '
      {deploymentRun, release, webDefinition, preparedTaskSpecs, serviceArn: $service,
        webImage: $image, observation: "unknown"}
    ' "$DEPLOY_DIR/migration-attempt.json" > "$DEPLOY_DIR/activation-receipt.next.json"
    mv "$DEPLOY_DIR/activation-receipt.next.json" "$DEPLOY_DIR/activation-receipt.json"
    # native runtime starts passive and acquires the quarantined owner before scheduling
    aws ecs update-service --cluster "$ECS_CLUSTER" --service "$WEB_SERVICE" \
      --task-definition "$web_definition" --desired-count 1 >/dev/null
    aws ecs wait services-stable --cluster "$ECS_CLUSTER" --services "$WEB_SERVICE"
    ;;
  verify)
    load_recovery
    web_definition="$(cat "$DEPLOY_DIR/web-definition")"
    new_task="$(wait_for_final_task "$web_definition" "${target_web_image#*@}")"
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
    # confirm activation only after ownership and public smoke succeed
    if [[ -e "$DEPLOY_DIR/activation-receipt.json" ]]; then
      jq -e --arg run "$deployment_run" --arg release "$served" --arg definition "$web_definition" --arg task "$new_task" '
        select(.deploymentRun == $run and .release == $release and .webDefinition == $definition) |
        . + {observation: "verified", webTask: $task}
      ' "$DEPLOY_DIR/activation-receipt.json" > "$DEPLOY_DIR/activation-receipt.next.json"
      mv "$DEPLOY_DIR/activation-receipt.next.json" "$DEPLOY_DIR/activation-receipt.json"
    fi
    old_owner="stopped-cleanly"
    # recheck the exact serving task and configuration before qualifying the retry
    if jq -e '.alreadyServing' "$DEPLOY_DIR/recovery.json" >/dev/null; then
      test "$new_task" = "$old_task"
      test "$web_definition" = "$old_definition"
      require_qualified_owner
      old_owner="already-active"
    fi
    jq -n --arg release "$served" --arg task "$new_task" --arg definition "$web_definition" --arg image "$target_web_image" --arg oldOwner "$old_owner" \
      --arg repository "${GITHUB_REPOSITORY:?}" --slurpfile recovery "$DEPLOY_DIR/recovery.json" '
      {release:$release, task:$task, taskDefinition:$definition, image:$image, scheduler:"active", migration:"passed",
        oldOwner:$oldOwner, publicContracts:"passed", repository:$repository, deploymentRun:$recovery[0].deploymentRun,
        serviceArn:$recovery[0].serviceArn,
        priorVerifiedAttempt:$recovery[0].priorVerifiedAttempt, servingConfiguration:($recovery[0].preparedTaskSpecs | {web,network})}
      ' > "$DEPLOY_DIR/deployment-receipt.json"
    ;;
  *) echo "Unknown deployment phase" >&2; exit 1 ;;
esac
