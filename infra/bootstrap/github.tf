# GitHub's OIDC provider, and the role that the deploy of staging assumes (BAR-12 spec §3.10,
# §3.11). The role can push the two images, register the task definitions, run the migrate task,
# update the two services and read their state: nothing that creates or deletes infrastructure.

resource "aws_iam_openid_connect_provider" "github" {
  url            = "https://token.actions.githubusercontent.com"
  client_id_list = ["sts.amazonaws.com"]
}

# Staging's resources, by the names that staging/ gives them.
module "staging" {
  source      = "../modules/names"
  environment = "staging"
}

locals {
  account     = data.aws_caller_identity.current.account_id
  ecs         = "arn:aws:ecs:${local.region}:${local.account}"
  cluster_arn = "${local.ecs}:cluster/${module.staging.ecs_cluster}"
  families    = concat(values(module.staging.services), [module.staging.migrate_family])
  passed_roles = concat(
    [module.staging.execution_role],
    values(module.staging.task_roles),
  )
}

# Only a job of deploy-staging.yml, as develop holds it, that runs in the repository's environment
# `staging` gets a token with this subject: never a pull request, a fork, another branch or another
# workflow. The environment's branch rule is a setting outside this code, so the subject names the
# workflow and its branch too. GitHub writes that subject only once the repository's OIDC template
# includes `repo`, `context` and `job_workflow_ref` (infra/README.md, step 7); until then, no token
# matches and the role refuses every one.
data "aws_iam_policy_document" "deploy_trust" {
  statement {
    actions = ["sts:AssumeRoleWithWebIdentity"]

    principals {
      type        = "Federated"
      identifiers = [aws_iam_openid_connect_provider.github.arn]
    }

    condition {
      test     = "StringEquals"
      variable = "token.actions.githubusercontent.com:aud"
      values   = ["sts.amazonaws.com"]
    }

    condition {
      test     = "StringEquals"
      variable = "token.actions.githubusercontent.com:sub"
      values = [
        "repo:${var.repository}:environment:staging:job_workflow_ref:${var.repository}/.github/workflows/deploy-staging.yml@refs/heads/develop",
      ]
    }
  }
}

resource "aws_iam_role" "deploy" {
  name               = "${module.staging.prefix}-deploy"
  description        = "Deploys staging from GitHub Actions"
  assume_role_policy = data.aws_iam_policy_document.deploy_trust.json
}

data "aws_iam_policy_document" "deploy" {
  statement {
    sid       = "RegisterTaskDefinitions"
    actions   = ["ecs:RegisterTaskDefinition"]
    resources = [for family in local.families : "${local.ecs}:task-definition/${family}:*"]
  }

  # DescribeTaskDefinition and GetAuthorizationToken take no resource, so they can name none.
  statement {
    sid       = "ReadTaskDefinitionsAndLogInToEcr"
    actions   = ["ecs:DescribeTaskDefinition", "ecr:GetAuthorizationToken"]
    resources = ["*"]
  }

  statement {
    sid       = "RunTheMigrateTask"
    actions   = ["ecs:RunTask"]
    resources = ["${local.ecs}:task-definition/${module.staging.migrate_family}:*"]

    condition {
      test     = "ArnEquals"
      variable = "ecs:cluster"
      values   = [local.cluster_arn]
    }
  }

  statement {
    sid       = "ReadTasks"
    actions   = ["ecs:DescribeTasks"]
    resources = ["${local.ecs}:task/${module.staging.ecs_cluster}/*"]
  }

  statement {
    sid     = "UpdateServices"
    actions = ["ecs:DescribeServices", "ecs:UpdateService"]
    resources = [
      for service in values(module.staging.services) :
      "${local.ecs}:service/${module.staging.ecs_cluster}/${service}"
    ]
  }

  statement {
    sid = "PushAndReadImages"
    actions = [
      "ecr:BatchCheckLayerAvailability",
      "ecr:BatchGetImage",
      "ecr:CompleteLayerUpload",
      "ecr:DescribeImages",
      "ecr:GetDownloadUrlForLayer",
      "ecr:InitiateLayerUpload",
      "ecr:PutImage",
      "ecr:UploadLayerPart",
    ]
    resources = [
      for repository in values(module.staging.services) :
      "arn:aws:ecr:${local.region}:${local.account}:repository/${repository}"
    ]
  }

  # The roles task's execution role is not among these: it reads the master password, and only
  # the owner runs that task.
  statement {
    sid       = "PassTheTaskRoles"
    actions   = ["iam:PassRole"]
    resources = [for role in local.passed_roles : "arn:aws:iam::${local.account}:role/${role}"]

    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
}

resource "aws_iam_role_policy" "deploy" {
  name   = "deploy-staging"
  role   = aws_iam_role.deploy.id
  policy = data.aws_iam_policy_document.deploy.json
}
