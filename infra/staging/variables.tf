variable "api_host" {
  description = "The API's host name, such as api.staging.<domain>: the certificate names it (spec §3.16)"
  type        = string

  validation {
    condition     = can(regex("^([a-z0-9]([a-z0-9-]*[a-z0-9])?\\.)+[a-z]{2,}$", var.api_host))
    error_message = "The host is a lower-case DNS name with at least two labels, without a scheme or a port."
  }
}

variable "image_tag" {
  description = "The commit whose images the first revision of each task definition runs; later revisions are the deploy's"
  type        = string

  validation {
    condition     = can(regex("^[0-9a-f]{40}$", var.image_tag))
    error_message = "The tag is a commit's full SHA, 40 lower-case hexadecimal digits."
  }
}

variable "desired_tasks" {
  description = "How many tasks each service runs: 0 until the images and the database roles exist"
  type        = number
  default     = 0

  validation {
    condition     = var.desired_tasks >= 0 && var.desired_tasks <= 2 && floor(var.desired_tasks) == var.desired_tasks
    error_message = "Each service runs 0, 1 or 2 tasks."
  }
}

variable "smtp_url" {
  description = "API_SMTP_URL and INGEST_SMTP_URL: the mail server with its credentials, Mailtrap's testing inbox for now (BAR-14 spec §5)"
  type        = string
  sensitive   = true

  validation {
    condition     = can(regex("^smtps?://", var.smtp_url))
    error_message = "The URL starts with smtps:// or smtp://; the binary checks the rest at start."
  }
}

variable "expo_access_token" {
  description = "INGEST_EXPO_ACCESS_TOKEN: the access token of the Expo robot user that sends the push notifications, with the least role that can send (BAR-31 plan S13)"
  type        = string
  sensitive   = true

  validation {
    condition     = can(regex("^[A-Za-z0-9._~+/-]+=*$", var.expo_access_token))
    error_message = "A bearer token: letters, digits and - . _ ~ + /, at least one, then any =."
  }
}

variable "email_from" {
  description = "API_EMAIL_FROM and INGEST_EMAIL_FROM: the address the emails are sent from, such as no-reply@<domain>"
  type        = string

  validation {
    condition     = can(regex("^[^@\\s]+@([a-z0-9]([a-z0-9-]*[a-z0-9])?\\.)+[a-z]{2,}$", var.email_from))
    error_message = "The address has no space and one @, before a lower-case DNS name with at least two labels."
  }
}

variable "apple_audiences" {
  description = "API_APPLE_AUDIENCES: the audiences an Apple ID token may name, the app's bundle id, separated by commas"
  type        = string

  validation {
    condition     = can(regex("^[A-Za-z0-9._-]{1,255}(,[A-Za-z0-9._-]{1,255})*$", var.apple_audiences))
    error_message = "One or more values separated by commas, each 1 to 255 characters of A-Z a-z 0-9 . _ -."
  }
}

variable "google_audiences" {
  description = "API_GOOGLE_AUDIENCES: the audiences a Google ID token may name, the app's OAuth client ids, separated by commas"
  type        = string

  validation {
    condition     = can(regex("^[A-Za-z0-9._-]{1,255}(,[A-Za-z0-9._-]{1,255})*$", var.google_audiences))
    error_message = "One or more values separated by commas, each 1 to 255 characters of A-Z a-z 0-9 . _ -."
  }
}

variable "apple_app_ids" {
  description = "API_APPLE_APP_IDS: the iOS apps that may use the passkeys, <team id>.<bundle id>, separated by commas"
  type        = string

  validation {
    condition     = can(regex("^[A-Z0-9]{10}\\.[A-Za-z0-9.-]{1,155}(,[A-Z0-9]{10}\\.[A-Za-z0-9.-]{1,155})*$", var.apple_app_ids))
    error_message = "One or more <team id>.<bundle id> separated by commas, the team id 10 characters of A-Z 0-9 and the bundle id 1 to 155 characters of A-Z a-z 0-9 . -."
  }
}

variable "android_apps" {
  description = "API_ANDROID_APPS: the Android apps that may use the passkeys, <package>@<SHA-256 of the signing certificate>, separated by commas"
  type        = string

  validation {
    # Each app on its own, so that the package's length is counted without the fingerprint.
    condition = alltrue([
      for app in split(",", var.android_apps) :
      can(regex("^[A-Za-z][A-Za-z0-9_]*(\\.[A-Za-z][A-Za-z0-9_]*)+@[0-9A-Fa-f]{2}(:[0-9A-Fa-f]{2}){31}$", app))
      && length(split("@", app)[0]) <= 255
    ])
    error_message = "One or more <package>@<fingerprint> separated by commas, the package two or more segments joined by ., each a letter then letters, digits or _, at most 255 characters, and the fingerprint 32 pairs of hex digits joined by :."
  }
}
