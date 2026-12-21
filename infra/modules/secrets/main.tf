# The secrets the tasks read as variables (BAR-12 spec §3.8), and the passwords of the three
# database roles, which the roles task sets. They live in the state, which OpenTofu encrypts: the
# generated passwords and keys alike.

terraform {
  required_providers {
    aws = {
      source = "hashicorp/aws"
    }
    random = {
      source = "hashicorp/random"
    }
    tls = {
      source = "hashicorp/tls"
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

  # `<kid>:<base64 of the PKCS#8 DER>` for each key, in the order of the kids: the first signs, and
  # every one verifies (BAR-14 spec §3.4). The PEM's body is that base64, once its armour and its
  # line breaks are gone.
  access_token_keys = join(",", [
    for kid in var.access_token_kids : format("%s:%s", kid, join("", [
      for line in split("\n", trimspace(tls_private_key.access_token[kid].private_key_pem_pkcs8)) :
      line if !startswith(line, "-----")
    ]))
  ])

  values = {
    api-database-url    = local.database_urls.api
    ingest-database-url = local.database_urls.ingest
    owner-database-url  = local.database_urls.owner
    valkey-url          = var.valkey_url
    access-token-keys   = local.access_token_keys
    hmac-key            = random_bytes.hmac.base64
    retention-key       = random_bytes.retention.base64
    smtp-url            = var.smtp_url
    expo-access-token   = var.expo_access_token
    role-passwords = jsonencode({
      for key, role in local.roles : role => random_password.role[key].result
    })
  }
}

# One key per kid. A rotation takes three applies, each followed by a deploy: add the new kid
# second, move it first, then, 15 minutes later, remove the old one (BAR-14 spec §3.4).
resource "tls_private_key" "access_token" {
  for_each = toset(var.access_token_kids)

  algorithm = "ED25519"
}

# The key of the HMACs of the email addresses and the codes (BAR-14 spec §3.2).
resource "random_bytes" "hmac" {
  length = 32
}

# The key of the digests of the addresses whose consents are kept after their account is deleted
# (BAR-112 plan S9). It never changes: a new one would leave every digest kept matching no one. So
# no apply may replace it, and infra/README.md has the owner keep a copy apart from the database's
# backups.
resource "random_bytes" "retention" {
  length = 32

  lifecycle {
    prevent_destroy = true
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
