output "vpc_id" {
  description = "The VPC"
  value       = aws_vpc.this.id
}

output "public_subnet_ids" {
  description = "The subnets of the load balancer and the tasks"
  value       = aws_subnet.public[*].id
}

output "private_subnet_ids" {
  description = "The subnets of Postgres and Valkey"
  value       = aws_subnet.private[*].id
}

output "security_group_ids" {
  description = "Each group, by what it guards: alb, api, ingest, oneoff, postgres, valkey"
  value = {
    alb      = aws_security_group.alb.id
    api      = aws_security_group.api.id
    ingest   = aws_security_group.ingest.id
    oneoff   = aws_security_group.oneoff.id
    postgres = aws_security_group.postgres.id
    valkey   = aws_security_group.valkey.id
  }
}
