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

variable "access_token_kids" {
  description = "The kid of each key of API_ACCESS_TOKEN_KEYS, in its order: the first signs"
  type        = list(string)

  validation {
    condition = length(var.access_token_kids) > 0 && length(distinct(var.access_token_kids)) == length(var.access_token_kids) && alltrue([
      for kid in var.access_token_kids : can(regex("^[A-Za-z0-9._-]{1,64}$", kid))
    ])
    error_message = "At least one kid, none twice, each 1 to 64 characters of A-Z a-z 0-9 . _ -."
  }
}

variable "smtp_url" {
  description = "API_SMTP_URL and INGEST_SMTP_URL: the mail server, with its user and password"
  type        = string
  sensitive   = true
}

variable "expo_access_token" {
  description = "INGEST_EXPO_ACCESS_TOKEN: the access token of the Expo robot user that sends the push notifications"
  type        = string
  sensitive   = true
}
