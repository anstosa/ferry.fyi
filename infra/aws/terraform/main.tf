data "aws_availability_zones" "available" {
  state = "available"
}

data "aws_caller_identity" "current" {}

locals {
  name_prefix = "${var.project}-${var.environment}"

  tags = {
    Application = "Ferry FYI"
    Environment = var.environment
    ManagedBy   = "terraform"
    Project     = var.project
  }

  availability_zones = slice(data.aws_availability_zones.available.names, 0, max(length(var.public_subnet_cidrs), length(var.private_app_subnet_cidrs), length(var.private_db_subnet_cidrs)))

  image_uri = "${aws_ecr_repository.app.repository_url}:${var.image_tag}"

  detector_image_uri = "${aws_ecr_repository.detector.repository_url}:${var.detector_image_tag}"

  service_discovery_namespace = "${local.name_prefix}.internal"

  detector_endpoint = "http://${aws_service_discovery_service.detector.name}.${local.service_discovery_namespace}:${var.detector_container_port}/detect"

  # enable paid inference only with an explicitly qualified model
  rust_camera_ai_configured = var.enable_rust_candidate_readiness && var.rust_camera_ai_model != null
  web_secret_keys = distinct(concat(
    var.app_secret_keys,
    local.rust_camera_ai_configured ? ["OPENAI_CAMERA_API_KEY"] : [],
    local.ticket_email_web_secret_keys
  ))

  web_environment = concat([
    { name = "AWS_REGION", value = var.aws_region },
    { name = "BASE_URL", value = var.base_url },
    { name = "CAR_DETECTION_ENDPOINT", value = local.detector_endpoint },
    { name = "NODE_ENV", value = "production" },
    # provide the server-side OTA release index
    { name = "OTA_RELEASES_URL", value = "https://${aws_cloudfront_distribution.ota.domain_name}/releases.json" },
    # read the private index with the task role
    { name = "OTA_RELEASES_BUCKET", value = aws_s3_bucket.ota_artifacts.id },
    # select the channel for manifest fallback
    { name = "OTA_DEFAULT_CHANNEL", value = var.ota_default_channel },
    { name = "PORT", value = tostring(var.container_port) },
    { name = "PROCESS_ROLE", value = "web" },
    # a candidate image starts passive; lock and quarantine are separate activation gates
    { name = "RUN_SCHEDULER", value = var.enable_rust_candidate_readiness ? "false" : "true" }
    ], var.google_routes_operations_enabled ? [
    { name = "GOOGLE_MONITORING_PROJECT_ID", value = var.google_monitoring_project_id },
    { name = "GOOGLE_WORKLOAD_IDENTITY_PROVIDER", value = var.google_workload_identity_provider }
    ] : [], var.rust_scheduler_quarantine_acknowledged ? [
    # activate only the reviewed native generation and its final push provider
    { name = "FERRY_RUST_SCHEDULER_LANE", value = "covered-jobs-v9" },
    { name = "FERRY_RUST_SCHEDULER_QUARANTINE", value = "acknowledged" },
    { name = "FERRY_RUST_ENABLE_FIREBASE_SEND", value = "1" }
    ] : [], local.rust_camera_ai_configured ? [
    { name = "OPENAI_CAMERA_ENABLED", value = "true" },
    { name = "OPENAI_CAMERA_MODEL", value = var.rust_camera_ai_model },
    { name = "OPENAI_CAMERA_IMAGE_DETAIL", value = var.rust_camera_ai_image_detail },
    { name = "OPENAI_CAMERA_PREPROCESSOR_ENDPOINT", value = replace(local.detector_endpoint, "/detect", "/prepare") }
    ] : [], local.ticket_email_web_environment, local.ticket_pdf_upload_web_environment
  )

  app_secret_references = [
    for key in local.web_secret_keys : {
      name      = key
      valueFrom = "${aws_secretsmanager_secret.app_config.arn}:${key}::"
    }
  ]

  database_url_secret_reference = {
    name      = "DATABASE_URL"
    valueFrom = aws_secretsmanager_secret.database_url.arn
  }

  container_secrets = concat(local.app_secret_references, [local.database_url_secret_reference])

  # preserve the current Node probe unless an approved candidate image opts into the native binary
  web_health_check_command = var.enable_rust_candidate_readiness ? [
    "CMD",
    "/app/bin/ferry-server",
    "--probe-ready",
    "127.0.0.1:${var.container_port}"
    ] : [
    "CMD-SHELL",
    "node -e \"fetch('http://127.0.0.1:${var.container_port}/healthz').then((response) => process.exit(response.ok ? 0 : 1)).catch(() => process.exit(1))\""
  ]

  # shared web container
  web_container_definition = merge({
    name        = "web"
    image       = local.image_uri
    essential   = true
    stopTimeout = 30
    portMappings = [
      {
        containerPort = var.container_port
        hostPort      = var.container_port
        protocol      = "tcp"
      }
    ]
    environment = local.web_environment
    secrets     = local.container_secrets
    healthCheck = {
      command     = local.web_health_check_command
      interval    = 10
      retries     = 6
      startPeriod = 60
      timeout     = 5
    }
    logConfiguration = {
      logDriver = "awslogs"
      options = {
        awslogs-group         = aws_cloudwatch_log_group.web.name
        awslogs-region        = var.aws_region
        awslogs-stream-prefix = "ecs"
      }
    }
    }, var.rust_scheduler_quarantine_acknowledged ? {
    command = ["/app/bin/ferry-server", "--serve-production-environment-scheduler"]
  } : {})

  # tunnel sidecar
  cloudflare_tunnel_container_definition = {
    name      = "cloudflared"
    image     = var.cloudflare_tunnel_image
    essential = !var.enable_public_alb
    command = [
      "tunnel",
      "--no-autoupdate",
      "--loglevel",
      "info",
      "--metrics",
      "0.0.0.0:${var.cloudflare_tunnel_metrics_port}",
      "run"
    ]
    secrets = [
      {
        name      = "TUNNEL_TOKEN"
        valueFrom = aws_secretsmanager_secret.cloudflare_tunnel_token.arn
      }
    ]
    dependsOn = [
      {
        containerName = "web"
        condition     = "HEALTHY"
      }
    ]
    logConfiguration = {
      logDriver = "awslogs"
      options = {
        awslogs-group         = aws_cloudwatch_log_group.web.name
        awslogs-region        = var.aws_region
        awslogs-stream-prefix = "ecs"
      }
    }
  }

  # optional tunnel list
  cloudflare_tunnel_container_definitions = var.enable_cloudflare_tunnel ? [local.cloudflare_tunnel_container_definition] : []

  github_oidc_sub = "repo:${var.github_repository}:ref:refs/heads/${var.github_production_branch}"

  # keep OTA artifacts in a globally unique bucket
  ota_artifact_bucket_name = coalesce(var.ota_artifact_bucket_name, "${local.name_prefix}-ota-${var.aws_account_id}")
}

# preserve alb state
moved {
  from = aws_security_group.alb
  to   = aws_security_group.alb[0]
}

moved {
  from = aws_vpc_security_group_ingress_rule.alb_http
  to   = aws_vpc_security_group_ingress_rule.alb_http[0]
}

moved {
  from = aws_vpc_security_group_ingress_rule.alb_https
  to   = aws_vpc_security_group_ingress_rule.alb_https[0]
}

moved {
  from = aws_vpc_security_group_egress_rule.alb_to_ecs
  to   = aws_vpc_security_group_egress_rule.alb_to_ecs[0]
}

moved {
  from = aws_vpc_security_group_ingress_rule.ecs_from_alb
  to   = aws_vpc_security_group_ingress_rule.web_from_alb[0]
}

moved {
  from = aws_vpc_security_group_ingress_rule.detector_from_ecs
  to   = aws_vpc_security_group_ingress_rule.detector_from_web
}

moved {
  from = aws_lb.app
  to   = aws_lb.app[0]
}

moved {
  from = aws_lb_target_group.web
  to   = aws_lb_target_group.web[0]
}

moved {
  from = aws_lb_listener.http
  to   = aws_lb_listener.http[0]
}

resource "aws_vpc" "main" {
  cidr_block           = var.vpc_cidr
  enable_dns_hostnames = true
  enable_dns_support   = true

  tags = {
    Name = local.name_prefix
  }
}

resource "aws_internet_gateway" "main" {
  vpc_id = aws_vpc.main.id

  tags = {
    Name = "${local.name_prefix}-igw"
  }
}

resource "aws_subnet" "public" {
  count = length(var.public_subnet_cidrs)

  vpc_id                  = aws_vpc.main.id
  cidr_block              = var.public_subnet_cidrs[count.index]
  availability_zone       = local.availability_zones[count.index]
  map_public_ip_on_launch = true

  tags = {
    Name = "${local.name_prefix}-public-${count.index + 1}"
    Tier = "public"
  }
}

resource "aws_subnet" "private_app" {
  count = length(var.private_app_subnet_cidrs)

  vpc_id                  = aws_vpc.main.id
  cidr_block              = var.private_app_subnet_cidrs[count.index]
  availability_zone       = local.availability_zones[count.index]
  map_public_ip_on_launch = false

  tags = {
    Name = "${local.name_prefix}-private-app-${count.index + 1}"
    Tier = "private-app"
  }
}

resource "aws_subnet" "private_db" {
  count = length(var.private_db_subnet_cidrs)

  vpc_id            = aws_vpc.main.id
  cidr_block        = var.private_db_subnet_cidrs[count.index]
  availability_zone = local.availability_zones[count.index]

  tags = {
    Name = "${local.name_prefix}-private-db-${count.index + 1}"
    Tier = "private-db"
  }
}

resource "aws_route_table" "public" {
  vpc_id = aws_vpc.main.id

  route {
    cidr_block = "0.0.0.0/0"
    gateway_id = aws_internet_gateway.main.id
  }

  tags = {
    Name = "${local.name_prefix}-public"
  }
}

resource "aws_route_table_association" "public" {
  count = length(aws_subnet.public)

  subnet_id      = aws_subnet.public[count.index].id
  route_table_id = aws_route_table.public.id
}

resource "aws_route_table" "private_app" {
  vpc_id = aws_vpc.main.id

  tags = {
    Name = "${local.name_prefix}-private-app"
  }
}

resource "aws_route_table_association" "private_app" {
  count = length(aws_subnet.private_app)

  subnet_id      = aws_subnet.private_app[count.index].id
  route_table_id = aws_route_table.private_app.id
}

resource "aws_security_group" "alb" {
  # optional public ingress
  count = var.enable_public_alb ? 1 : 0

  name        = "${local.name_prefix}-alb"
  description = "Allow public HTTP and HTTPS ingress to the ALB."
  vpc_id      = aws_vpc.main.id

  tags = {
    Name = "${local.name_prefix}-alb"
  }
}

resource "aws_vpc_security_group_ingress_rule" "alb_http" {
  # optional http ingress
  count = var.enable_public_alb ? 1 : 0

  security_group_id = aws_security_group.alb[0].id
  cidr_ipv4         = "0.0.0.0/0"
  from_port         = 80
  ip_protocol       = "tcp"
  to_port           = 80
}

resource "aws_vpc_security_group_ingress_rule" "alb_https" {
  # optional https ingress
  count = var.enable_public_alb ? 1 : 0

  security_group_id = aws_security_group.alb[0].id
  cidr_ipv4         = "0.0.0.0/0"
  from_port         = 443
  ip_protocol       = "tcp"
  to_port           = 443
}

resource "aws_vpc_security_group_egress_rule" "alb_to_ecs" {
  # optional alb egress
  count = var.enable_public_alb ? 1 : 0

  security_group_id            = aws_security_group.alb[0].id
  referenced_security_group_id = aws_security_group.web.id
  from_port                    = var.container_port
  ip_protocol                  = "tcp"
  to_port                      = var.container_port
}

resource "aws_security_group" "web" {
  name        = "${local.name_prefix}-web"
  description = "Allow ALB ingress and direct public-IP egress for the web service."
  vpc_id      = aws_vpc.main.id

  tags = {
    Name = "${local.name_prefix}-web"
  }
}

resource "aws_vpc_security_group_egress_rule" "web_all_egress" {
  security_group_id = aws_security_group.web.id
  cidr_ipv4         = "0.0.0.0/0"
  ip_protocol       = "-1"
}

resource "aws_security_group" "ecs" {
  name        = "${local.name_prefix}-ecs"
  description = "Allow ALB ingress and direct public-IP egress for Fargate tasks."
  vpc_id      = aws_vpc.main.id

  tags = {
    Name = "${local.name_prefix}-ecs"
  }
}

resource "aws_vpc_security_group_ingress_rule" "web_from_alb" {
  # optional alb source
  count = var.enable_public_alb ? 1 : 0

  security_group_id            = aws_security_group.web.id
  referenced_security_group_id = aws_security_group.alb[0].id
  from_port                    = var.container_port
  ip_protocol                  = "tcp"
  to_port                      = var.container_port
}

resource "aws_vpc_security_group_egress_rule" "ecs_all_egress" {
  security_group_id = aws_security_group.ecs.id
  cidr_ipv4         = "0.0.0.0/0"
  ip_protocol       = "-1"
}

resource "aws_security_group" "detector" {
  name        = "${local.name_prefix}-detector"
  description = "Allow the Ferry FYI web ECS service to reach the detector service."
  vpc_id      = aws_vpc.main.id

  tags = {
    Name = "${local.name_prefix}-detector"
  }
}

resource "aws_vpc_security_group_ingress_rule" "detector_from_web" {
  security_group_id            = aws_security_group.detector.id
  referenced_security_group_id = aws_security_group.web.id
  from_port                    = var.detector_container_port
  ip_protocol                  = "tcp"
  to_port                      = var.detector_container_port
}

resource "aws_vpc_security_group_egress_rule" "detector_all_egress" {
  security_group_id = aws_security_group.detector.id
  cidr_ipv4         = "0.0.0.0/0"
  ip_protocol       = "-1"
}

resource "aws_security_group" "rds" {
  name        = "${local.name_prefix}-rds"
  description = "Allow PostgreSQL only from ECS tasks."
  vpc_id      = aws_vpc.main.id

  tags = {
    Name = "${local.name_prefix}-rds"
  }
}

resource "aws_vpc_security_group_ingress_rule" "rds_from_ecs" {
  security_group_id            = aws_security_group.rds.id
  referenced_security_group_id = aws_security_group.ecs.id
  from_port                    = 5432
  ip_protocol                  = "tcp"
  to_port                      = 5432
}

resource "aws_vpc_security_group_ingress_rule" "rds_from_web" {
  security_group_id            = aws_security_group.rds.id
  referenced_security_group_id = aws_security_group.web.id
  from_port                    = 5432
  ip_protocol                  = "tcp"
  to_port                      = 5432
}

resource "aws_vpc_security_group_egress_rule" "rds_all_egress" {
  security_group_id = aws_security_group.rds.id
  cidr_ipv4         = "0.0.0.0/0"
  ip_protocol       = "-1"
}

resource "aws_ecr_repository" "app" {
  name                 = local.name_prefix
  image_tag_mutability = "MUTABLE"

  encryption_configuration {
    encryption_type = "AES256"
  }

  image_scanning_configuration {
    scan_on_push = true
  }
}

resource "aws_ecr_repository" "detector" {
  name                 = "${local.name_prefix}-detector"
  image_tag_mutability = "MUTABLE"

  encryption_configuration {
    encryption_type = "AES256"
  }

  image_scanning_configuration {
    scan_on_push = true
  }
}

resource "aws_ecr_lifecycle_policy" "app" {
  repository = aws_ecr_repository.app.name

  # evaluate the explicitly protected release before general expiration
  policy = jsonencode({
    rules = concat(var.protected_app_release_commit == null ? [] : [
      {
        rulePriority = 1
        description  = "Protect release ${var.protected_app_release_commit} candidate and rollback images"
        selection = {
          tagStatus     = "tagged"
          tagPrefixList = ["protected-release-${var.protected_app_release_commit}-"]
          countType     = "imageCountMoreThan"
          countNumber   = 999999
        }
        action = {
          type = "expire"
        }
      }
      ], [
      {
        rulePriority = var.protected_app_release_commit == null ? 1 : 2
        description  = var.protected_app_release_commit == null ? "Keep the most recent 10 production images." : "Keep the prior 10-image window plus 2 protected release additions."
        selection = {
          tagStatus   = "any"
          countType   = "imageCountMoreThan"
          countNumber = var.protected_app_release_commit == null ? 10 : 12
        }
        action = {
          type = "expire"
        }
      }
    ])
  })
}

resource "aws_ecr_lifecycle_policy" "detector" {
  repository = aws_ecr_repository.detector.name

  policy = jsonencode({
    rules = [
      {
        rulePriority = 1
        description  = "Keep the most recent 5 detector images."
        selection = {
          tagStatus   = "any"
          countType   = "imageCountMoreThan"
          countNumber = 5
        }
        action = {
          type = "expire"
        }
      }
    ]
  })
}

resource "aws_vpc_endpoint" "s3" {
  route_table_ids   = [aws_route_table.private_app.id]
  service_name      = "com.amazonaws.${var.aws_region}.s3"
  vpc_endpoint_type = "Gateway"
  vpc_id            = aws_vpc.main.id

  tags = {
    Name = "${local.name_prefix}-s3"
  }
}

resource "aws_acm_certificate" "app" {
  domain_name               = var.app_domains[0]
  subject_alternative_names = slice(var.app_domains, 1, length(var.app_domains))
  validation_method         = "DNS"

  lifecycle {
    create_before_destroy = true
  }

  tags = {
    Name = local.name_prefix
  }
}

resource "aws_lb" "app" {
  # optional public alb
  count = var.enable_public_alb ? 1 : 0

  name               = local.name_prefix
  internal           = false
  load_balancer_type = "application"
  security_groups    = [aws_security_group.alb[0].id]
  subnets            = aws_subnet.public[*].id

  tags = {
    Name = local.name_prefix
  }
}

resource "aws_lb_target_group" "web" {
  # optional web target group
  count = var.enable_public_alb ? 1 : 0

  name        = "${local.name_prefix}-web"
  port        = var.container_port
  protocol    = "HTTP"
  target_type = "ip"
  vpc_id      = aws_vpc.main.id

  deregistration_delay = 30

  health_check {
    enabled             = true
    healthy_threshold   = 2
    interval            = 30
    matcher             = "200"
    path                = "/readyz"
    port                = "traffic-port"
    protocol            = "HTTP"
    timeout             = 5
    unhealthy_threshold = 3
  }

  tags = {
    Name = "${local.name_prefix}-web"
  }
}

resource "aws_lb_listener" "http" {
  # optional http listener
  count = var.enable_public_alb ? 1 : 0

  load_balancer_arn = aws_lb.app[0].arn
  port              = 80
  protocol          = "HTTP"

  dynamic "default_action" {
    # forward before cert
    for_each = var.enable_https_listener ? [] : [1]

    content {
      type             = "forward"
      target_group_arn = aws_lb_target_group.web[0].arn
    }
  }

  dynamic "default_action" {
    # redirect after cert
    for_each = var.enable_https_listener ? [1] : []

    content {
      type = "redirect"

      redirect {
        port        = "443"
        protocol    = "HTTPS"
        status_code = "HTTP_301"
      }
    }
  }
}

resource "aws_lb_listener" "https" {
  # optional https listener
  count = var.enable_public_alb && var.enable_https_listener ? 1 : 0

  load_balancer_arn = aws_lb.app[0].arn
  port              = 443
  protocol          = "HTTPS"
  ssl_policy        = "ELBSecurityPolicy-TLS13-1-2-2021-06"
  certificate_arn   = aws_acm_certificate.app.arn

  default_action {
    type             = "forward"
    target_group_arn = aws_lb_target_group.web[0].arn
  }
}

resource "aws_cloudwatch_log_group" "web" {
  name              = "/ecs/${local.name_prefix}/web"
  retention_in_days = 30
}

resource "aws_cloudwatch_log_group" "detector" {
  name              = "/ecs/${local.name_prefix}/detector"
  retention_in_days = 30
}

resource "aws_service_discovery_private_dns_namespace" "app" {
  name = local.service_discovery_namespace
  vpc  = aws_vpc.main.id

  tags = {
    Name = local.service_discovery_namespace
  }
}

resource "aws_service_discovery_service" "detector" {
  name = "detector"

  dns_config {
    namespace_id = aws_service_discovery_private_dns_namespace.app.id

    dns_records {
      ttl  = 10
      type = "A"
    }

    routing_policy = "MULTIVALUE"
  }
}

resource "aws_ecs_cluster" "app" {
  name = local.name_prefix

  setting {
    name  = "containerInsights"
    value = "disabled"
  }
}

resource "aws_iam_role" "ecs_task_execution" {
  name = "${local.name_prefix}-ecs-execution"

  assume_role_policy = jsonencode({
    Version = "2012-10-17"
    Statement = [
      {
        Effect = "Allow"
        Principal = {
          Service = "ecs-tasks.amazonaws.com"
        }
        Action = "sts:AssumeRole"
      }
    ]
  })
}

resource "aws_iam_role_policy_attachment" "ecs_task_execution_managed" {
  role       = aws_iam_role.ecs_task_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

resource "aws_iam_role_policy" "ecs_task_execution_secrets" {
  name = "${local.name_prefix}-ecs-secrets"
  role = aws_iam_role.ecs_task_execution.id

  policy = jsonencode({
    Version = "2012-10-17"
    Statement = [
      {
        Sid    = "ReadManagedSecrets"
        Effect = "Allow"
        Action = [
          "secretsmanager:GetSecretValue"
        ]
        Resource = [
          aws_secretsmanager_secret.app_config.arn,
          aws_secretsmanager_secret.cloudflare_tunnel_token.arn,
          aws_secretsmanager_secret.database_url.arn
        ]
      }
    ]
  })
}

resource "aws_iam_role" "ecs_task" {
  name = "${local.name_prefix}-ecs-task"

  assume_role_policy = jsonencode({
    Version = "2012-10-17"
    Statement = [
      {
        Effect = "Allow"
        Principal = {
          Service = "ecs-tasks.amazonaws.com"
        }
        Action = "sts:AssumeRole"
      }
    ]
  })
}

# isolate the web runtime before binding its arn in Google WIF
resource "aws_iam_role" "web_task" {
  name        = "${local.name_prefix}-web-task"
  description = "Dedicated Ferry FYI web runtime for Google cost-monitoring federation"

  assume_role_policy = jsonencode({
    Version = "2012-10-17"
    Statement = [
      {
        Effect = "Allow"
        Principal = {
          Service = "ecs-tasks.amazonaws.com"
        }
        Action = "sts:AssumeRole"
      }
    ]
  })
}

# allow app tasks to read only the private OTA release pointer
resource "aws_iam_role_policy" "ecs_task_ota_release_index" {
  name = "${local.name_prefix}-web-task-ota-release-index"
  role = aws_iam_role.web_task.id

  policy = jsonencode({
    Version = "2012-10-17"
    Statement = [
      {
        Effect   = "Allow"
        Action   = ["s3:GetObject"]
        Resource = "${aws_s3_bucket.ota_artifacts.arn}/releases.json"
      }
    ]
  })
}

resource "aws_ecs_task_definition" "web" {
  family                   = "${local.name_prefix}-web"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = var.web_cpu
  memory                   = var.web_memory
  execution_role_arn       = aws_iam_role.ecs_task_execution.arn
  task_role_arn            = aws_iam_role.web_task.arn

  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }

  container_definitions = jsonencode(concat([local.web_container_definition], local.cloudflare_tunnel_container_definitions))

  lifecycle {
    precondition {
      condition = !var.enable_rust_candidate_readiness || (
        var.enable_cloudflare_tunnel &&
        !var.enable_public_alb &&
        trimsuffix(var.base_url, "/") == "https://ferry.fyi"
      )
      error_message = "The passive Rust candidate requires the canonical Cloudflare sidecar topology without a direct ALB listener."
    }
    precondition {
      condition = !var.rust_scheduler_quarantine_acknowledged || (
        var.enable_rust_candidate_readiness &&
        var.rust_scheduler_alarm_topic_arn != null
      )
      error_message = "Active Rust requires native readiness and an existing scheduler alarm topic after legacy-owner and effect reconciliation."
    }
    precondition {
      condition     = var.rust_camera_ai_model == null || var.enable_rust_candidate_readiness
      error_message = "A qualified Rust camera model requires the native candidate task."
    }
    precondition {
      condition = (
        !(var.ticket_email_receive_enabled || var.ticket_email_process_enabled || var.ticket_email_send_enabled || var.ticket_email_forward_email_configured) ||
        var.ticket_email_custody_enabled
      )
      error_message = "Ticket email receiving, processing, sending and provider reconciliation require qualified custody."
    }
    precondition {
      condition = !var.ticket_email_custody_enabled || (
        var.enable_rust_candidate_readiness && var.rust_scheduler_quarantine_acknowledged
      )
      error_message = "Ticket email custody requires native readiness and the acknowledged Rust scheduler."
    }
    precondition {
      condition     = !var.ticket_email_process_enabled || local.ticket_email_configured
      error_message = "Ticket email processing requires a qualified private PDF parser image."
    }
    precondition {
      condition     = !var.ticket_pdf_upload_enabled || local.ticket_email_configured
      error_message = "Ticket PDF uploads require a qualified private PDF parser image."
    }
    precondition {
      condition     = !var.ticket_email_send_enabled || var.ticket_email_forward_email_configured
      error_message = "Ticket email sending requires the Forward Email alias credential reference."
    }
    precondition {
      condition     = alltrue([for key in var.app_secret_keys : !startswith(key, "TICKET_EMAIL_")])
      error_message = "Ticket email settings and secret references must be managed by the dedicated ticket email controls."
    }
  }
}

# page on loss or terminal failure independently of healthy web probes
resource "aws_cloudwatch_log_metric_filter" "rust_scheduler_fault" {
  count          = var.rust_scheduler_alarm_topic_arn == null ? 0 : 1
  name           = "${local.name_prefix}-rust-scheduler-fault"
  log_group_name = aws_cloudwatch_log_group.web.name
  pattern        = "{ ($.component = \"ferry_scheduler\") && (($.phase = \"lost\") || ($.phase = \"failed\")) }"

  metric_transformation {
    name      = "SchedulerFault"
    namespace = "${local.name_prefix}/RustBackend"
    value     = "1"
  }
}

resource "aws_cloudwatch_metric_alarm" "rust_scheduler_fault" {
  count               = length(aws_cloudwatch_log_metric_filter.rust_scheduler_fault)
  alarm_name          = "${local.name_prefix}-rust-scheduler-fault"
  alarm_description   = "Scheduler terminal loss or failure; keep web probes independent and follow the cold ownership runbook."
  metric_name         = "SchedulerFault"
  namespace           = "${local.name_prefix}/RustBackend"
  statistic           = "Sum"
  period              = 60
  evaluation_periods  = 1
  threshold           = 1
  comparison_operator = "GreaterThanOrEqualToThreshold"
  treat_missing_data  = "notBreaching"
  alarm_actions       = [var.rust_scheduler_alarm_topic_arn]
}

resource "aws_ecs_task_definition" "detector" {
  family                   = "${local.name_prefix}-detector"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = var.detector_cpu
  memory                   = var.detector_memory
  execution_role_arn       = aws_iam_role.ecs_task_execution.arn
  task_role_arn            = aws_iam_role.ecs_task.arn

  runtime_platform {
    cpu_architecture        = "X86_64"
    operating_system_family = "LINUX"
  }

  container_definitions = jsonencode([
    {
      name      = "detector"
      image     = local.detector_image_uri
      essential = true
      portMappings = [
        {
          containerPort = var.detector_container_port
          hostPort      = var.detector_container_port
          protocol      = "tcp"
        }
      ]
      environment = [
        { name = "DETECTOR_MODEL", value = "/app/models/yolov8n.pt" },
        { name = "PORT", value = tostring(var.detector_container_port) }
      ]
      healthCheck = {
        command = [
          "CMD-SHELL",
          "python -c \"import urllib.request; urllib.request.urlopen('http://127.0.0.1:${var.detector_container_port}/ready', timeout=5).read()\""
        ]
        interval    = 30
        retries     = 3
        startPeriod = 30
        timeout     = 10
      }
      logConfiguration = {
        logDriver = "awslogs"
        options = {
          awslogs-group         = aws_cloudwatch_log_group.detector.name
          awslogs-region        = var.aws_region
          awslogs-stream-prefix = "ecs"
        }
      }
    }
  ])
}

resource "aws_ecs_service" "web" {
  name            = "${local.name_prefix}-web"
  cluster         = aws_ecs_cluster.app.id
  task_definition = aws_ecs_task_definition.web.arn
  desired_count   = var.web_desired_count
  launch_type     = "FARGATE"

  # prevent ecs from launching a second rust task during an approved revision change
  deployment_minimum_healthy_percent = var.enable_rust_candidate_readiness ? 0 : 100
  deployment_maximum_percent         = var.enable_rust_candidate_readiness ? 100 : 200

  # alb-only grace
  health_check_grace_period_seconds = var.enable_public_alb ? 60 : null

  deployment_circuit_breaker {
    enable   = true
    rollback = false
  }

  # optional service attachment
  dynamic "load_balancer" {
    for_each = var.enable_public_alb ? [1] : []

    content {
      target_group_arn = aws_lb_target_group.web[0].arn
      container_name   = "web"
      container_port   = var.container_port
    }
  }

  network_configuration {
    assign_public_ip = true
    security_groups  = [aws_security_group.web.id]
    subnets          = aws_subnet.public[*].id
  }

  lifecycle {
    ignore_changes = [task_definition]
  }
}

resource "aws_ecs_service" "detector" {
  name            = "${local.name_prefix}-detector"
  cluster         = aws_ecs_cluster.app.id
  task_definition = aws_ecs_task_definition.detector.arn
  desired_count   = var.detector_desired_count
  launch_type     = "FARGATE"

  network_configuration {
    assign_public_ip = true
    security_groups  = [aws_security_group.detector.id]
    subnets          = aws_subnet.public[*].id
  }

  service_registries {
    registry_arn = aws_service_discovery_service.detector.arn
  }

  lifecycle {
    ignore_changes = [task_definition]
  }
}

resource "aws_db_subnet_group" "app" {
  name       = local.name_prefix
  subnet_ids = aws_subnet.private_db[*].id

  tags = {
    Name = local.name_prefix
  }
}

resource "random_password" "rds" {
  length           = 32
  special          = true
  override_special = "!#$%&*()-_=+[]{}<>:?"
}

resource "aws_db_parameter_group" "app" {
  name   = "${local.name_prefix}-postgres17"
  family = "postgres17"

  tags = {
    Name = "${local.name_prefix}-postgres17"
  }
}

resource "aws_db_instance" "app" {
  identifier = local.name_prefix

  allocated_storage     = var.rds_allocated_storage
  max_allocated_storage = var.rds_max_allocated_storage
  storage_type          = "gp3"
  storage_encrypted     = true

  engine         = "postgres"
  engine_version = var.rds_engine_version
  instance_class = var.rds_instance_class

  db_name  = var.rds_database_name
  username = var.rds_username
  password = random_password.rds.result

  backup_retention_period = var.rds_backup_retention_period
  backup_window           = "10:00-11:00"
  maintenance_window      = "sun:11:00-sun:12:00"

  db_subnet_group_name   = aws_db_subnet_group.app.name
  vpc_security_group_ids = [aws_security_group.rds.id]
  publicly_accessible    = false
  multi_az               = false

  deletion_protection       = var.rds_deletion_protection
  final_snapshot_identifier = var.rds_final_snapshot_identifier
  parameter_group_name      = aws_db_parameter_group.app.name
  skip_final_snapshot       = var.rds_skip_final_snapshot

  apply_immediately = false

  tags = {
    Name = local.name_prefix
  }
}

resource "aws_secretsmanager_secret" "database_url" {
  name        = "/${var.project}/${var.environment}/DATABASE_URL"
  description = "Generated PostgreSQL connection string for Ferry FYI ${var.environment}."
}

# remote tunnel token
resource "aws_secretsmanager_secret" "cloudflare_tunnel_token" {
  name        = "/${var.project}/${var.environment}/CLOUDFLARE_TUNNEL_TOKEN"
  description = "Remote-managed Cloudflare Tunnel token for Ferry FYI ${var.environment}."
}

resource "aws_secretsmanager_secret_version" "database_url" {
  secret_id = aws_secretsmanager_secret.database_url.id
  secret_string = format(
    "postgres://%s:%s@%s:%s/%s?sslmode=require&uselibpqcompat=true",
    var.rds_username,
    urlencode(random_password.rds.result),
    aws_db_instance.app.address,
    aws_db_instance.app.port,
    var.rds_database_name
  )
}

resource "aws_secretsmanager_secret" "app_config" {
  name        = "/${var.project}/${var.environment}/app-config"
  description = "Manual JSON secret for Ferry FYI ${var.environment} runtime keys."
}

resource "aws_secretsmanager_secret_version" "app_config_placeholder" {
  count = var.create_app_secret_placeholder_version ? 1 : 0

  secret_id     = aws_secretsmanager_secret.app_config.id
  secret_string = jsonencode({ for key in var.app_secret_keys : key => "REPLACE_ME" })

  lifecycle {
    ignore_changes = [secret_string]
  }
}

resource "aws_ssm_parameter" "base_url" {
  name        = "/${var.project}/${var.environment}/config/BASE_URL"
  description = "Canonical Ferry FYI base URL for ${var.environment}."
  type        = "String"
  value       = var.base_url
}

resource "aws_ssm_parameter" "ecr_repository_url" {
  name        = "/${var.project}/${var.environment}/deploy/ECR_REPOSITORY_URL"
  description = "ECR repository URL for Ferry FYI ${var.environment} image pushes."
  type        = "String"
  value       = aws_ecr_repository.app.repository_url
}

resource "aws_ssm_parameter" "detector_ecr_repository_url" {
  name        = "/${var.project}/${var.environment}/deploy/DETECTOR_ECR_REPOSITORY_URL"
  description = "ECR repository URL for Ferry FYI ${var.environment} detector image pushes."
  type        = "String"
  value       = aws_ecr_repository.detector.repository_url
}

resource "aws_ssm_parameter" "ecs_cluster_name" {
  name        = "/${var.project}/${var.environment}/deploy/ECS_CLUSTER_NAME"
  description = "ECS cluster name for Ferry FYI ${var.environment} deployments."
  type        = "String"
  value       = aws_ecs_cluster.app.name
}

resource "aws_ssm_parameter" "web_service_name" {
  name        = "/${var.project}/${var.environment}/deploy/WEB_SERVICE_NAME"
  description = "ECS web service name for Ferry FYI ${var.environment} deployments."
  type        = "String"
  value       = aws_ecs_service.web.name
}

resource "aws_ssm_parameter" "detector_service_name" {
  name        = "/${var.project}/${var.environment}/deploy/DETECTOR_SERVICE_NAME"
  description = "ECS detector service name for Ferry FYI ${var.environment} deployments."
  type        = "String"
  value       = aws_ecs_service.detector.name
}
