output "url" {
  description = "API_VALKEY_URL: TLS, verified against the system's roots, as the user `barras`"
  sensitive   = true
  value = format(
    "rediss://%s:%s@%s:%d",
    local.user,
    random_password.user.result,
    aws_elasticache_replication_group.this.primary_endpoint_address,
    local.port,
  )
}
