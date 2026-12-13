# One task definition on Fargate, arm64, with one container that logs to CloudWatch; and, unless
# it is a one-off task, the service that runs it (BAR-12 spec §3.2, §3.12 to §3.14).

terraform {
  required_providers {
    aws = {
      source = "hashicorp/aws"
    }
  }
}

data "aws_region" "current" {}

locals {
  # The name the deploy finds the container by, the same in every family.
  container = "app"

  container_definition = {
    for key, value in {
      name       = local.container
      image      = var.image
      essential  = true
      entryPoint = var.entry_point
      command    = var.command
      environment = [
        for name in sort(keys(var.environment)) : { name = name, value = var.environment[name] }
      ]
      secrets = [
        for name in sort(keys(var.secrets)) : { name = name, valueFrom = var.secrets[name] }
      ]
      portMappings = var.port == null ? [] : [{ containerPort = var.port, protocol = "tcp" }]
      # Above the 10-second drain of either binary (ADR-0029, ADR-0035); then SIGKILL.
      stopTimeout = 30
      logConfiguration = {
        logDriver = "awslogs"
        options = {
          awslogs-group         = aws_cloudwatch_log_group.this.name
          awslogs-region        = data.aws_region.current.region
          awslogs-stream-prefix = "ecs"
        }
      }
    } : key => value if value != null
  }
}

resource "aws_cloudwatch_log_group" "this" {
  name              = "/ecs/${var.family}"
  retention_in_days = var.log_retention_days
}

resource "aws_ecs_task_definition" "this" {
  family                   = var.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = var.cpu
  memory                   = var.memory
  execution_role_arn       = var.execution_role_arn
  task_role_arn            = var.task_role_arn
  container_definitions    = jsonencode([local.container_definition])

  runtime_platform {
    operating_system_family = "LINUX"
    cpu_architecture        = "ARM64"
  }

  # A change registers a new revision and keeps the old one, which a rollback may still run.
  skip_destroy = true
}

resource "aws_ecs_service" "this" {
  count = var.service == null ? 0 : 1

  name             = var.family
  cluster          = var.service.cluster_arn
  task_definition  = aws_ecs_task_definition.this.arn
  desired_count    = var.service.desired_count
  launch_type      = "FARGATE"
  platform_version = "LATEST"

  # A new task starts before an old one stops, and a deployment whose tasks never become healthy
  # goes back to the last one that did.
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200

  deployment_circuit_breaker {
    enable   = true
    rollback = true
  }

  # The tasks sit in public subnets, with a public address for their outgoing traffic alone: their
  # security groups take nothing from outside the VPC (spec §3.3).
  network_configuration {
    subnets          = var.service.subnet_ids
    security_groups  = var.service.security_group_ids
    assign_public_ip = true
  }

  dynamic "load_balancer" {
    for_each = var.service.target_group_arn == null ? [] : [var.service.target_group_arn]

    content {
      target_group_arn = load_balancer.value
      container_name   = local.container
      container_port   = var.port
    }
  }

  health_check_grace_period_seconds = var.service.target_group_arn == null ? null : 30

  # The deploy registers each new revision and points the service at it; an apply must never put
  # the service back on the revision OpenTofu made. A revision an apply registers reaches the
  # service with the next deploy, which starts from the family's latest revision.
  lifecycle {
    ignore_changes = [task_definition]
  }
}
