variable "repositories" {
  description = "The repositories' names, one per image"
  type        = set(string)
}

variable "images_kept" {
  description = "How many images each repository keeps, the newest"
  type        = number
  default     = 30
}
