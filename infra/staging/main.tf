# Staging (BAR-12 spec §3.2 to §3.14). The owner applies it, never CI (spec §3.10); the deploy
# then registers each new revision of the task definitions and runs it.

module "names" {
  source      = "../modules/names"
  environment = "staging"
}

locals {
  prefix   = module.names.prefix
  api_port = 8080

  # Where the images carry the root of RDS's certificates (spec §3.6).
  rds_root_cert = "/etc/barras/rds-global-bundle.pem"

  images = {
    for binary, repository in module.names.services :
    binary => "${module.ecr.urls[repository]}:${var.image_tag}"
  }
}

module "network" {
  source   = "../modules/network"
  name     = local.prefix
  cidr     = "10.20.0.0/16"
  api_port = local.api_port
}

module "alb" {
  source            = "../modules/alb"
  name              = local.prefix
  host              = var.api_host
  vpc_id            = module.network.vpc_id
  subnet_ids        = module.network.public_subnet_ids
  security_group_id = module.network.security_group_ids.alb
  target_port       = local.api_port
}

module "postgres" {
  source            = "../modules/postgres"
  name              = local.prefix
  subnet_ids        = module.network.private_subnet_ids
  security_group_id = module.network.security_group_ids.postgres
}

module "valkey" {
  source            = "../modules/valkey"
  name              = local.prefix
  subnet_ids        = module.network.private_subnet_ids
  security_group_id = module.network.security_group_ids.valkey
}

module "secrets" {
  source = "../modules/secrets"
  prefix = local.prefix
  postgres = {
    address   = module.postgres.address
    port      = module.postgres.port
    database  = module.postgres.database
    root_cert = local.rds_root_cert
  }
  valkey_url = module.valkey.url
  # The first kid signs; a rotation adds one second, then moves it first (BAR-14 spec §3.4).
  access_token_kids = ["staging-1"]
  smtp_url          = var.smtp_url
  expo_access_token = var.expo_access_token
}

module "ecr" {
  source       = "../modules/ecr"
  repositories = toset(values(module.names.services))
}

resource "aws_ecs_cluster" "this" {
  name = module.names.ecs_cluster
}

# One pool of 10, since the read URL is the primary's, and 4 for ingest: with a second task of
# each during a deploy, 28 connections, well under what a db.t4g.micro allows (plan, task 7).
module "api" {
  source             = "../modules/ecs_service"
  family             = module.names.services.api
  image              = local.images.api
  execution_role_arn = aws_iam_role.execution.arn
  task_role_arn      = aws_iam_role.task["api"].arn
  port               = local.api_port

  environment = {
    APP_ENV                = "staging"
    LOG_LEVEL              = "info"
    API_BIND_ADDR          = "0.0.0.0:${local.api_port}"
    API_INTERNAL_BIND_ADDR = "0.0.0.0:9080"
    API_DATABASE_POOL_SIZE = "10"
    # The load balancer alone reaches the tasks, and appends to X-Forwarded-For (spec §3.5).
    API_PROXY_HOPS       = "1"
    API_EMAIL_FROM       = var.email_from
    API_APPLE_AUDIENCES  = var.apple_audiences
    API_GOOGLE_AUDIENCES = var.google_audiences
    # Where Apple and Google publish the keys of their ID tokens, the same in every environment.
    API_APPLE_KEYS_URL  = "https://appleid.apple.com/auth/keys"
    API_GOOGLE_KEYS_URL = "https://www.googleapis.com/oauth2/v3/certs"
    # Staging's passkeys are bound to the API's own host, which serves the association files (BAR-95 plan Q3).
    API_PASSKEY_RP_ID   = var.api_host
    API_PASSKEY_ORIGINS = "https://${var.api_host}"
    API_ANDROID_APPS    = var.android_apps
    API_APPLE_APP_IDS   = var.apple_app_ids
  }

  secrets = {
    API_DATABASE_URL      = module.secrets.arns["api-database-url"]
    API_DATABASE_READ_URL = module.secrets.arns["api-database-url"]
    API_VALKEY_URL        = module.secrets.arns["valkey-url"]
    API_ACCESS_TOKEN_KEYS = module.secrets.arns["access-token-keys"]
    API_HMAC_KEY          = module.secrets.arns["hmac-key"]
    API_SMTP_URL          = module.secrets.arns["smtp-url"]
    API_RETENTION_KEY     = module.secrets.arns["retention-key"]
  }

  service = {
    cluster_arn        = aws_ecs_cluster.this.arn
    desired_count      = var.desired_tasks
    subnet_ids         = module.network.public_subnet_ids
    security_group_ids = [module.network.security_group_ids.api]
    target_group_arn   = module.alb.target_group_arn
  }
}

module "ingest" {
  source             = "../modules/ecs_service"
  family             = module.names.services.ingest
  image              = local.images.ingest
  execution_role_arn = aws_iam_role.execution.arn
  task_role_arn      = aws_iam_role.task["ingest"].arn

  environment = {
    APP_ENV                   = "staging"
    LOG_LEVEL                 = "info"
    INGEST_INTERNAL_BIND_ADDR = "0.0.0.0:9081"
    INGEST_DATABASE_POOL_SIZE = "4"
    # Where the TRM and the dollar's pairs are published, the same in every environment (BAR-21 plan R8).
    INGEST_TRM_URL      = "https://www.datos.gov.co/resource/32sa-8pi3.json"
    INGEST_FX_PAIRS_URL = "https://open.er-api.com/v6/latest/USD"
    # The deletion's emails go from the same address and through the same server as the api's.
    INGEST_EMAIL_FROM = var.email_from
    # Expo's push service, the same in every environment; only `notify` reads it (BAR-31 plan R3, S13).
    INGEST_EXPO_PUSH_URL = "https://exp.host/--/api/v2/push/send"
  }

  secrets = {
    INGEST_DATABASE_URL      = module.secrets.arns["ingest-database-url"]
    INGEST_SMTP_URL          = module.secrets.arns["smtp-url"]
    INGEST_EXPO_ACCESS_TOKEN = module.secrets.arns["expo-access-token"]
  }

  service = {
    cluster_arn        = aws_ecs_cluster.this.arn
    desired_count      = var.desired_tasks
    subnet_ids         = module.network.public_subnet_ids
    security_group_ids = [module.network.security_group_ids.ingest]
  }
}

# The deploy's one-off task: the new api image applies the pending migrations as barras_owner, the
# only role that owns anything (spec §3.6, §3.11).
module "migrate" {
  source             = "../modules/ecs_service"
  family             = module.names.migrate_family
  image              = local.images.api
  execution_role_arn = aws_iam_role.execution.arn
  command            = ["migrate"]

  secrets = {
    API_DATABASE_URL = module.secrets.arns["owner-database-url"]
  }
}

# The owner's one-off task, run once after the first apply, again after the first migrate, and
# again whenever roles.sql changes: it makes the three roles, hands the database to barras_owner
# (spec §3.6), takes from barras_ingest its rights on the tables no job reads (BAR-112 plan S16),
# and takes from barras_api and barras_ingest their writes on the instrument catalog, which only
# the migrations write (BAR-33 plan).
#
# It runs psql from the Postgres image that compose.yaml names, pinned by its digest. That image
# does not carry RDS's root, and the bundle is larger than a task definition may be, so the
# connection is TLS with channel binding: SCRAM proves the server knows the master's password,
# bound to that TLS channel, before any statement is sent.
module "roles" {
  source             = "../modules/ecs_service"
  family             = module.names.roles_family
  image              = replace(yamldecode(file("${path.root}/../../compose.yaml")).services.postgres.image, "/:[^@]*@/", "@")
  execution_role_arn = aws_iam_role.roles_execution.arn
  entry_point        = ["sh", "-c"]
  command            = ["printf '%s\\n' \"$ROLES_SQL\" | psql --no-psqlrc --quiet"]

  environment = {
    ROLES_SQL         = file("${path.module}/sql/roles.sql")
    PGHOST            = module.postgres.address
    PGPORT            = tostring(module.postgres.port)
    PGDATABASE        = module.postgres.database
    PGSSLMODE         = "require"
    PGCHANNELBINDING  = "require"
    PGCONNECT_TIMEOUT = "10"
  }

  secrets = {
    PGUSER                 = "${module.postgres.master_secret_arn}:username::"
    PGPASSWORD             = "${module.postgres.master_secret_arn}:password::"
    BARRAS_OWNER_PASSWORD  = "${module.secrets.role_passwords_arn}:barras_owner::"
    BARRAS_API_PASSWORD    = "${module.secrets.role_passwords_arn}:barras_api::"
    BARRAS_INGEST_PASSWORD = "${module.secrets.role_passwords_arn}:barras_ingest::"
  }
}
