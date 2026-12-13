# One VPC across two zones (BAR-12 spec §3.3). The public subnets hold the load balancer and the
# tasks, each task with a public address for its outgoing traffic, so no NAT gateway is needed.
# The private subnets hold Postgres and Valkey, and route nowhere outside the VPC.

terraform {
  required_providers {
    aws = {
      source = "hashicorp/aws"
    }
  }
}

data "aws_availability_zones" "available" {
  state = "available"

  # Zones alone: no Local Zone or Wavelength Zone, which an account opts into.
  filter {
    name   = "opt-in-status"
    values = ["opt-in-not-required"]
  }
}

locals {
  zones = slice(sort(data.aws_availability_zones.available.names), 0, 2)
}

resource "aws_vpc" "this" {
  cidr_block           = var.cidr
  enable_dns_support   = true
  enable_dns_hostnames = true

  tags = {
    Name = var.name
  }
}

resource "aws_internet_gateway" "this" {
  vpc_id = aws_vpc.this.id

  tags = {
    Name = var.name
  }
}

resource "aws_subnet" "public" {
  count = length(local.zones)

  vpc_id            = aws_vpc.this.id
  availability_zone = local.zones[count.index]
  cidr_block        = cidrsubnet(var.cidr, 8, count.index)

  tags = {
    Name = "${var.name}-public-${local.zones[count.index]}"
  }
}

resource "aws_subnet" "private" {
  count = length(local.zones)

  vpc_id            = aws_vpc.this.id
  availability_zone = local.zones[count.index]
  cidr_block        = cidrsubnet(var.cidr, 8, 10 + count.index)

  tags = {
    Name = "${var.name}-private-${local.zones[count.index]}"
  }
}

resource "aws_route_table" "public" {
  vpc_id = aws_vpc.this.id

  route {
    cidr_block = "0.0.0.0/0"
    gateway_id = aws_internet_gateway.this.id
  }

  tags = {
    Name = "${var.name}-public"
  }
}

resource "aws_route_table_association" "public" {
  count = length(aws_subnet.public)

  subnet_id      = aws_subnet.public[count.index].id
  route_table_id = aws_route_table.public.id
}

# No route beyond the VPC's own.
resource "aws_route_table" "private" {
  vpc_id = aws_vpc.this.id

  tags = {
    Name = "${var.name}-private"
  }
}

resource "aws_route_table_association" "private" {
  count = length(aws_subnet.private)

  subnet_id      = aws_subnet.private[count.index].id
  route_table_id = aws_route_table.private.id
}

# The security groups. A group OpenTofu creates has no rule, not even AWS's default egress, until
# one of the rules below names it.

resource "aws_security_group" "alb" {
  name        = "${var.name}-alb"
  description = "The load balancer: 443 and 80 from anywhere, out to the api tasks alone"
  vpc_id      = aws_vpc.this.id
}

resource "aws_security_group" "api" {
  name        = "${var.name}-api"
  description = "barras-api tasks: the load balancer alone, on the public port"
  vpc_id      = aws_vpc.this.id
}

resource "aws_security_group" "ingest" {
  name        = "${var.name}-ingest"
  description = "barras-ingest tasks: nothing in"
  vpc_id      = aws_vpc.this.id
}

resource "aws_security_group" "oneoff" {
  name        = "${var.name}-oneoff"
  description = "The one-off tasks, migrate and roles: nothing in"
  vpc_id      = aws_vpc.this.id
}

resource "aws_security_group" "postgres" {
  name        = "${var.name}-postgres"
  description = "Postgres: the tasks of the two services and the one-off tasks alone"
  vpc_id      = aws_vpc.this.id
}

resource "aws_security_group" "valkey" {
  name        = "${var.name}-valkey"
  description = "Valkey: the tasks of the two services alone"
  vpc_id      = aws_vpc.this.id
}

resource "aws_vpc_security_group_ingress_rule" "alb" {
  for_each = { https = 443, http = 80 }

  security_group_id = aws_security_group.alb.id
  description       = "${upper(each.key)} from anywhere"
  ip_protocol       = "tcp"
  from_port         = each.value
  to_port           = each.value
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_vpc_security_group_egress_rule" "alb_to_api" {
  security_group_id            = aws_security_group.alb.id
  description                  = "To the api tasks"
  ip_protocol                  = "tcp"
  from_port                    = var.api_port
  to_port                      = var.api_port
  referenced_security_group_id = aws_security_group.api.id
}

# The load balancer's group alone, never an address range: so every request reaches the api with
# the load balancer's own entry last in X-Forwarded-For, which API_PROXY_HOPS=1 reads (spec §3.5).
resource "aws_vpc_security_group_ingress_rule" "api_from_alb" {
  security_group_id            = aws_security_group.api.id
  description                  = "From the load balancer"
  ip_protocol                  = "tcp"
  from_port                    = var.api_port
  to_port                      = var.api_port
  referenced_security_group_id = aws_security_group.alb.id
}

# The tasks' traffic out is open: ECR, Secrets Manager, CloudWatch Logs and the outside sources
# listen on ports of their own, and the tasks take no traffic in that they did not open.
resource "aws_vpc_security_group_egress_rule" "tasks" {
  for_each = {
    api    = aws_security_group.api.id
    ingest = aws_security_group.ingest.id
    oneoff = aws_security_group.oneoff.id
  }

  security_group_id = each.value
  description       = "Anywhere"
  ip_protocol       = "-1"
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_vpc_security_group_ingress_rule" "postgres" {
  for_each = {
    api    = aws_security_group.api.id
    ingest = aws_security_group.ingest.id
    oneoff = aws_security_group.oneoff.id
  }

  security_group_id            = aws_security_group.postgres.id
  description                  = "From the ${each.key} tasks"
  ip_protocol                  = "tcp"
  from_port                    = 5432
  to_port                      = 5432
  referenced_security_group_id = each.value
}

resource "aws_vpc_security_group_ingress_rule" "valkey" {
  for_each = {
    api    = aws_security_group.api.id
    ingest = aws_security_group.ingest.id
  }

  security_group_id            = aws_security_group.valkey.id
  description                  = "From the ${each.key} tasks"
  ip_protocol                  = "tcp"
  from_port                    = 6379
  to_port                      = 6379
  referenced_security_group_id = each.value
}
