# Infrastructure

The AWS infrastructure of Barras, in OpenTofu ([ADR-0037](../docs/adr/0037-hosting-and-the-deploy.md)). This file is the owner's guide. It covers bringing staging up from an empty account, the rollback, and the RDS certificate bundle that both images carry.

- `bootstrap/`: once per AWS account. It holds the state bucket and its KMS key, GitHub's OIDC provider, and the deploy role `barras-staging-deploy`.
- `staging/`: the staging environment. `staging/sql/roles.sql` holds the database's roles.
- `modules/`: what the two roots share.
- `certs/`: the RDS certificate bundle.

The owner applies both roots, from their own machine; CI never does. The code names no domain and no account: each is a variable. `just infra-check` checks the format and validates both roots, with no account. `just verify` and CI run it, so run it before you commit a change here.

## Before you start

- **OpenTofu 1.13.11**, which `just setup` installs. You also need the AWS CLI v2, and Docker with Buildx.
- **A clean checkout of `develop`.** The first images are built from it, and tagged with its commit.
- **Commands run from the repository root.** Set the region once per shell:

  ```sh
  export AWS_REGION=us-east-1
  ```

- **Variables go through the shell, as `TF_VAR_` variables.** Never write them in a `.tfvars` file: git would track it, and `api_host` names the domain.

## Bring staging up

Take the steps in this order. Each one needs the one before it.

### 1. The account

1. Create the AWS account, and turn on MFA for its root user. After that step, do not use the root user.
2. In AWS Budgets, add a monthly cost budget that alerts by email. Staging costs about 80–100 USD a month, running all month (BAR-12 spec §3.1). So alert a little above that.
3. Give the AWS CLI an administrator login through IAM Identity Center (`aws configure sso`). Never use the root user's keys. Export its profile as `AWS_PROFILE` in the shells below.

### 2. `bootstrap/`, with its state kept locally first

The state bucket is made by this root, so its first apply keeps the state on your machine. A backend override does that.

- The override file takes precedence over the `backend "s3"` block of `versions.tf`.
- git ignores `*_override.tf`.
- `repository` is the GitHub repository, `owner/name`. The deploy role trusts a job of its workflow `deploy-staging.yml`, as `develop` holds it, in its environment `staging`, and nothing else (step 7).

```sh
cat > infra/bootstrap/backend_override.tf <<'EOF'
terraform {
  backend "local" {}
}
EOF
tofu -chdir=infra/bootstrap init
tofu -chdir=infra/bootstrap apply -var 'repository=<owner>/<name>'
```

Then move the state into its bucket:

```sh
bucket="$(tofu -chdir=infra/bootstrap output -raw state_bucket)"
rm infra/bootstrap/backend_override.tf
tofu -chdir=infra/bootstrap init -migrate-state -backend-config="bucket=$bucket"
```

1. Answer `yes` when OpenTofu offers to copy the state.
2. Check that `tofu -chdir=infra/bootstrap state list` still lists the resources.
3. Delete the local copies, `infra/bootstrap/terraform.tfstate` and `infra/bootstrap/terraform.tfstate.backup`.

A later apply of `bootstrap/` starts from `init -backend-config="bucket=<state_bucket>"`, and passes `repository` again.

### 3. The first images, pushed by hand

The image repositories are in `staging/`, and the task definitions name images that must exist. So a targeted apply makes the repositories first. It also requests the API's certificate, which takes time to validate.

```sh
export TF_VAR_api_host=api.staging.<domain>
export TF_VAR_image_tag="$(git rev-parse HEAD)"
export TF_VAR_email_from=no-reply@<domain>
export TF_VAR_apple_audiences=<bundle-id>
export TF_VAR_google_audiences=<ios-client-id>,<android-client-id>
export TF_VAR_apple_app_ids=0000000000.placeholder
export TF_VAR_android_apps=placeholder.app@00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00
read -rs TF_VAR_smtp_url && export TF_VAR_smtp_url
read -rs TF_VAR_expo_access_token && export TF_VAR_expo_access_token
tofu -chdir=infra/staging init -backend-config="bucket=$bucket"
tofu -chdir=infra/staging apply -target=module.ecr -target=module.alb.aws_acm_certificate.api
```

OpenTofu warns that a targeted apply is partial; that is expected. Every root variable is still required.

- `TF_VAR_email_from` is the address the emails come from, `API_EMAIL_FROM`.
- `TF_VAR_apple_audiences` is `API_APPLE_AUDIENCES`, the audiences an Apple ID token may name: the app's bundle id. `TF_VAR_google_audiences` is `API_GOOGLE_AUDIENCES`, those a Google ID token may name: the app's OAuth client ids, one for iOS and one for Android, from the Google Cloud console. Each is one or more values separated by commas. Where Apple and Google publish the keys of their ID tokens, `API_APPLE_KEYS_URL` and `API_GOOGLE_KEYS_URL`, is the same in every environment, so `main.tf` names both.
- `TF_VAR_apple_app_ids` is `API_APPLE_APP_IDS`, the iOS apps that may use the passkeys, each `<team id>.<bundle id>`; `TF_VAR_android_apps` is `API_ANDROID_APPS`, the Android apps, each `<package>@<fingerprint>`, the SHA-256 of the certificate that signs the app, 32 pairs of hex digits joined by `:`, a package signed by two certificates listed twice. Each is one or more values separated by commas. Until the apps exist, the placeholders above serve: no app can use a passkey then, and the API still starts. Once they do, the team id comes from the Apple Developer account and the fingerprint from the Play Console's app signing page. Staging's relying party is its own host, so `main.tf` sets `API_PASSKEY_RP_ID` to `TF_VAR_api_host` and `API_PASSKEY_ORIGINS` to `https://` on it.
- `TF_VAR_smtp_url` is `API_SMTP_URL`: Mailtrap's testing inbox, as `smtp://<user>:<password>@<host>:587`, with the host, the user and the password of its SMTP settings, the last two percent-encoded. `read -rs` takes it without echoing it or keeping it in the shell's history. It is `smtp://`, on which the binary requires STARTTLS: Mailtrap's inbox speaks STARTTLS on every port, 465 included, so `smtps://`, TLS from the first byte, fails there.
- `TF_VAR_expo_access_token` is `INGEST_EXPO_ACCESS_TOKEN`: the access token of a robot user of the Expo account that owns the app, made in that account's settings with the least role that can send push notifications, and nothing more, so that the token, leaked, sends notifications at most. Expo's push service asks for it once the project turns on its enhanced security for push notifications. `read -rs` takes it as it takes the SMTP URL. Where the service listens, `INGEST_EXPO_PUSH_URL`, is the same in every environment, so `main.tf` names it. The ingest service's task carries both, and only its command `notify` reads them (see "A test notification", below), so until the Expo account exists any value of a bearer token's characters will do, and the service starts with it.
- OpenTofu generates the signing key of the access tokens and the HMAC key into Secrets Manager, and keeps them in the encrypted state, as it does the database passwords.

Add the certificate's validation records where the domain's DNS lives:

```sh
certificate="$(aws acm list-certificates --certificate-statuses PENDING_VALIDATION \
  --query "CertificateSummaryList[?DomainName=='$TF_VAR_api_host'].CertificateArn" --output text)"
aws acm describe-certificate --certificate-arn "$certificate" \
  --query 'Certificate.DomainValidationOptions[].ResourceRecord'
```

Build and push both images for arm64, from the clean checkout whose commit is `TF_VAR_image_tag`. A tag never moves, since the repositories are immutable. So a wrong build stays under that commit: only push from a clean tree.

```sh
registry="$(aws sts get-caller-identity --query Account --output text).dkr.ecr.$AWS_REGION.amazonaws.com"
aws ecr get-login-password | docker login --username AWS --password-stdin "$registry"
for target in api ingest; do
  docker buildx build --platform linux/arm64 --provenance=false --target "$target" \
    --tag "$registry/barras-staging-$target:$TF_VAR_image_tag" --push .
done
```

### 4. `staging/`, with no task running

```sh
tofu -chdir=infra/staging apply
```

- `desired_tasks` is 0 by default, so both services start with no task.
- The apply waits until ACM has issued the certificate, which needs the records of step 3.
- Then point the API's host at the load balancer, with a CNAME, or an alias, to:

  ```sh
  tofu -chdir=infra/staging output -raw alb_dns_name
  ```

- The apply makes the retention key, the secret `barras-staging/retention-key`, once. It never changes: the consents kept of each account deleted are found by their address's digest under it, so a new key, or a lost one, leaves every one of them matching no one. No apply may replace it (`prevent_destroy`). Keep a copy apart from the database's backups, in a password manager, so that a restored database comes back with its key:

  ```sh
  aws secretsmanager get-secret-value --secret-id barras-staging/retention-key \
    --query SecretString --output text
  ```

### 5. The roles task, then the migrate task

1. The roles task makes `barras_owner`, `barras_api` and `barras_ingest`, and hands the database to `barras_owner`.
2. The migrate task then applies every migration, as `barras_owner`.
3. The roles task runs once more. Its first run came before the tables, so only this one takes from `barras_ingest` its rights on `barras.refresh_tokens` and `barras.passkeys`, which no job reads, and from `barras_api` and `barras_ingest` their writes on `barras.instruments` and `barras.instrument_aliases`, which only the migrations write, and from `barras_api` its writes on `barras.quotes_latest` and `barras.market_bars`, which only `barras-ingest` writes; both roles still read the four.

Each one runs once in the one-off tasks' network, and must exit 0:

```sh
run_once() {
  network="$(tofu -chdir=infra/staging output -raw oneoff_network_configuration)"
  task="$(aws ecs run-task --cluster barras-staging --task-definition "$1" --launch-type FARGATE \
    --network-configuration "$network" --query 'tasks[0].taskArn' --output text)"
  aws ecs wait tasks-stopped --cluster barras-staging --tasks "$task"
  aws ecs describe-tasks --cluster barras-staging --tasks "$task" \
    --query 'tasks[0].containers[0].[exitCode,reason]' --output text
}
run_once barras-staging-roles
run_once barras-staging-migrate
run_once barras-staging-roles
```

- Each prints its exit code first. Their logs are in `/ecs/barras-staging-roles` and `/ecs/barras-staging-migrate`, for example `aws logs tail /ecs/barras-staging-migrate`.
- Run the roles task again whenever `staging/sql/roles.sql` changes, after the apply that carries the change, and once the deploy's migrate has made any table the change names: the script revokes nothing on a table that does not exist yet.
- Only the owner can run it: the deploy role cannot pass its execution role.
- Its `ALTER ROLE … PASSWORD` statements carry each password as written, and Postgres logs a statement that fails, whole. So when the roles task fails, replace the three passwords before running it again: `tofu -chdir=infra/staging apply -replace='module.secrets.random_password.role["api"]'`, and the same for `ingest` and `owner`; then run the roles task, then the rollback (below) to the commit staging runs, so that the services start with the new ones. Never raise `log_statement` in the parameter group: it would log them on success too.

### 6. Start the services

```sh
export TF_VAR_desired_tasks=1
tofu -chdir=infra/staging apply
curl --silent "https://$TF_VAR_api_host/api/v1/health"
```

Once both tasks are up, readiness answers 200, with `ok` as its `data.status`.

From here on, every apply of `staging/` sets the eight variables of step 3 that stay the same from one apply to the next, `TF_VAR_api_host`, `TF_VAR_email_from`, `TF_VAR_apple_audiences`, `TF_VAR_google_audiences`, `TF_VAR_apple_app_ids`, `TF_VAR_android_apps`, `TF_VAR_smtp_url` and `TF_VAR_expo_access_token`, the last two again with `read -rs` in a new shell, and two more:

- `TF_VAR_desired_tasks=1`. The default, 0, scales both services to zero, which is also how to stop staging's Fargate cost while it is unused.
- `TF_VAR_image_tag`: the commit staging runs, whose images are in ECR.

An apply never moves a service to a revision. A revision it registers, with a new variable or secret, reaches the services at the next deploy. To roll it out at once, run the rollback (below) to the commit staging runs.

### 7. GitHub

1. In the repository's settings, create the environment `staging`. Limit its deployment branches to `develop`.
2. As the repository's admin, set its OIDC subject template, which has no page in the settings, through GitHub's REST API. The deploy role trusts this subject alone, so until it is set the deploy cannot take the role:

   ```sh
   curl --fail --request PUT \
     --header "Authorization: Bearer $GITHUB_TOKEN" \
     --header "Accept: application/vnd.github+json" \
     https://api.github.com/repos/OWNER/NAME/actions/oidc/customization/sub \
     --data '{"use_default":false,"include_claim_keys":["repo","context","job_workflow_ref"]}'
   ```

   A token then has the subject `repo:OWNER/NAME:environment:staging:job_workflow_ref:OWNER/NAME/.github/workflows/deploy-staging.yml@refs/heads/develop`, which names the workflow and its branch. So a job on another branch, or of another workflow, gets no role even when it names the environment.
3. Give the environment three variables:

   | Variable | Value |
   | --- | --- |
   | `DEPLOY_ROLE_ARN` | `tofu -chdir=infra/bootstrap output -raw deploy_role_arn` |
   | `API_HOST` | the value of `TF_VAR_api_host`, with no scheme or port |
   | `ONEOFF_NETWORK_CONFIGURATION` | `tofu -chdir=infra/staging output -raw oneoff_network_configuration` |

4. Set the repository variable `STAGING_DEPLOY` to `on`.

From then on, CI's job `deploy-staging` deploys every push to `develop` once its checks pass. Any other value of `STAGING_DEPLOY` stops the deploys.

### 8. The Binance probe

This is a throwaway task, made by hand and removed afterwards; OpenTofu does not describe it. It asks Binance for a price twice: on `api.binance.com`, then on the market-data-only host, `data-api.binance.vision`. It logs each status, and `000` when no answer came within 10 seconds. Its image is curl 8.24.0, named by its digest alone, as the roles task names its own. It reuses the services' execution role and `run_once` of step 5.

```sh
aws logs create-log-group --log-group-name /ecs/barras-staging-probe
aws logs put-retention-policy --log-group-name /ecs/barras-staging-probe --retention-in-days 1
execution="$(aws iam get-role --role-name barras-staging-execution --query Role.Arn --output text)"
probe="$(aws ecs register-task-definition --family barras-staging-probe \
  --requires-compatibilities FARGATE --network-mode awsvpc --cpu 256 --memory 512 \
  --runtime-platform cpuArchitecture=ARM64,operatingSystemFamily=LINUX \
  --execution-role-arn "$execution" \
  --container-definitions '[{
    "name": "app",
    "image": "curlimages/curl@sha256:7e4453d5b75226300a567e6b7b865d8c0da503d1550bbf5cd57849d69c8d9d4c",
    "essential": true,
    "command": ["--silent", "--max-time", "10", "--write-out", "%{http_code} %{url}\n",
      "--output", "/dev/null", "--output", "/dev/null",
      "https://api.binance.com/api/v3/ticker/price?symbol=BTCUSDT",
      "https://data-api.binance.vision/api/v3/ticker/price?symbol=BTCUSDT"],
    "logConfiguration": {"logDriver": "awslogs", "options": {
      "awslogs-group": "/ecs/barras-staging-probe", "awslogs-region": "us-east-1",
      "awslogs-stream-prefix": "ecs"}}
  }]' --query taskDefinition.taskDefinitionArn --output text)"
run_once "$probe"
aws logs tail /ecs/barras-staging-probe
```

Read the two lines of the log:

- **`200` from `api.binance.com`:** the probe passes.
- **No `200` there, but `200` from `data-api.binance.vision`:** the market-data-only hosts are the fallback.
- **Neither:** the fallback is `barras-ingest` alone, in the Bogotá Local Zone (spec §3.1).

Write the date and both statuses into ADR-0037, under "The probe of Binance". The owner then accepts the ADR, or changes it.

Remove the probe:

```sh
aws ecs deregister-task-definition --task-definition "$probe"
aws logs delete-log-group --log-group-name /ecs/barras-staging-probe
```

## A test notification

`barras-ingest notify <user id> <kind>` sends a person a fixed test notification, in their language, to the push token of each of their live sessions, unless they turned the kind off. The kind is `price_alerts`, `trends`, `news` or `goals`. It runs once, as a one-off task of the ingest family, `barras-staging-ingest`, with its command overridden, in the one-off tasks' network of step 5. So it takes the task definition's variables and secrets, `INGEST_EXPO_PUSH_URL` and `INGEST_EXPO_ACCESS_TOKEN` among them. The family's latest revision runs, so its image must be of a commit that has the command.

```sh
user=<user id>
kind=goals
network="$(tofu -chdir=infra/staging output -raw oneoff_network_configuration)"
task="$(aws ecs run-task --cluster barras-staging --task-definition barras-staging-ingest \
  --launch-type FARGATE --network-configuration "$network" \
  --overrides "{\"containerOverrides\":[{\"name\":\"app\",\"command\":[\"notify\",\"$user\",\"$kind\"]}]}" \
  --query 'tasks[0].taskArn' --output text)"
aws ecs wait tasks-stopped --cluster barras-staging --tasks "$task"
aws ecs describe-tasks --cluster barras-staging --tasks "$task" \
  --query 'tasks[0].containers[0].[exitCode,reason]' --output text
aws logs tail /ecs/barras-staging-ingest --log-stream-name-prefix "ecs/app/${task##*/}"
```

- The user id is the person's, a UUID in lower case; the person's account shows it, as `id` in `GET /api/v1/me`.
- It prints what came of the send in one line, which its log holds. Exit 0: `sent: <n> taken, <n> refused, <n> unregistered`, the codes of the refusals in brackets after their count, such as `(invalid_credentials)`, and `, <n> unregistered not deleted` at the end when the database could not delete them, which the next send to that person deletes; `nothing sent: the kind is turned off`; or `nothing sent: no live session has a push token`. A token that Expo no longer knows is deleted, and counted unregistered. Exit 1: `the notification was not sent: <code>`, as `PUSH_UNAVAILABLE` when Expo's service failed or refused the request; or, before it sends anything, a line per variable missing or not valid. Exit 2: the usage, for a user id or a kind that is not one.
- It is refused in production: with `APP_ENV=production` it says so and exits 1, before it connects to anything.
- Only the owner can run it, as the roles task: the deploy role cannot pass the execution role.

## The rollback

The rollback is the workflow `.github/workflows/deploy-staging.yml`, started by hand:

1. Open Actions → "Deploy staging" → Run workflow.
2. Pick the branch `develop`.
3. Set `sha` to the commit's full SHA: 40 lower-case hex characters.

What it does:

- **It needs both of the commit's images in ECR.** Each repository keeps its newest 30, so a rollback reaches back only that far. It fails, naming what is missing, otherwise.
- **It rolls both services out on those images, without building and without migrating.** The old code runs on the newer schema; expand then contract makes that safe (ADR-0030).
- **It registers each family's latest revision with the old image.** So the old code runs with the variables and the secrets of the latest apply.
- **It does not read `STAGING_DEPLOY`.**
- **It waits for a deploy that is running**, and replaces any older run still waiting.

To undo a commit for good, revert it on `develop`: the revert deploys forward. Running an old commit's deploy again fails at its migrate, because the database holds migrations that its binary lacks.

## The RDS certificate bundle

`certs/rds-global-bundle.pem` holds the root certificates of Amazon RDS, from AWS's trust store. Both images carry it at `/etc/barras/rds-global-bundle.pem`, the `sslrootcert` of the deployed database URLs (ADR-0036).

| | |
| --- | --- |
| Source | <https://truststore.pki.rds.amazonaws.com/global/global-bundle.pem> |
| Downloaded | 2026-12-12 |
| `Last-Modified` | 2026-10-14 22:38:21 GMT |
| Size | 174,560 bytes |
| Certificates | 114 |
| SHA-256 | `90a6f1a7978a1b1b096dca6c57511ca48d3b8cf052f8e704baf358f34ea2f21b` |

Refresh it when AWS announces a change to the RDS certificate authorities:

```sh
url=https://truststore.pki.rds.amazonaws.com/global/global-bundle.pem
curl --fail --silent --show-error --proto '=https' --output infra/certs/rds-global-bundle.pem "$url"
curl --fail --silent --show-error --proto '=https' --head "$url" | grep -i '^last-modified'
wc -c < infra/certs/rds-global-bundle.pem
grep -c 'BEGIN CERTIFICATE' infra/certs/rds-global-bundle.pem
shasum -a 256 infra/certs/rds-global-bundle.pem
```

Update the table above with the new figures, and commit both on a ticket's branch. The next deploy ships the new bundle.
