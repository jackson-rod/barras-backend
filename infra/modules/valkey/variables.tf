variable "name" {
  description = "The replication group's identifier, and what its other resources are named after"
  type        = string
}

variable "subnet_ids" {
  description = "The private subnets the node may sit in"
  type        = list(string)
}

variable "security_group_id" {
  description = "The node's security group"
  type        = string
}
