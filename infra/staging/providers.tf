locals {
  region = "us-east-1"
}

provider "aws" {
  region = local.region

  default_tags {
    tags = {
      Project     = "barras"
      Environment = "staging"
      ManagedBy   = "opentofu"
      Root        = "staging"
    }
  }
}

data "aws_caller_identity" "current" {}
