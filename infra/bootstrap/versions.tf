terraform {
  required_version = "~> 1.13.11"

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "6.75.0"
    }
  }

  # The bucket is this root's own output, given at init once it exists:
  # `-backend-config="bucket=<state_bucket>"`. The first apply keeps the state on the owner's
  # machine, then moves it here (BAR-12 spec §10). No OpenTofu encryption: this state holds no
  # secret, and the key it would need is created by this root. The bucket's own encryption, under
  # that key, still covers it once it moves.
  backend "s3" {
    key          = "bootstrap/terraform.tfstate"
    region       = "us-east-1"
    use_lockfile = true
  }
}

locals {
  region = "us-east-1"
}

provider "aws" {
  region = local.region

  default_tags {
    tags = {
      Project   = "barras"
      ManagedBy = "opentofu"
      Root      = "bootstrap"
    }
  }
}

data "aws_caller_identity" "current" {}
