output "urls" {
  description = "Each repository's URL, by its name"
  value       = { for name, repository in aws_ecr_repository.this : name => repository.repository_url }
}
