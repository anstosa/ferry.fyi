import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const terraform = readFileSync("infra/aws/terraform/main.tf", "utf8");
const variables = readFileSync("infra/aws/terraform/variables.tf", "utf8");
const deployWorkflow = readFileSync(".github/workflows/deploy-aws.yml", "utf8");

describe("AWS scheduler ownership", () => {
  // keep the current Node singleton active and the explicitly selected Rust candidate passive
  it("starts recurring jobs only on the default singleton web task", () => {
    expect(terraform).toContain('{ name = "PROCESS_ROLE", value = "web" }');
    expect(terraform).toContain(
      '{ name = "RUN_SCHEDULER", value = var.enable_rust_candidate_readiness ? "false" : "true" }'
    );
    expect(terraform).not.toContain('resource "aws_ecs_service" "scheduler"');
    expect(terraform).not.toContain(
      'resource "aws_ecs_task_definition" "scheduler"'
    );
  });

  it("deploys only the combined web service", () => {
    expect(deployWorkflow).not.toContain("ECS_SCHEDULER_SERVICE");
    expect(deployWorkflow).not.toContain(
      "ECS_SCHEDULER_TASK_DEFINITION_FAMILY"
    );
    expect(deployWorkflow).not.toContain("container-name: scheduler");
  });

  // default to the live acknowledged scheduler and keep the independent alarm as its gate
  it("gates Rust scheduling and supports a cold stop at zero", () => {
    expect(variables).toMatch(
      /variable "rust_scheduler_quarantine_acknowledged" \{[^}]*default\s*=\s*true/
    );
    expect(variables).toMatch(
      /variable "rust_scheduler_alarm_topic_arn" \{[^}]*default\s*=\s*"arn:aws:sns:[^"]+"/
    );
    expect(variables).toContain("contains([0, 1], var.web_desired_count)");
    expect(terraform).toContain("--serve-production-environment-scheduler");
    expect(terraform).toContain("var.rust_scheduler_alarm_topic_arn != null");
    expect(terraform).toMatch(
      /deployment_maximum_percent\s*= var\.enable_rust_candidate_readiness \? 100 : 200/
    );
    expect(terraform).toContain('resource "aws_cloudwatch_metric_alarm" "rust_scheduler_fault"');
    expect(terraform).toContain('treat_missing_data  = "notBreaching"');
    expect(terraform).toContain('condition     = "HEALTHY"');
  });
});
