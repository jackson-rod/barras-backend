variable "repository" {
  description = "The GitHub repository the deploy role trusts, as owner/name"
  type        = string

  validation {
    condition     = can(regex("^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$", var.repository))
    error_message = "The repository is owner/name, as GitHub writes it."
  }
}
