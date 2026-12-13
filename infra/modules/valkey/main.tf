# ElastiCache for Valkey 9, one node with cluster mode off: the rate limiter's script needs every
# key on one node (ADR-0032; BAR-12 spec §3.7).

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
  user = "barras"
  port = 6379
}

# Letters and digits alone, so that the URL carries it unescaped (spec §3.8).
resource "random_password" "user" {
  length  = 32
  special = false
}

# Every command but the dangerous ones, on the keys and channels under `barras:` alone
# (BAR-5 spec §7).
resource "aws_elasticache_user" "barras" {
  user_id       = var.name
  user_name     = local.user
  engine        = "valkey"
  access_string = "on ~barras:* &barras:* +@all -@dangerous"

  authentication_mode {
    type      = "password"
    passwords = [random_password.user.result]
  }
}

# A Valkey group needs no user named `default`; once attached, no connection can act as it.
resource "aws_elasticache_user_group" "this" {
  user_group_id = var.name
  engine        = "valkey"
  user_ids      = [aws_elasticache_user.barras.user_id]
}

resource "aws_elasticache_subnet_group" "this" {
  name       = var.name
  subnet_ids = var.subnet_ids
}

resource "aws_elasticache_replication_group" "this" {
  replication_group_id = var.name
  description          = "Live ticks, latest quotes, the replay buffer and the rate limits"

  engine                     = "valkey"
  engine_version             = "9.1"
  parameter_group_name       = "default.valkey9"
  auto_minor_version_upgrade = true
  node_type                  = "cache.t4g.micro"
  port                       = local.port

  cluster_mode               = "disabled"
  num_cache_clusters         = 1
  automatic_failover_enabled = false
  multi_az_enabled           = false

  subnet_group_name  = aws_elasticache_subnet_group.this.name
  security_group_ids = [var.security_group_id]

  at_rest_encryption_enabled = true
  transit_encryption_enabled = true
  transit_encryption_mode    = "required"
  user_group_ids             = [aws_elasticache_user_group.this.user_group_id]
}
