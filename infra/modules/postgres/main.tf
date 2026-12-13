# RDS for PostgreSQL 18 (BAR-12 spec §3.6). The roles barras_owner, barras_api and barras_ingest
# are made by the roles task (../../staging/sql/roles.sql), never here: RDS keeps the master's
# password in Secrets Manager, and OpenTofu never knows it.
#
# The local-database guard of `barras-api seed` and `reset` reads a server setting that no
# deployed server sets; `just infra-check` fails when `infra/` names it.

terraform {
  required_providers {
    aws = {
      source = "hashicorp/aws"
    }
  }
}

resource "aws_db_subnet_group" "this" {
  name       = var.name
  subnet_ids = var.subnet_ids
}

# Both set here, whatever the family's defaults are (spec §3.6). RDS accepts pending-reboot for
# every parameter, and a new instance starts with them in force.
resource "aws_db_parameter_group" "this" {
  name   = var.name
  family = "postgres18"

  # The server refuses every connection without TLS.
  parameter {
    name         = "rds.force_ssl"
    value        = "1"
    apply_method = "pending-reboot"
  }

  # No password is stored, or sent, as MD5.
  parameter {
    name         = "password_encryption"
    value        = "scram-sha-256"
    apply_method = "pending-reboot"
  }
}

resource "aws_db_instance" "this" {
  identifier     = var.name
  engine         = "postgres"
  engine_version = "18"
  instance_class = "db.t4g.micro"

  # Minor versions only, in the maintenance window; a major one is a decision.
  auto_minor_version_upgrade  = true
  allow_major_version_upgrade = false

  allocated_storage = 20
  storage_type      = "gp3"
  storage_encrypted = true

  db_name                     = "barras"
  username                    = "barras_master"
  manage_master_user_password = true

  db_subnet_group_name   = aws_db_subnet_group.this.name
  vpc_security_group_ids = [var.security_group_id]
  publicly_accessible    = false
  multi_az               = false
  parameter_group_name   = aws_db_parameter_group.this.name

  deletion_protection       = true
  backup_retention_period   = 7
  copy_tags_to_snapshot     = true
  skip_final_snapshot       = false
  final_snapshot_identifier = "${var.name}-final"
}
