mock_provider "aws" {
  mock_data "aws_availability_zones" {
    defaults = {
      names = ["us-west-2a", "us-west-2b"]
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

run "ticket_email_disabled_by_default" {
  command = plan

  # do not deploy any proof-of-concept service or permissions by default
  assert {
    condition     = length(aws_ecs_service.ticket_pdf) == 0 && length(aws_ecs_service.ticket_pdf_upload) == 0 && output.ticket_email_runtime_wiring == null && output.ticket_pdf_upload_runtime_wiring == null
    error_message = "The PDF task and its runtime wiring must remain disabled by default."
  }
  assert {
    condition = (
      length([for item in local.web_environment : item if startswith(item.name, "TICKET_EMAIL_") || startswith(item.name, "TICKET_PDF_")]) == 0 &&
      length([for key in local.web_secret_keys : key if startswith(key, "TICKET_EMAIL_")]) == 0
    )
    error_message = "The default web task must not receive any ticket email activation settings or credentials."
  }
}

run "ticket_email_isolated_and_separate" {
  command = plan

  variables {
    ticket_email_parser_image = "333401878534.dkr.ecr.us-west-2.amazonaws.com/example-ticket-pdf@sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
  }

  # make the existing sender identity policy testable before apply
  override_resource {
    target          = aws_sesv2_email_identity.auth0
    override_during = plan
    values = {
      arn = "arn:aws:ses:us-west-2:333401878534:identity/ferry.fyi"
    }
  }

  # enforce the privilege and container limits at the actual ECS resource
  assert {
    condition     = aws_ecs_task_definition.ticket_pdf[0].task_role_arn == null && aws_ecs_task_definition.ticket_pdf[0].runtime_platform[0].cpu_architecture == "ARM64"
    error_message = "The isolated ARM64 parser task must not have an application IAM role."
  }
  assert {
    condition = alltrue([
      for container in jsondecode(aws_ecs_task_definition.ticket_pdf[0].container_definitions) :
      container.readonlyRootFilesystem && container.user == "65532:65532" && contains(container.linuxParameters.capabilities.drop, "ALL") && length(container.linuxParameters.capabilities.add) == 0 && !can(container.secrets) && length(container.mountPoints) == 0 && length(container.volumesFrom) == 0
    ])
    error_message = "The isolated PDF parser must run nonroot with a read-only root, no secrets, no mounts and no Linux capabilities."
  }

  # admit only web requests and keep startup egress to https
  assert {
    condition     = !aws_ecs_service.ticket_pdf[0].enable_execute_command && aws_vpc_security_group_ingress_rule.ticket_pdf_from_web[0].from_port == 8080 && aws_vpc_security_group_ingress_rule.ticket_pdf_from_web[0].to_port == 8080
    error_message = "The PDF task must accept only the web task on its private port and must not allow ECS Exec."
  }
  assert {
    condition     = aws_vpc_security_group_egress_rule.ticket_pdf_startup_https[0].ip_protocol == "tcp" && aws_vpc_security_group_egress_rule.ticket_pdf_startup_https[0].from_port == 443 && aws_vpc_security_group_egress_rule.ticket_pdf_startup_https[0].to_port == 443
    error_message = "Parser startup egress must be limited to HTTPS."
  }

  # keep provider credentials and activation outside the parser wiring
  assert {
    condition = (
      toset(keys(output.ticket_email_runtime_wiring)) == toset(["TICKET_EMAIL_CLASSIFIER", "TICKET_EMAIL_PDF_URL"]) &&
      output.ticket_email_runtime_wiring.TICKET_EMAIL_CLASSIFIER == "/app/ticket-email-runtime/classify" &&
      endswith(output.ticket_email_runtime_wiring.TICKET_EMAIL_PDF_URL, ":8080/decode-v1")
    )
    error_message = "Ticket email infrastructure must expose only nonsecret parser settings."
  }

  # selecting a parser does not silently turn on live receipt handling
  assert {
    condition = (
      alltrue([for item in local.web_environment : !startswith(item.name, "TICKET_EMAIL_")]) &&
      alltrue([for key in local.web_secret_keys : !startswith(key, "TICKET_EMAIL_")])
    )
    error_message = "Parser provisioning must not inject ticket email settings or credentials."
  }

  # unrelated auth0 credentials must keep their existing identity policy
  assert {
    condition     = jsondecode(aws_iam_user_policy.auth0_ses.policy).Statement[0].Condition.StringEquals["ses:FromAddress"] == var.ses_default_from_address
    error_message = "Ticket email must not broaden the Auth0 SES sender policy."
  }
}

# refuse live mail without an owner for retained receipts
run "ticket_email_receive_requires_custody" {
  command = plan

  variables {
    ticket_email_receive_enabled = true
  }

  expect_failures = [aws_ecs_task_definition.web]
}

# node and passive native tasks cannot own retained receipts
run "ticket_email_custody_requires_native_scheduler" {
  command = plan

  variables {
    enable_rust_candidate_readiness = true
    ticket_email_custody_enabled    = true
  }

  expect_failures = [aws_ecs_task_definition.web]
}

run "ticket_email_process_requires_parser" {
  command = plan

  variables {
    enable_rust_candidate_readiness        = true
    rust_scheduler_quarantine_acknowledged = true
    rust_scheduler_alarm_topic_arn         = "arn:aws:sns:us-west-2:000000000000:ferry-test-oncall"
    ticket_email_custody_enabled           = true
    ticket_email_process_enabled           = true
  }

  expect_failures = [aws_ecs_task_definition.web]
}

run "ticket_email_send_requires_alias_credential" {
  command = plan

  variables {
    enable_rust_candidate_readiness        = true
    rust_scheduler_quarantine_acknowledged = true
    rust_scheduler_alarm_topic_arn         = "arn:aws:sns:us-west-2:000000000000:ferry-test-oncall"
    ticket_email_custody_enabled           = true
    ticket_email_send_enabled              = true
  }

  expect_failures = [aws_ecs_task_definition.web]
}

# generic secrets must not be able to override dedicated activation wiring
run "ticket_email_refuses_generic_activation_override" {
  command = plan

  variables {
    app_secret_keys = ["TICKET_EMAIL_SEND_ENABLED"]
  }

  expect_failures = [aws_ecs_task_definition.web]
}

run "ticket_email_active_native_contract" {
  command = plan

  variables {
    enable_rust_candidate_readiness        = true
    rust_scheduler_quarantine_acknowledged = true
    rust_scheduler_alarm_topic_arn         = "arn:aws:sns:us-west-2:000000000000:ferry-test-oncall"
    ticket_email_parser_image              = "333401878534.dkr.ecr.us-west-2.amazonaws.com/example-ticket-pdf@sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
    ticket_email_custody_enabled           = true
    ticket_email_receive_enabled           = true
    ticket_email_process_enabled           = true
    ticket_email_forward_email_configured  = true
    ticket_email_send_enabled              = true
  }

  # verify references without creating or exposing any secret values
  override_resource {
    target          = aws_secretsmanager_secret.app_config
    override_during = plan
    values = {
      arn = "arn:aws:secretsmanager:us-west-2:333401878534:secret:test-app-config"
    }
  }

  assert {
    condition = {
      for item in local.web_container_definition.environment : item.name => item.value
      if startswith(item.name, "TICKET_EMAIL_")
      } == {
      TICKET_EMAIL_QUALIFIED       = "1"
      TICKET_EMAIL_SCHEDULER_ACK   = "1"
      TICKET_EMAIL_RECEIVE_ENABLED = "1"
      TICKET_EMAIL_PROCESS_ENABLED = "1"
      TICKET_EMAIL_SEND_ENABLED    = "1"
      TICKET_EMAIL_CLASSIFIER      = "/app/ticket-email-runtime/classify"
      TICKET_EMAIL_PDF_URL         = output.ticket_email_runtime_wiring.TICKET_EMAIL_PDF_URL
    }
    error_message = "Qualified native activation must wire every guard and both parser settings."
  }

  assert {
    condition = {
      for item in local.web_container_definition.secrets : item.name => item.valueFrom
      if startswith(item.name, "TICKET_EMAIL_")
      } == {
      TICKET_EMAIL_FORWARD_EMAIL_PASSWORD = "arn:aws:secretsmanager:us-west-2:333401878534:secret:test-app-config:TICKET_EMAIL_FORWARD_EMAIL_PASSWORD::"
      TICKET_EMAIL_INGRESS_SECRET         = "arn:aws:secretsmanager:us-west-2:333401878534:secret:test-app-config:TICKET_EMAIL_INGRESS_SECRET::"
      TICKET_EMAIL_REPLAY_SECRET          = "arn:aws:secretsmanager:us-west-2:333401878534:secret:test-app-config:TICKET_EMAIL_REPLAY_SECRET::"
    }
    error_message = "Only the three native ticket email credentials may be injected, through existing Secrets Manager references."
  }
}

# retain existing work and permit status polling without new mail admission
run "ticket_email_paused_retains_custody_and_polling" {
  command = plan

  variables {
    enable_rust_candidate_readiness        = true
    rust_scheduler_quarantine_acknowledged = true
    rust_scheduler_alarm_topic_arn         = "arn:aws:sns:us-west-2:000000000000:ferry-test-oncall"
    ticket_email_custody_enabled           = true
    ticket_email_forward_email_configured  = true
  }

  assert {
    condition = (
      toset([for item in local.web_environment : item.name if startswith(item.name, "TICKET_EMAIL_")]) == toset(["TICKET_EMAIL_QUALIFIED", "TICKET_EMAIL_SCHEDULER_ACK"]) &&
      toset([for key in local.web_secret_keys : key if startswith(key, "TICKET_EMAIL_")]) == toset(["TICKET_EMAIL_REPLAY_SECRET", "TICKET_EMAIL_FORWARD_EMAIL_PASSWORD"])
    )
    error_message = "Pausing new ticket email work must retain replay protection and optionally reconcile outstanding sends."
  }
}

# credential removal must not stop raw retention or mailbox erasure
run "ticket_email_custody_without_provider" {
  command = plan

  variables {
    enable_rust_candidate_readiness        = true
    rust_scheduler_quarantine_acknowledged = true
    rust_scheduler_alarm_topic_arn         = "arn:aws:sns:us-west-2:000000000000:ferry-test-oncall"
    ticket_email_custody_enabled           = true
  }

  assert {
    condition = (
      toset([for item in local.web_environment : item.name if startswith(item.name, "TICKET_EMAIL_")]) == toset(["TICKET_EMAIL_QUALIFIED", "TICKET_EMAIL_SCHEDULER_ACK"]) &&
      toset([for key in local.web_secret_keys : key if startswith(key, "TICKET_EMAIL_")]) == toset(["TICKET_EMAIL_REPLAY_SECRET"])
    )
    error_message = "Retention and erasure must remain available when the outbound credential is removed."
  }
}

# uploads need the qualified image and never share the mail decoder
run "ticket_pdf_upload_requires_parser" {
  command = plan

  variables {
    ticket_pdf_upload_enabled = true
  }

  expect_failures = [aws_ecs_task_definition.web]
}

run "ticket_pdf_upload_uses_separate_decoder" {
  command = plan

  variables {
    ticket_email_parser_image = "333401878534.dkr.ecr.us-west-2.amazonaws.com/example-ticket-pdf@sha256:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"
    ticket_pdf_upload_enabled = true
  }

  assert {
    condition = (
      length(aws_ecs_service.ticket_pdf_upload) == 1 &&
      aws_service_discovery_service.ticket_pdf_upload[0].name != aws_service_discovery_service.ticket_pdf[0].name &&
      output.ticket_pdf_upload_runtime_wiring.TICKET_PDF_UPLOAD_URL != output.ticket_email_runtime_wiring.TICKET_EMAIL_PDF_URL
    )
    error_message = "Uploads must run their own decoder service and address."
  }
  assert {
    condition = {
      for item in local.web_container_definition.environment : item.name => item.value
      if startswith(item.name, "TICKET_PDF_") || startswith(item.name, "TICKET_EMAIL_")
      } == {
      TICKET_PDF_UPLOAD_ENABLED = "1"
      TICKET_PDF_UPLOAD_URL     = output.ticket_pdf_upload_runtime_wiring.TICKET_PDF_UPLOAD_URL
    }
    error_message = "Enabling uploads must not enable any mail capability."
  }
}
