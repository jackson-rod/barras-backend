# The secrets the tasks read as variables (BAR-12 spec §3.8), and the passwords of the three
# database roles, which the roles task sets. They live in the state, which OpenTofu encrypts.

terraform {
  required_providers {
    aws = {
      source = "hashicorp/aws"
    }
    random = {
      source = "hashicorp/random"
    }
  }
}

locals {
  roles = {
    owner  = "barras_owner"
    api    = "barras_api"
    ingest = "barras_ingest"
  }

  # The two parameters the adapter accepts, both or neither (ADR-0036): verify the server, its name
  # included, against the system's roots and the RDS root the image carries.
  tls = "sslmode=verify-full&sslrootcert=${var.postgres.root_cert}"

  database_urls = {
    for key, role in local.roles : key => format(
      "postgres://%s:%s@%s:%d/%s?%s",
      role,
      random_password.role[key].result,
      var.postgres.address,
      var.postgres.port,
      var.postgres.database,
      local.tls,
    )
  }

  values = {
    api-database-url    = local.database_urls.api
    ingest-database-url = local.database_urls.ingest
    owner-database-url  = local.database_urls.owner
    valkey-url          = var.valkey_url
    role-passwords = jsonencode({
      for key, role in local.roles : role => random_password.role[key].result
    })
  }
}

# Letters and digits alone, so that a URL carries them unescaped.
resource "random_password" "role" {
  for_each = local.roles

  length  = 32
  special = false
}

resource "aws_secretsmanager_secret" "this" {
  for_each = toset(keys(local.values))

  name                    = "${var.prefix}/${each.key}"
  recovery_window_in_days = 7
}

resource "aws_secretsmanager_secret_version" "this" {
  for_each = aws_secretsmanager_secret.this

  secret_id     = each.value.id
  secret_string = local.values[each.key]
}
