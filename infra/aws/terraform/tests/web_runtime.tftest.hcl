mock_provider "aws" {
  mock_data "aws_availability_zones" {
    defaults = {
      names = ["us-west-2a", "us-west-2b"]
    }
  }

  mock_data "aws_caller_identity" {
    defaults = {
      account_id = "333401878534"
    }
  }
}

mock_provider "random" {}

# start each contract from the disabled baseline rather than the production defaults
variables {
  enable_rust_candidate_readiness        = false
  rust_scheduler_quarantine_acknowledged = false
  rust_scheduler_alarm_topic_arn         = null
  google_routes_operations_enabled       = false
  google_monitoring_project_id           = ""
  google_workload_identity_provider      = ""
  image_tag                              = "latest"
  ticket_email_parser_image              = null
  ticket_email_custody_enabled           = false
  ticket_email_receive_enabled           = false
  ticket_email_process_enabled           = false
  ticket_email_send_enabled              = false
  ticket_email_forward_email_configured  = false
  ticket_pdf_upload_enabled              = false
}

run "web_runtime_contract" {
  command = plan

  variables {
    enable_public_alb = true
  }

  assert {
    condition     = !contains(var.app_secret_keys, "GOOGLE_ROUTES_TERMINAL_ACCESS_POINTS") && contains(var.app_secret_keys, "GOOGLE_ROUTES_API_KEY") && contains(var.app_secret_keys, "GOOGLE_ROUTES_ENABLED")
    error_message = "Routing must use persisted admin booths, not a competing modal-entrance secret."
  }

  # keep places credentials in the server secret boundary
  assert {
    condition     = contains(var.app_secret_keys, "GOOGLE_PLACES_API_KEY") && contains(var.app_secret_keys, "GOOGLE_PLACES_ENABLED") && length([for item in local.container_secrets : item if item.name == "GOOGLE_PLACES_API_KEY"]) == 1
    error_message = "Places credentials and the disabled runtime gate must be injectable through ECS app-config secrets."
  }

  assert {
    condition     = local.web_container_definition.stopTimeout > 25
    error_message = "ECS stopTimeout must exceed the application drain deadline."
  }

  # preserve production deletion protection on later applies
  assert {
    condition     = aws_db_instance.app.deletion_protection
    error_message = "Production PostgreSQL must default to deletion protection."
  }

  # prevent the general expiration rule from outranking the release pin
  assert {
    condition = [for rule in jsondecode(aws_ecr_lifecycle_policy.app.policy).rules : {
      rulePriority = rule.rulePriority
      selection    = rule.selection
      action       = rule.action
      }] == jsondecode(jsonencode([
        {
          rulePriority = 1
          selection = {
            tagStatus     = "tagged"
            tagPrefixList = ["protected-release-${var.protected_app_release_commit}-"]
            countType     = "imageCountMoreThan"
            countNumber   = 999999
          }
          action = { type = "expire" }
        },
        {
          rulePriority = 2
          selection = {
            tagStatus   = "any"
            countType   = "imageCountMoreThan"
            countNumber = 12
          }
          action = { type = "expire" }
        }
    ]))
    error_message = "Protected tags must be retained ahead of ordinary 12-image expiration."
  }

  assert {
    condition     = one([for item in local.web_environment : item.value if item.name == "RUN_SCHEDULER"]) == "true"
    error_message = "The default Node task must keep its existing scheduler setting."
  }

  assert {
    condition = tolist(local.web_container_definition.healthCheck.command) == tolist([
      "CMD-SHELL",
      "node -e \"fetch('http://127.0.0.1:4040/healthz').then((response) => process.exit(response.ok ? 0 : 1)).catch(() => process.exit(1))\""
    ])
    error_message = "The default Node task must retain its exact /healthz command."
  }

  assert {
    condition     = aws_lb_target_group.web[0].health_check[0].path == "/readyz"
    error_message = "The optional ALB must route on /readyz."
  }

  assert {
    condition     = aws_ecs_service.web.deployment_circuit_breaker[0].enable && !aws_ecs_service.web.deployment_circuit_breaker[0].rollback
    error_message = "Circuit-breaker detection must be enabled without unsafe automatic rollback."
  }

  assert {
    condition     = aws_iam_role.web_task.name == "${local.name_prefix}-web-task" && aws_iam_role.ecs_task.name == "${local.name_prefix}-ecs-task"
    error_message = "Web and detector task roles must remain distinct before Google WIF is enabled."
  }

  assert {
    condition     = aws_iam_role_policy.ecs_task_ota_release_index.name == "${local.name_prefix}-web-task-ota-release-index"
    error_message = "The OTA release-pointer policy must remain web-task specific."
  }

  assert {
    condition     = length([for item in local.web_environment : item if startswith(item.name, "GOOGLE_")]) == 0
    error_message = "Google WIF environment must remain disabled by default until external gates pass."
  }

  assert {
    condition     = aws_sesv2_email_identity.auth0.email_identity == "ferry.fyi"
    error_message = "Auth0 email must use the Ferry FYI SES identity."
  }

  assert {
    condition     = aws_iam_user.auth0_ses.name == "ferry-fyi-prod-auth0-ses"
    error_message = "Production Auth0 SES delivery must use its dedicated IAM user."
  }

  assert {
    condition     = toset(local.auth0_ses_actions) == toset(["ses:SendEmail", "ses:SendRawEmail"])
    error_message = "Auth0's IAM policy must include both SES send actions."
  }
}

run "rust_candidate_readiness_contract" {
  command = plan

  variables {
    enable_public_alb               = false
    enable_rust_candidate_readiness = true
  }

  assert {
    condition = tolist(local.web_container_definition.healthCheck.command) == tolist([
      "CMD",
      "/app/bin/ferry-server",
      "--probe-ready",
      "127.0.0.1:4040"
    ])
    error_message = "The Rust candidate must use the native readiness probe without Node or a shell."
  }

  assert {
    condition     = local.web_container_definition.essential && local.web_container_definition.healthCheck.interval == 10 && local.web_container_definition.healthCheck.retries == 6 && local.web_container_definition.healthCheck.startPeriod == 60 && local.web_container_definition.healthCheck.timeout == 5
    error_message = "Candidate readiness must preserve essential-container and health timing policy."
  }

  assert {
    condition     = one([for item in local.web_environment : item.value if item.name == "RUN_SCHEDULER"]) == "false"
    error_message = "The native candidate must start in the passive web profile."
  }

  assert {
    condition     = !contains(local.web_secret_keys, "OPENAI_CAMERA_API_KEY") && !contains([for item in local.web_environment : item.name], "OPENAI_CAMERA_ENABLED")
    error_message = "An unqualified or absent model must not inject a key or enable paid classification."
  }

  assert {
    condition = local.cloudflare_tunnel_container_definition.dependsOn == [
      {
        containerName = "web"
        condition     = "HEALTHY"
      }
    ]
    error_message = "cloudflared must continue waiting for the web container's HEALTHY state."
  }
}

run "rust_candidate_refuses_direct_alb" {
  command = plan

  variables {
    enable_public_alb               = true
    enable_rust_candidate_readiness = true
  }

  expect_failures = [aws_ecs_task_definition.web]
}

# refuse an active command without a configured external alarm action
run "rust_active_requires_alarm" {
  command = plan

  variables {
    enable_rust_candidate_readiness        = true
    rust_scheduler_quarantine_acknowledged = true
  }

  expect_failures = [aws_ecs_task_definition.web]
}

# preserve readiness ordering and allow a fully stopped singleton during maintenance
run "rust_active_serial_cutover_contract" {
  command = plan

  variables {
    enable_rust_candidate_readiness        = true
    rust_scheduler_quarantine_acknowledged = true
    rust_scheduler_alarm_topic_arn         = "arn:aws:sns:us-west-2:000000000000:ferry-test-oncall"
    rust_camera_ai_model                   = "benchmark-qualified-model-fixture"
    rust_camera_ai_image_detail            = "low"
    web_desired_count                      = 0
  }

  assert {
    condition = tolist(local.web_container_definition.command) == tolist([
      "/app/bin/ferry-server",
      "--serve-production-environment-scheduler",
    ])
    error_message = "The acknowledged task must use the explicit native active command."
  }

  assert {
    condition     = aws_ecs_service.web.desired_count == 0 && aws_ecs_service.web.deployment_maximum_percent == 100
    error_message = "The service must support a verified zero-task stop and prevent rolling overlap."
  }

  assert {
    condition     = one([for item in local.web_environment : item.value if item.name == "FERRY_RUST_ENABLE_FIREBASE_SEND"]) == "1" && aws_cloudwatch_metric_alarm.rust_scheduler_fault[0].period == 60
    error_message = "An active release must require the FCM owner and page independently of web readiness."
  }

  assert {
    condition = (
      contains(local.web_secret_keys, "OPENAI_CAMERA_API_KEY") &&
      one([for item in local.web_environment : item.value if item.name == "OPENAI_CAMERA_ENABLED"]) == "true" &&
      one([for item in local.web_environment : item.value if item.name == "OPENAI_CAMERA_MODEL"]) == "benchmark-qualified-model-fixture" &&
      endswith(one([for item in local.web_environment : item.value if item.name == "OPENAI_CAMERA_PREPROCESSOR_ENDPOINT"]), "/prepare")
    )
    error_message = "The camera key must stay in Secrets Manager and preprocessing must use the fixed private detector endpoint."
  }
}

run "google_operations_reject_empty_configuration" {
  command = plan
  variables {
    google_routes_operations_enabled = true
  }
  expect_failures = [var.google_routes_operations_enabled]
}

run "google_operations_enable_configured_federation" {
  command = plan
  variables {
    google_routes_operations_enabled  = true
    google_monitoring_project_id      = "ferry-monitoring-test"
    google_workload_identity_provider = "//iam.googleapis.com/projects/123456789/locations/global/workloadIdentityPools/ferry-test/providers/aws-web"
  }
  assert {
    condition     = length([for item in local.web_environment : item if startswith(item.name, "GOOGLE_")]) == 2
    error_message = "Configured federation must inject both exporter identifiers."
  }
}

run "unpinned_app_release_retains_original_image_count" {
  command = plan

  variables {
    protected_app_release_commit = null
  }

  # verify retiring the pin restores exactly one general expiration rule
  assert {
    condition = [for rule in jsondecode(aws_ecr_lifecycle_policy.app.policy).rules : {
      rulePriority = rule.rulePriority
      selection    = rule.selection
      action       = rule.action
      }] == jsondecode(jsonencode([{
        rulePriority = 1
        selection = {
          tagStatus   = "any"
          countType   = "imageCountMoreThan"
          countNumber = 10
        }
        action = { type = "expire" }
    }]))
    error_message = "With no release pin, only the original 10-image expiration rule must remain."
  }
}

run "protected_app_release_requires_a_full_commit" {
  command = plan

  variables {
    protected_app_release_commit = "027cd8d1"
  }

  expect_failures = [var.protected_app_release_commit]
}
