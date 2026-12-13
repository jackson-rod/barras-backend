output "family" {
  description = "The task definition's family"
  value       = aws_ecs_task_definition.this.family
}

output "task_definition_arn" {
  description = "The revision OpenTofu registered"
  value       = aws_ecs_task_definition.this.arn
}
