output "address" {
  description = "The instance's host name, which its certificate names"
  value       = aws_db_instance.this.address
}

output "port" {
  description = "The instance's port"
  value       = aws_db_instance.this.port
}

output "database" {
  description = "The database the binaries use"
  value       = aws_db_instance.this.db_name
}

output "master_secret_arn" {
  description = "The secret where RDS keeps the master's user name and password"
  value       = aws_db_instance.this.master_user_secret[0].secret_arn
}
