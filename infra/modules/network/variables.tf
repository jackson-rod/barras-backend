variable "name" {
  description = "What the network's resources are named after"
  type        = string
}

variable "cidr" {
  description = "The VPC's IPv4 range, a /16: each subnet takes a /24 of it"
  type        = string
}

variable "api_port" {
  description = "The port of barras-api's public listener, API_BIND_ADDR's"
  type        = number
}
