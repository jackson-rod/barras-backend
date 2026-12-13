terraform {
  required_version = "~> 1.13.11"

  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "6.75.0"
    }
    random = {
      source  = "hashicorp/random"
      version = "3.9.1"
    }
    tls = {
      source  = "hashicorp/tls"
      version = "4.4.2"
    }
  }

  # The bucket is bootstrap's output, given at init: `-backend-config="bucket=<state_bucket>"`.
  backend "s3" {
    key          = "staging/terraform.tfstate"
    region       = "us-east-1"
    use_lockfile = true
  }

  # The state holds the generated passwords (spec §3.8), so OpenTofu encrypts it, and every plan
  # file, under bootstrap's KMS key before it leaves this machine, and refuses to read or write
  # either unencrypted.
  encryption {
    key_provider "aws_kms" "state" {
      kms_key_id = "alias/barras-tofu-state"
      region     = "us-east-1"
      key_spec   = "AES_256"
    }

    method "aes_gcm" "state" {
      keys = key_provider.aws_kms.state
    }

    state {
      method   = method.aes_gcm.state
      enforced = true
    }

    plan {
      method   = method.aes_gcm.state
      enforced = true
    }
  }
}
