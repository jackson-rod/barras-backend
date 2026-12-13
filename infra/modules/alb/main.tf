# The load balancer in front of barras-api (BAR-12 spec §3.4): TLS ends here, with a certificate
# of ACM. It speaks HTTP/2 to the app and HTTP/1.1 to the tasks, whose release build serves
# HTTP/1 alone (ADR-0030); websockets pass as HTTP/1.1 upgrades.

terraform {
  required_providers {
    aws = {
      source = "hashicorp/aws"
    }
  }
}

resource "aws_acm_certificate" "api" {
  domain_name       = var.host
  validation_method = "DNS"

  lifecycle {
    create_before_destroy = true
  }
}

# Waits until ACM has issued the certificate: the owner adds the records of
# `certificate_validation_records` wherever the domain's DNS lives.
resource "aws_acm_certificate_validation" "api" {
  certificate_arn = aws_acm_certificate.api.arn
}

resource "aws_lb" "api" {
  name               = var.name
  load_balancer_type = "application"
  internal           = false
  subnets            = var.subnet_ids
  security_groups    = [var.security_group_id]

  # The gateway pings every 25 seconds (ADR-0033), so a live websocket is never idle this long,
  # and its own 60-second silence rule closes a dead one first.
  idle_timeout = 120

  # A header whose name is not a valid token never reaches the API.
  drop_invalid_header_fields = true

  # Append, the default, written down: the API reads the client's address as the last entry of
  # X-Forwarded-For (API_PROXY_HOPS=1), so the load balancer must add its own and keep the rest.
  xff_header_processing_mode = "append"

  enable_http2 = true
}

resource "aws_lb_target_group" "api" {
  name             = var.name
  vpc_id           = var.vpc_id
  target_type      = "ip"
  protocol         = "HTTP"
  protocol_version = "HTTP1"
  port             = var.target_port

  # Above the 5 seconds a request has (ADR-0031).
  deregistration_delay = 10

  # Liveness, never readiness: readiness answers 503 while Postgres is down (ADR-0015), so a
  # database outage would have ECS replace every task at once (spec §3.12).
  health_check {
    path                = "/api/v1/health/live"
    protocol            = "HTTP"
    matcher             = "200"
    interval            = 15
    timeout             = 5
    healthy_threshold   = 2
    unhealthy_threshold = 3
  }
}

resource "aws_lb_listener" "https" {
  load_balancer_arn = aws_lb.api.arn
  port              = 443
  protocol          = "HTTPS"
  ssl_policy        = "ELBSecurityPolicy-TLS13-1-2-2021-06"
  certificate_arn   = aws_acm_certificate_validation.api.certificate_arn

  default_action {
    type             = "forward"
    target_group_arn = aws_lb_target_group.api.arn
  }
}

# Port 80 serves nothing but the way to 443.
resource "aws_lb_listener" "http" {
  load_balancer_arn = aws_lb.api.arn
  port              = 80
  protocol          = "HTTP"

  default_action {
    type = "redirect"

    redirect {
      protocol    = "HTTPS"
      port        = "443"
      status_code = "HTTP_301"
    }
  }
}
