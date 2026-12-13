variable "name" {
  description = "The instance's identifier, and what its other resources are named after"
  type        = string
}

variable "subnet_ids" {
  description = "The private subnets the instance may sit in"
  type        = list(string)
}

variable "security_group_id" {
  description = "The instance's security group"
  type        = string
}
