output "target_group_arn" {
  description = "The api service's target group, once the listener forwards to it"
  value       = aws_lb_listener.https.default_action[0].target_group_arn
}

output "dns_name" {
  description = "The load balancer's own name, which the API's host points to"
  value       = aws_lb.api.dns_name
}

output "certificate_validation_records" {
  description = "The DNS records that prove the host to ACM"
  value = [
    for option in aws_acm_certificate.api.domain_validation_options : {
      name  = option.resource_record_name
      type  = option.resource_record_type
      value = option.resource_record_value
    }
  ]
}
