output "alb_dns_name" {
  description = "The load balancer's own name: the API's host is a CNAME, or an alias, to it"
  value       = module.alb.dns_name
}

output "certificate_validation_records" {
  description = "The DNS records the owner adds so that ACM issues the API's certificate"
  value       = module.alb.certificate_validation_records
}

output "ecs_cluster" {
  description = "The ECS cluster of the services and the one-off tasks"
  value       = aws_ecs_cluster.this.name
}

output "public_subnet_ids" {
  description = "The subnets a one-off task runs in"
  value       = module.network.public_subnet_ids
}

output "oneoff_security_group_id" {
  description = "The security group of a one-off task, migrate or roles"
  value       = module.network.security_group_ids.oneoff
}

# What `aws ecs run-task --network-configuration` takes, and the deploy reads from the GitHub
# environment staging's variable ONEOFF_NETWORK_CONFIGURATION to run the migrate task. A public
# address, as the services have: with no NAT, the task reaches ECR and Secrets Manager through it.
output "oneoff_network_configuration" {
  description = "The network of a one-off task, as aws ecs run-task takes it"
  value = jsonencode({
    awsvpcConfiguration = {
      subnets        = module.network.public_subnet_ids
      securityGroups = [module.network.security_group_ids.oneoff]
      assignPublicIp = "ENABLED"
    }
  })
}

output "ecr_repository_urls" {
  description = "Where the deploy pushes each image, by repository"
  value       = module.ecr.urls
}

output "roles_task_family" {
  description = "The task the owner runs once to make the database's roles"
  value       = module.roles.family
}
