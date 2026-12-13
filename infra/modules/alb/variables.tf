variable "name" {
  description = "What the load balancer's resources are named after"
  type        = string
}

variable "host" {
  description = "The API's host name: the certificate names it, and the app reaches the API at it"
  type        = string
}

variable "vpc_id" {
  description = "The VPC of the targets"
  type        = string
}

variable "subnet_ids" {
  description = "The public subnets the load balancer sits in, one per zone"
  type        = list(string)
}

variable "security_group_id" {
  description = "The load balancer's security group"
  type        = string
}

variable "target_port" {
  description = "The port of barras-api's public listener, API_BIND_ADDR's"
  type        = number
}
