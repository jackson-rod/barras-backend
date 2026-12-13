variable "family" {
  description = "The task definition's family; also its log group's name and, with a service, the service's"
  type        = string
}

variable "image" {
  description = "The image of the task's one container, by repository and tag or digest"
  type        = string
}

variable "cpu" {
  description = "The task's CPU units: 256 is a quarter of a vCPU"
  type        = number
  default     = 256
}

variable "memory" {
  description = "The task's memory in MiB"
  type        = number
  default     = 512
}

variable "execution_role_arn" {
  description = "The role ECS uses to pull the image, read the secrets and write the logs"
  type        = string
}

variable "task_role_arn" {
  description = "The role the container's own calls to AWS use; null for none"
  type        = string
  default     = null
}

variable "entry_point" {
  description = "Replaces the image's ENTRYPOINT; null keeps it"
  type        = list(string)
  default     = null
}

variable "command" {
  description = "Replaces the image's CMD; null keeps it"
  type        = list(string)
  default     = null
}

variable "environment" {
  description = "The container's plain variables, by name"
  type        = map(string)
  default     = {}
}

variable "secrets" {
  description = "The container's variables read from Secrets Manager, by name: each value is a secret's ARN, or an ARN followed by `:<json key>::`"
  type        = map(string)
  default     = {}
}

variable "port" {
  description = "The container's port that a load balancer reaches; null for none"
  type        = number
  default     = null
}

variable "log_retention_days" {
  description = "How long CloudWatch keeps the container's logs"
  type        = number
  default     = 14
}

variable "service" {
  description = "The ECS service that keeps the task running; null for a one-off task, which only RunTask starts"
  type = object({
    cluster_arn        = string
    desired_count      = number
    subnet_ids         = list(string)
    security_group_ids = list(string)
    target_group_arn   = optional(string)
  })
  default = null
}
