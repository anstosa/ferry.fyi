mock_provider "aws" {
  mock_data "aws_availability_zones" {
    defaults = {
      names = ["us-west-2a", "us-west-2b"]
    }
  }
}

mock_provider "random" {}

run "deploy_trust_is_immutable_and_branch_scoped" {
  command = plan

  # resolve the mock provider arn during the plan
  override_resource {
    target = aws_iam_openid_connect_provider.github
    values = {
      arn = "arn:aws:iam::333401878534:oidc-provider/token.actions.githubusercontent.com"
    }
    override_during = plan
  }

  assert {
    condition = jsondecode(aws_iam_role.github_deploy.assume_role_policy) == jsondecode(jsonencode({
      Version = "2012-10-17"
      Statement = [{
        Effect = "Allow"
        Action = "sts:AssumeRoleWithWebIdentity"
        Principal = {
          Federated = "arn:aws:iam::333401878534:oidc-provider/token.actions.githubusercontent.com"
        }
        Condition = {
          StringEquals = {
            "token.actions.githubusercontent.com:aud" = "sts.amazonaws.com"
            "token.actions.githubusercontent.com:sub" = "repo:anstosa@568242/ferry.fyi@187942173:ref:refs/heads/production"
          }
        }
      }]
    }))
    error_message = "Deploy trust must require the exact immutable production subject and STS audience."
  }
}

run "legacy_repository_identity_is_rejected" {
  command = plan

  variables {
    github_repository = "anstosa/ferry.fyi"
  }

  expect_failures = [var.github_repository]
}
