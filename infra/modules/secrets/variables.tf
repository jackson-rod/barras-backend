variable "prefix" {
  description = "What every secret's name starts with, followed by a slash"
  type        = string
}

variable "postgres" {
  description = "Where the database is, and the path of the root its certificate chains to, inside the images"
  type = object({
    address   = string
    port      = number
    database  = string
    root_cert = string
  })
}

variable "valkey_url" {
  description = "API_VALKEY_URL"
  type        = string
  sensitive   = true
}
