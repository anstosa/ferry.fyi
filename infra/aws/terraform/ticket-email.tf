# do not provision mail infrastructure until explicitly qualified
variable "ticket_email_parser_image" {
  description = "Immutable private ECR image for the isolated Wave2Go PDF parser. Null keeps the parser resources off."
  type        = string
  default     = null

  validation {
    condition     = var.ticket_email_parser_image == null || can(regex("^[0-9]{12}\\.dkr\\.ecr\\.[a-z0-9-]+\\.amazonaws\\.com/[a-z0-9][a-z0-9._/-]*@sha256:[0-9a-f]{64}$", var.ticket_email_parser_image))
    error_message = "The parser image must be a private ECR image pinned to a sha256 digest."
  }
}

# use reviewed existing endpoints rather than changing private dns for the whole vpc
variable "ticket_email_startup_endpoint_security_group_id" {
  description = "Existing security group attached only to the private ECR API, ECR Docker and CloudWatch Logs interface endpoints required by Fargate startup."
  type        = string
  default     = null

  validation {
    condition     = var.ticket_email_startup_endpoint_security_group_id == null || can(regex("^sg-[0-9a-f]+$", var.ticket_email_startup_endpoint_security_group_id))
    error_message = "Use an existing startup endpoint security group ID."
  }
}

# require an explicit qualified custody owner before admitting mail
variable "ticket_email_custody_enabled" {
  description = "Confirm ticket email qualification and enable native retention, erasure and reconciliation. Keep enabled while accepted receipts or replay markers remain."
  type        = bool
  default     = false
}

variable "ticket_email_receive_enabled" {
  description = "Enable the Cloudflare ticket email receiver on the qualified native web task."
  type        = bool
  default     = false
}

variable "ticket_email_process_enabled" {
  description = "Enable PDF parsing and verified account claims on the qualified native web task."
  type        = bool
  default     = false
}

variable "ticket_email_send_enabled" {
  description = "Enable new customer receipt submissions to Forward Email. Disabling this does not stop custody or status reconciliation."
  type        = bool
  default     = false
}

# keep read-only provider polling independently configurable
variable "ticket_email_forward_email_configured" {
  description = "Inject the dedicated Forward Email alias password from Secrets Manager for the native worker. Keep enabled during send pause to reconcile outstanding sends."
  type        = bool
  default     = false
}

# serve signed-in pdf uploads from decoder capacity that mail cannot consume
variable "ticket_pdf_upload_enabled" {
  description = "Run a separate decoder service for signed-in PDF uploads and enable the native upload route. Requires the qualified parser image."
  type        = bool
  default     = false
}

locals {
  ticket_email_configured = var.ticket_email_parser_image != null
  ticket_parser_name      = "${local.name_prefix}-ticket-pdf"
  ticket_parser_port      = 8080
  ticket_email_classifier = "/app/ticket-email-runtime/classify"

  # scope image pull permissions to the requested repository
  ticket_parser_repo_path = local.ticket_email_configured ? try(regex("^[^/]+/(.+)@sha256:", var.ticket_email_parser_image)[0], "") : ""
  ticket_parser_repo_arn  = "arn:aws:ecr:${var.aws_region}:${var.aws_account_id}:repository/${local.ticket_parser_repo_path}"

  # never derive activation toggles from provisioning
  ticket_email_runtime_wiring = local.ticket_email_configured ? {
    TICKET_EMAIL_CLASSIFIER = local.ticket_email_classifier
    TICKET_EMAIL_PDF_URL    = "http://${aws_service_discovery_service.ticket_pdf[0].name}.${local.service_discovery_namespace}:${local.ticket_parser_port}/decode-v1"
  } : null

  # uploads reuse the qualified image and policy but never the mail service
  ticket_pdf_upload_configured = var.ticket_pdf_upload_enabled && local.ticket_email_configured
  ticket_pdf_upload_runtime_wiring = local.ticket_pdf_upload_configured ? {
    TICKET_PDF_UPLOAD_URL = "http://${aws_service_discovery_service.ticket_pdf_upload[0].name}.${local.service_discovery_namespace}:${local.ticket_parser_port}/decode-v1"
  } : null
  ticket_pdf_upload_web_environment = local.ticket_pdf_upload_configured ? [
    { name = "TICKET_PDF_UPLOAD_ENABLED", value = "1" },
    { name = "TICKET_PDF_UPLOAD_URL", value = local.ticket_pdf_upload_runtime_wiring.TICKET_PDF_UPLOAD_URL }
  ] : []

  # preserve reconciliation and replay fencing when admission or sending pauses
  ticket_email_web_secret_keys = concat(
    var.ticket_email_custody_enabled ? ["TICKET_EMAIL_REPLAY_SECRET"] : [],
    var.ticket_email_forward_email_configured ? ["TICKET_EMAIL_FORWARD_EMAIL_PASSWORD"] : [],
    var.ticket_email_receive_enabled ? ["TICKET_EMAIL_INGRESS_SECRET"] : []
  )
  ticket_email_web_environment = concat(
    var.ticket_email_custody_enabled ? [
      { name = "TICKET_EMAIL_QUALIFIED", value = "1" },
      { name = "TICKET_EMAIL_SCHEDULER_ACK", value = "1" }
    ] : [],
    var.ticket_email_receive_enabled ? [{ name = "TICKET_EMAIL_RECEIVE_ENABLED", value = "1" }] : [],
    var.ticket_email_process_enabled ? [{ name = "TICKET_EMAIL_PROCESS_ENABLED", value = "1" }] : [],
    var.ticket_email_send_enabled ? [{ name = "TICKET_EMAIL_SEND_ENABLED", value = "1" }] : [],
    var.ticket_email_receive_enabled || var.ticket_email_process_enabled ? [{ name = "TICKET_EMAIL_CLASSIFIER", value = local.ticket_email_classifier }] : [],
    var.ticket_email_process_enabled && local.ticket_email_configured ? [{ name = "TICKET_EMAIL_PDF_URL", value = local.ticket_email_runtime_wiring.TICKET_EMAIL_PDF_URL }] : []
  )
}

# keep decoder images out of the app repository's release expiry
resource "aws_ecr_repository" "ticket_pdf" {
  name                 = "${local.name_prefix}-ticket-pdf"
  image_tag_mutability = "IMMUTABLE"

  encryption_configuration {
    encryption_type = "AES256"
  }

  image_scanning_configuration {
    scan_on_push = true
  }
}

# allow the pdf service to receive requests only from web tasks
resource "aws_security_group" "ticket_pdf" {
  count = local.ticket_email_configured ? 1 : 0

  name        = local.ticket_parser_name
  description = "Private Wave2Go PDF extraction; no general egress."
  vpc_id      = aws_vpc.main.id

  lifecycle {
    precondition {
      condition     = var.ticket_email_startup_endpoint_security_group_id != null
      error_message = "Qualify private ECR API, Docker and Logs interface endpoints before enabling the PDF parser task."
    }
    precondition {
      condition     = startswith(var.ticket_email_parser_image, "${var.aws_account_id}.dkr.ecr.${var.aws_region}.amazonaws.com/")
      error_message = "Use an immutable image in the configured account and region."
    }
  }
}

resource "aws_vpc_security_group_ingress_rule" "ticket_pdf_from_web" {
  count = local.ticket_email_configured ? 1 : 0

  security_group_id            = aws_security_group.ticket_pdf[0].id
  referenced_security_group_id = aws_security_group.web.id
  ip_protocol                  = "tcp"
  from_port                    = local.ticket_parser_port
  to_port                      = local.ticket_parser_port
}

# allow task image startup and sanitized log delivery via private interface endpoints
resource "aws_vpc_security_group_egress_rule" "ticket_pdf_startup_endpoints" {
  count = local.ticket_email_configured && var.ticket_email_startup_endpoint_security_group_id != null ? 1 : 0

  security_group_id            = aws_security_group.ticket_pdf[0].id
  referenced_security_group_id = var.ticket_email_startup_endpoint_security_group_id
  ip_protocol                  = "tcp"
  from_port                    = 443
  to_port                      = 443
}

resource "aws_vpc_security_group_ingress_rule" "ticket_pdf_startup_endpoints" {
  count = local.ticket_email_configured && var.ticket_email_startup_endpoint_security_group_id != null ? 1 : 0

  security_group_id            = var.ticket_email_startup_endpoint_security_group_id
  referenced_security_group_id = aws_security_group.ticket_pdf[0].id
  ip_protocol                  = "tcp"
  from_port                    = 443
  to_port                      = 443
}

# ecr image layers use the existing private s3 gateway
resource "aws_vpc_security_group_egress_rule" "ticket_pdf_startup_layers" {
  count = local.ticket_email_configured ? 1 : 0

  security_group_id = aws_security_group.ticket_pdf[0].id
  prefix_list_id    = aws_vpc_endpoint.s3.prefix_list_id
  ip_protocol       = "tcp"
  from_port         = 443
  to_port           = 443
}

resource "aws_cloudwatch_log_group" "ticket_pdf" {
  count = local.ticket_email_configured ? 1 : 0

  name              = "/ecs/${local.ticket_parser_name}"
  retention_in_days = 14
}

# this execution role is not the task role and is never exposed to the parser
resource "aws_iam_role" "ticket_pdf_execution" {
  count = local.ticket_email_configured ? 1 : 0

  name = "${local.ticket_parser_name}-execution"
  assume_role_policy = jsonencode({
    Version = "2012-10-17"
    Statement = [{
      Effect    = "Allow"
      Principal = { Service = "ecs-tasks.amazonaws.com" }
      Action    = "sts:AssumeRole"
    }]
  })
}

resource "aws_iam_role_policy" "ticket_pdf_execution" {
  count = local.ticket_email_configured ? 1 : 0

  name = "${local.ticket_parser_name}-startup"
  role = aws_iam_role.ticket_pdf_execution[0].id
  policy = jsonencode({
    Version = "2012-10-17"
    Statement = [
      {
        Effect   = "Allow"
        Action   = ["ecr:GetAuthorizationToken"]
        Resource = "*"
      },
      {
        Effect   = "Allow"
        Action   = ["ecr:BatchCheckLayerAvailability", "ecr:BatchGetImage", "ecr:GetDownloadUrlForLayer"]
        Resource = local.ticket_parser_repo_arn
      },
      {
        Effect   = "Allow"
        Action   = ["logs:CreateLogStream", "logs:PutLogEvents"]
        Resource = "${aws_cloudwatch_log_group.ticket_pdf[0].arn}:log-stream:*"
      }
    ]
  })
}

resource "aws_service_discovery_service" "ticket_pdf" {
  count = local.ticket_email_configured ? 1 : 0

  name = "ticket-pdf"
  dns_config {
    namespace_id = aws_service_discovery_private_dns_namespace.app.id
    dns_records {
      ttl  = 10
      type = "A"
    }
    routing_policy = "MULTIVALUE"
  }
}

# keep pdf parsing in its own task with no app role secrets or shared mounts
resource "aws_ecs_task_definition" "ticket_pdf" {
  count = local.ticket_email_configured ? 1 : 0

  family                   = local.ticket_parser_name
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = 256
  memory                   = 512
  execution_role_arn       = aws_iam_role.ticket_pdf_execution[0].arn

  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }

  container_definitions = jsonencode([{
    name                   = "ticket-pdf"
    image                  = var.ticket_email_parser_image
    essential              = true
    user                   = "65532:65532"
    readonlyRootFilesystem = true
    linuxParameters = {
      capabilities = { drop = ["ALL"] }
    }
    portMappings = [{
      containerPort = local.ticket_parser_port
      protocol      = "tcp"
    }]
    healthCheck = {
      command     = ["CMD", "/app/venv/bin/python", "-I", "-B", "-c", "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8080/healthz', timeout=2).read()"]
      interval    = 30
      timeout     = 3
      retries     = 3
      startPeriod = 15
    }
    logConfiguration = {
      logDriver = "awslogs"
      options = {
        awslogs-group         = aws_cloudwatch_log_group.ticket_pdf[0].name
        awslogs-region        = var.aws_region
        awslogs-stream-prefix = "ecs"
      }
    }
  }])
}

resource "aws_ecs_service" "ticket_pdf" {
  count = local.ticket_email_configured ? 1 : 0

  name                   = local.ticket_parser_name
  cluster                = aws_ecs_cluster.app.id
  task_definition        = aws_ecs_task_definition.ticket_pdf[0].arn
  desired_count          = 1
  launch_type            = "FARGATE"
  platform_version       = "1.4.0"
  enable_execute_command = false

  network_configuration {
    assign_public_ip = false
    security_groups  = [aws_security_group.ticket_pdf[0].id]
    subnets          = aws_subnet.private_app[*].id
  }
  service_registries {
    registry_arn = aws_service_discovery_service.ticket_pdf[0].arn
  }

  depends_on = [
    aws_iam_role_policy.ticket_pdf_execution,
    aws_vpc_security_group_ingress_rule.ticket_pdf_startup_endpoints,
    aws_vpc_security_group_egress_rule.ticket_pdf_startup_endpoints,
    aws_vpc_security_group_egress_rule.ticket_pdf_startup_layers,
  ]
}

resource "aws_service_discovery_service" "ticket_pdf_upload" {
  count = local.ticket_pdf_upload_configured ? 1 : 0

  name = "ticket-pdf-upload"
  dns_config {
    namespace_id = aws_service_discovery_private_dns_namespace.app.id
    dns_records {
      ttl  = 10
      type = "A"
    }
    routing_policy = "MULTIVALUE"
  }
}

# run the same confined task separately so uploads and mail keep independent capacity
resource "aws_ecs_service" "ticket_pdf_upload" {
  count = local.ticket_pdf_upload_configured ? 1 : 0

  name                   = "${local.ticket_parser_name}-upload"
  cluster                = aws_ecs_cluster.app.id
  task_definition        = aws_ecs_task_definition.ticket_pdf[0].arn
  desired_count          = 1
  launch_type            = "FARGATE"
  platform_version       = "1.4.0"
  enable_execute_command = false

  network_configuration {
    assign_public_ip = false
    security_groups  = [aws_security_group.ticket_pdf[0].id]
    subnets          = aws_subnet.private_app[*].id
  }
  service_registries {
    registry_arn = aws_service_discovery_service.ticket_pdf_upload[0].arn
  }

  depends_on = [
    aws_iam_role_policy.ticket_pdf_execution,
    aws_vpc_security_group_ingress_rule.ticket_pdf_startup_endpoints,
    aws_vpc_security_group_egress_rule.ticket_pdf_startup_endpoints,
    aws_vpc_security_group_egress_rule.ticket_pdf_startup_layers,
  ]
}

# publish only the private parser wiring
output "ticket_email_runtime_wiring" {
  description = "Nonsecret ticket parser configuration; does not contain provider credentials or runtime activation flags."
  value       = local.ticket_email_runtime_wiring
}

output "ticket_pdf_upload_runtime_wiring" {
  description = "Nonsecret upload decoder configuration; null unless uploads are enabled with a qualified parser image."
  value       = local.ticket_pdf_upload_runtime_wiring
}
