output "arns" {
  description = "Each secret's ARN, by its name after the prefix"
  value       = { for key, secret in aws_secretsmanager_secret.this : key => secret.arn }
}

output "role_passwords_arn" {
  description = "The JSON object of the roles' passwords, keyed by role, which only the roles task reads"
  value       = aws_secretsmanager_secret.this["role-passwords"].arn
}
