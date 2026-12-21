# The roles the tasks run with. Their names are fixed by ../modules/names, since bootstrap's deploy
# role may pass the execution role and the two task roles, and those alone.

locals {
  account = data.aws_caller_identity.current.account_id
}

# An execution role trusts ECS as AWS's guide for it shows, with no condition: that guide documents
# none for it.
data "aws_iam_policy_document" "ecs_execution_trust" {
  statement {
    actions = ["sts:AssumeRole"]

    principals {
      type        = "Service"
      identifiers = ["ecs-tasks.amazonaws.com"]
    }
  }
}

# A task role takes the condition AWS recommends for it, against the confused deputy: only on
# behalf of this account's tasks.
data "aws_iam_policy_document" "ecs_task_trust" {
  statement {
    actions = ["sts:AssumeRole"]

    principals {
      type        = "Service"
      identifiers = ["ecs-tasks.amazonaws.com"]
    }

    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.account]
    }
  }
}

# Pulls the images, writes the logs, and reads the secrets the services and the migrate task take
# as variables.
resource "aws_iam_role" "execution" {
  name               = module.names.execution_role
  assume_role_policy = data.aws_iam_policy_document.ecs_execution_trust.json
}

resource "aws_iam_role_policy_attachment" "execution" {
  role       = aws_iam_role.execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "execution_secrets" {
  statement {
    actions = ["secretsmanager:GetSecretValue"]
    resources = [
      module.secrets.arns["api-database-url"],
      module.secrets.arns["ingest-database-url"],
      module.secrets.arns["owner-database-url"],
      module.secrets.arns["valkey-url"],
      module.secrets.arns["access-token-keys"],
      module.secrets.arns["hmac-key"],
      module.secrets.arns["retention-key"],
      module.secrets.arns["smtp-url"],
      module.secrets.arns["expo-access-token"],
    ]
  }
}

resource "aws_iam_role_policy" "execution_secrets" {
  name   = "read-the-services-secrets"
  role   = aws_iam_role.execution.id
  policy = data.aws_iam_policy_document.execution_secrets.json
}

# The binaries call no AWS service themselves, so their roles allow nothing.
resource "aws_iam_role" "task" {
  for_each = module.names.task_roles

  name               = each.value
  assume_role_policy = data.aws_iam_policy_document.ecs_task_trust.json
}

# The roles task's own execution role, the one that reads the master's password: the deploy role
# cannot pass it, so only the owner runs that task.
resource "aws_iam_role" "roles_execution" {
  name               = "${local.prefix}-roles-execution"
  assume_role_policy = data.aws_iam_policy_document.ecs_execution_trust.json
}

resource "aws_iam_role_policy_attachment" "roles_execution" {
  role       = aws_iam_role.roles_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "roles_secrets" {
  statement {
    actions = ["secretsmanager:GetSecretValue"]
    resources = [
      module.postgres.master_secret_arn,
      module.secrets.role_passwords_arn,
    ]
  }
}

resource "aws_iam_role_policy" "roles_secrets" {
  name   = "read-the-roles-passwords"
  role   = aws_iam_role.roles_execution.id
  policy = data.aws_iam_policy_document.roles_secrets.json
}
