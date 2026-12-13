output "state_bucket" {
  description = "The bucket that keeps the state of every root: give it to `tofu init -backend-config`"
  value       = aws_s3_bucket.state.bucket
}

output "state_key_alias" {
  description = "The KMS key that encrypts the state, by the alias staging/ names"
  value       = aws_kms_alias.state.name
}

output "deploy_role_arn" {
  description = "The role the deploy of staging assumes: a variable of the GitHub environment staging"
  value       = aws_iam_role.deploy.arn
}
