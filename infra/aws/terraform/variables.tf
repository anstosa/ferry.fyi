variable "aws_account_id" {
  description = "AWS account allowed to host the production stack."
  type        = string
  default     = "333401878534"
}

variable "aws_region" {
  description = "AWS region for the single production stack."
  type        = string
  default     = "us-west-2"
}

variable "project" {
  description = "Short project name used in resource names and tags."
  type        = string
  default     = "ferry-fyi"
}

variable "environment" {
  description = "Deployment environment name."
  type        = string
  default     = "prod"
}

variable "app_domains" {
  description = "DNS names requested on the ACM certificate. Cloudflare records remain manual."
  type        = list(string)
  default     = ["ferry.fyi", "staging.ferry.fyi"]
}

variable "enable_https_listener" {
  description = "Enable after ACM DNS validation is complete in Cloudflare."
  type        = bool
  # cert issued
  default = true
}

variable "base_url" {
  description = "Canonical app URL injected into the web container."
  type        = string
  default     = "https://ferry.fyi"
}

variable "ses_email_identity" {
  description = "Domain identity verified in SES for Auth0 account email."
  type        = string
  default     = "ferry.fyi"

  validation {
    condition     = can(regex("^[a-z0-9.-]+\\.[a-z]{2,}$", lower(var.ses_email_identity)))
    error_message = "ses_email_identity must be a valid domain name."
  }
}

variable "ses_default_from_address" {
  description = "Verified From address used by the Auth0 SES provider."
  type        = string
  default     = "noreply@ferry.fyi"

  validation {
    condition     = can(regex("^[^@[:space:]]+@[^@[:space:]]+\\.[^@[:space:]]+$", var.ses_default_from_address))
    error_message = "ses_default_from_address must be a valid email address."
  }
}

variable "container_port" {
  description = "Container port exposed by the selected web runtime."
  type        = number
  default     = 4040
}

variable "enable_rust_candidate_readiness" {
  description = "Use the native readiness probe only for a separately approved Rust candidate image that contains /app/bin/ferry-server. This does not authorize a deployment."
  type        = bool
  default     = true
}

variable "rust_scheduler_quarantine_acknowledged" {
  description = "Select the Rust active command only after the approved cold cutover has stopped the legacy owner and reconciled prior effects. Default keeps the candidate passive."
  type        = bool
  default     = true
}

variable "rust_scheduler_alarm_topic_arn" {
  description = "Existing on-call SNS topic for scheduler loss or terminal failure, required to request Rust scheduler activation."
  type        = string
  default     = "arn:aws:sns:us-west-2:333401878534:ferry-fyi-prod-rust-scheduler-fault"

  validation {
    condition     = var.rust_scheduler_alarm_topic_arn == null || can(regex("^arn:[^:]+:sns:[a-z0-9-]+:[0-9]{12}:[A-Za-z0-9_-]+$", var.rust_scheduler_alarm_topic_arn))
    error_message = "rust_scheduler_alarm_topic_arn must be an SNS topic ARN or null."
  }
}

variable "rust_camera_ai_model" {
  description = "Qualified OpenAI camera model. Leave null until the isolated benchmarks qualify a model and the dedicated camera key has been provisioned."
  type        = string
  default     = null

  validation {
    condition     = var.rust_camera_ai_model == null || can(regex("^[A-Za-z0-9_.:-]{1,128}$", var.rust_camera_ai_model))
    error_message = "rust_camera_ai_model must be a valid model identifier or null."
  }
}

variable "rust_camera_ai_image_detail" {
  description = "OpenAI image detail for the explicitly configured camera model."
  type        = string
  default     = "auto"

  validation {
    condition     = contains(["auto", "low", "high", "original"], var.rust_camera_ai_image_detail)
    error_message = "rust_camera_ai_image_detail must be auto, low, high, or original."
  }
}

variable "enable_public_alb" {
  description = "Keep the public ALB path enabled. Enable only as a rollback path after Cloudflare Tunnel cutover."
  type        = bool
  default     = false
}

variable "enable_cloudflare_tunnel" {
  description = "Run a cloudflared sidecar in the web task using the managed tunnel token secret."
  type        = bool
  default     = true
}

variable "cloudflare_tunnel_image" {
  description = "cloudflared container image used by the optional web task sidecar."
  type        = string
  default     = "cloudflare/cloudflared:latest"
}

variable "cloudflare_tunnel_metrics_port" {
  description = "Internal cloudflared metrics port exposed inside the ECS task."
  type        = number
  default     = 2000
}

variable "web_desired_count" {
  description = "Desired singleton web task count. Use 0 only during an approved cold cutover or rollback; at most one task may own scheduled work."
  type        = number
  default     = 1

  validation {
    condition     = contains([0, 1], var.web_desired_count)
    error_message = "web_desired_count must be 0 (cold maintenance) or 1 (singleton web)."
  }
}

variable "detector_desired_count" {
  description = "Desired singleton detector task count. Keep at 1 for the always-on private detector."
  type        = number
  default     = 1
}

variable "web_cpu" {
  description = "Fargate CPU units for the web task."
  type        = number
  default     = 1024
}

variable "web_memory" {
  description = "Fargate memory MiB for the web task."
  type        = number
  default     = 2048
}

variable "detector_cpu" {
  description = "Fargate CPU units for the CPU-only detector task."
  type        = number
  default     = 1024
}

variable "detector_memory" {
  description = "Fargate memory MiB for the CPU-only detector task."
  type        = number
  default     = 2048
}

variable "detector_container_port" {
  description = "Private detector HTTP port for internal ECS service discovery."
  type        = number
  default     = 8000
}

variable "image_tag" {
  description = "Docker image tag in the managed ECR repository."
  type        = string
  # the deploy workflow pins each release by digest; this only names the terraform seed revision
  default = "rust-b057a15ec55b216fd18c8199c144ee6fa04220cf-51868357303-1"
}

variable "detector_image_tag" {
  description = "Docker image tag in the managed detector ECR repository."
  type        = string
  default     = "latest"
}

variable "google_routes_operations_enabled" {
  description = "Inject Google Monitoring WIF identifiers after all external launch gates pass."
  type        = bool
  default     = true

  validation {
    # reject incomplete federation whenever export is explicitly enabled
    condition = !var.google_routes_operations_enabled || (
      var.google_monitoring_project_id != "" && var.google_workload_identity_provider != ""
    )
    error_message = "Enabled Google Routes operations require Monitoring project and WIF provider identifiers."
  }
}

variable "google_monitoring_project_id" {
  description = "Google Cloud project receiving the three app-estimated Routes and Places usage gauges."
  type        = string
  default     = "ferry-fyi-340423"

  validation {
    condition     = var.google_monitoring_project_id == "" || can(regex("^[a-z][a-z0-9-]{4,28}[a-z0-9]$", var.google_monitoring_project_id))
    error_message = "google_monitoring_project_id must be empty or a valid Google Cloud project ID."
  }
}

variable "google_workload_identity_provider" {
  description = "Full Google AWS workload identity provider resource bound to the dedicated web task role."
  type        = string
  default     = "//iam.googleapis.com/projects/715166225769/locations/global/workloadIdentityPools/ferry-fyi-prod/providers/aws-web"

  validation {
    condition     = var.google_workload_identity_provider == "" || can(regex("^//iam\\.googleapis\\.com/projects/[0-9]+/locations/global/workloadIdentityPools/[a-z0-9-]+/providers/[a-z0-9-]+$", var.google_workload_identity_provider))
    error_message = "google_workload_identity_provider must be empty or a full AWS WIF provider resource."
  }
}

variable "vpc_cidr" {
  description = "CIDR block for the production VPC."
  type        = string
  default     = "10.42.0.0/16"
}

variable "public_subnet_cidrs" {
  description = "Public subnet CIDRs for ALB and public-IP ECS tasks."
  type        = list(string)
  default     = ["10.42.0.0/24", "10.42.1.0/24"]
}

variable "private_app_subnet_cidrs" {
  description = "Private subnet CIDRs for internal ECS tasks. No NAT route is created."
  type        = list(string)
  default     = ["10.42.20.0/24", "10.42.21.0/24"]
}

variable "private_db_subnet_cidrs" {
  description = "Private subnet CIDRs for the RDS subnet group. No NAT route is created."
  type        = list(string)
  default     = ["10.42.10.0/24", "10.42.11.0/24"]
}

variable "rds_engine_version" {
  description = "PostgreSQL engine version. PostgreSQL 17.9 is available in us-west-2 as of G003 evidence."
  type        = string
  default     = "17.9"
}

variable "rds_instance_class" {
  description = "RDS instance class for the production PostgreSQL database."
  type        = string
  default     = "db.t4g.small"
}

variable "rds_allocated_storage" {
  description = "Initial RDS gp3 storage in GiB."
  type        = number
  default     = 20
}

variable "rds_max_allocated_storage" {
  description = "RDS storage autoscaling ceiling in GiB."
  type        = number
  default     = 100
}

variable "rds_database_name" {
  description = "Initial PostgreSQL database name."
  type        = string
  default     = "ferryfyi"
}

variable "rds_username" {
  description = "Master PostgreSQL username."
  type        = string
  default     = "ferryfyi"
}

variable "rds_backup_retention_period" {
  description = "RDS automated backup retention in days."
  type        = number
  default     = 7
}

variable "rds_deletion_protection" {
  description = "Prevent accidental deletion of the production database. Disable only for explicitly approved teardown."
  type        = bool
  default     = true
}

variable "protected_app_release_commit" {
  description = "Full source commit whose candidate and rollback image tags are protected during an approved release window."
  type        = string
  default     = "027cd8d1c200d7d15b0286b0b2181b34bcc1f925"

  # only a full commit can select the protected tag prefix
  validation {
    condition     = var.protected_app_release_commit == null || can(regex("^[0-9a-f]{40}$", var.protected_app_release_commit))
    error_message = "protected_app_release_commit must be a full lowercase Git SHA or null."
  }
}

variable "rds_skip_final_snapshot" {
  description = "Whether RDS skips a final snapshot on destroy. Keep false for production-like teardown."
  type        = bool
  default     = false
}

variable "rds_final_snapshot_identifier" {
  description = "Optional final snapshot identifier to use if the database is destroyed with skip_final_snapshot=false."
  type        = string
  default     = null
}

variable "app_secret_keys" {
  description = "Manual Secrets Manager JSON keys exposed to ECS as environment secrets. Values are not managed here."
  type        = list(string)
  default = [
    "ANDROID_CERT_FINGERPRINT",
    "AUTH0_CLIENT_AUDIENCE",
    "AUTH0_CLIENT_ID",
    "AUTH0_CLIENT_REDIRECT",
    "AUTH0_DOMAIN",
    "AUTH0_SERVER_AUDIENCE",
    "AUTH0_SERVER_ID",
    "AUTH0_SERVER_SECRET",
    "AW_TAG_ID",
    "FIREBASE_API_KEY",
    "FIREBASE_APP_ID",
    "FIREBASE_PROJECT_ID",
    "FIREBASE_SENDER_ID",
    "FIREBASE_SERVICE_ACCOUNT",
    "FIREBASE_VAPID_KEY",
    "FORECAST_DEMAND_SHOCK_MODE",
    "GOOGLE_ANALYTICS",
    "GOOGLE_PLACES_API_KEY",
    "GOOGLE_PLACES_ENABLED",
    "GOOGLE_ROUTES_API_KEY",
    "GOOGLE_ROUTES_ENABLED",
    "GTM_CONTAINER_ID",
    "MAPBOX_ACCESS_TOKEN",
    "REPORT_BASE_URL",
    "REVENUECAT_PROJECT_ID",
    "REVENUECAT_PRODUCTION_WEBHOOK_AUTHORIZATION",
    "REVENUECAT_PRODUCTION_WEBHOOK_HMAC_SECRET",
    "REVENUECAT_SANDBOX_WEBHOOK_AUTHORIZATION",
    "REVENUECAT_SANDBOX_WEBHOOK_HMAC_SECRET",
    "REVENUECAT_V2_SECRET_API_KEY",
    "SENTRY_DSN",
    "SUPPORTER_ACTION_HMAC_SECRET",
    "SUPPORTER_ANDROID_CHECKOUT_ENABLED",
    "SUPPORTER_IOS_CHECKOUT_ENABLED",
    "SUPPORTER_WEB_CHECKOUT_ENABLED",
    "WSDOT_API_KEY"
  ]
}

variable "create_app_secret_placeholder_version" {
  description = "Create a placeholder JSON version for the manual app secret. Disable to avoid placeholder values in Terraform state."
  type        = bool
  default     = false
}

variable "github_repository" {
  description = "Immutable GitHub OIDC repository identity in OWNER@OWNER-ID/REPO@REPO-ID form."
  type        = string
  default     = "anstosa@568242/ferry.fyi@187942173"

  # reject name-only identities and wildcard subjects
  validation {
    condition     = can(regex("^[A-Za-z0-9-]+@[1-9][0-9]*/[A-Za-z0-9_.-]+@[1-9][0-9]*$", var.github_repository))
    error_message = "github_repository must match GitHub's immutable OWNER@OWNER-ID/REPO@REPO-ID subject identity."
  }
}

variable "github_production_branch" {
  description = "GitHub branch allowed to assume the production deployment role."
  type        = string
  default     = "production"
}

variable "github_oidc_thumbprints" {
  description = "Thumbprints for the GitHub Actions OIDC provider. Re-check before first apply if AWS requires active thumbprints."
  type        = list(string)
  default     = ["6938fd4d98bab03faadb97b34396831e3780aea1"]
}

variable "ota_artifact_bucket_name" {
  description = "Optional globally unique S3 bucket name for private OTA artifacts. Defaults to the project, environment, and AWS account ID."
  type        = string
  default     = null
  nullable    = true
}

variable "ota_immutable_bundle_cache_ttl_seconds" {
  description = "CloudFront cache lifetime for immutable OTA bundles."
  type        = number
  default     = 31536000

  validation {
    condition     = var.ota_immutable_bundle_cache_ttl_seconds >= 86400
    error_message = "OTA immutable bundle cache TTL must be at least one day."
  }
}

variable "ota_release_cache_ttl_seconds" {
  description = "CloudFront cache lifetime for mutable OTA channel and release JSON."
  type        = number
  default     = 300

  validation {
    condition     = var.ota_release_cache_ttl_seconds >= 0 && var.ota_release_cache_ttl_seconds <= 3600
    error_message = "OTA release cache TTL must be between zero and one hour."
  }
}

variable "ota_default_channel" {
  description = "OTA channel returned when an Android manifest request omits its channel."
  type        = string
  default     = "production"

  validation {
    # restrict the fallback to supported channels
    condition     = contains(["development", "staging", "production"], var.ota_default_channel)
    error_message = "OTA default channel must be development, staging, or production."
  }
}
