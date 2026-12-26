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

# a plain plan must describe the live rust runtime, not the retired node defaults
run "defaults_describe_production" {
  command = plan

  # make the existing sender identity policy testable before apply
  override_resource {
    target          = aws_sesv2_email_identity.auth0
    override_during = plan
    values = {
      arn = "arn:aws:ses:us-west-2:333401878534:identity/ferry.fyi"
    }
  }

  assert {
    condition = (
      local.web_container_definition.healthCheck.command[1] == "/app/bin/ferry-server" &&
      contains(local.web_container_definition.environment, { name = "RUN_SCHEDULER", value = "false" }) &&
      contains(local.web_container_definition.environment, { name = "FERRY_RUST_SCHEDULER_QUARANTINE", value = "acknowledged" }) &&
      aws_ecs_service.web.deployment_minimum_healthy_percent == 0 &&
      aws_ecs_service.web.deployment_maximum_percent == 100
    )
    error_message = "Defaults must keep the active native Rust web task and its serial cutover."
  }
  assert {
    condition     = contains(local.web_secret_keys, "REPORT_BASE_URL") && length(aws_cloudwatch_metric_alarm.rust_scheduler_fault) == 1
    error_message = "Defaults must keep live secret references and the scheduler fault alarm."
  }
  assert {
    condition = (
      length([for item in local.web_container_definition.environment : item if startswith(item.name, "TICKET_")]) == 9 &&
      toset([for key in local.web_secret_keys : key if startswith(key, "TICKET_EMAIL_")]) == toset(["TICKET_EMAIL_FORWARD_EMAIL_PASSWORD", "TICKET_EMAIL_INGRESS_SECRET", "TICKET_EMAIL_REPLAY_SECRET"])
    )
    error_message = "Defaults must keep ticket email and PDF upload active."
  }
  assert {
    condition = (
      length(aws_ecs_service.ticket_pdf) == 1 && length(aws_ecs_service.ticket_pdf_upload) == 1 &&
      aws_ecs_service.ticket_pdf[0].network_configuration[0].assign_public_ip &&
      aws_ecs_service.ticket_pdf_upload[0].network_configuration[0].assign_public_ip
    )
    error_message = "Defaults must run both decoder services with their public startup addresses."
  }
}
