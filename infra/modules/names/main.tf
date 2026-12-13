# The names of an environment's resources, in one place. `bootstrap/` names them in the deploy
# role's policy and `staging/` gives them, so neither root reads the other's outputs (BAR-12 spec
# §3.10). Production will take the same module with its own environment.

variable "environment" {
  description = "The environment the names belong to: staging or production"
  type        = string

  validation {
    condition     = contains(["staging", "production"], var.environment)
    error_message = "The environment is staging or production."
  }
}

locals {
  prefix = "barras-${var.environment}"
}

output "prefix" {
  description = "What every name of the environment starts with"
  value       = local.prefix
}

output "ecs_cluster" {
  description = "The ECS cluster that runs every task of the environment"
  value       = local.prefix
}

output "services" {
  description = "The ECS service of each binary, which is also its task definition's family and its ECR repository"
  value = {
    api    = "${local.prefix}-api"
    ingest = "${local.prefix}-ingest"
  }
}

output "migrate_family" {
  description = "The task definition of the deploy's migrate task, which runs the api image"
  value       = "${local.prefix}-migrate"
}

output "roles_family" {
  description = "The task definition of the one-off task that creates the database roles"
  value       = "${local.prefix}-roles"
}

output "execution_role" {
  description = "The role ECS uses to pull the images and read the secrets of the api, ingest and migrate tasks"
  value       = "${local.prefix}-execution"
}

output "task_roles" {
  description = "The role each binary's tasks run as"
  value = {
    api    = "${local.prefix}-api-task"
    ingest = "${local.prefix}-ingest-task"
  }
}
