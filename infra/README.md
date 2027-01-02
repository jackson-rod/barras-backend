# Staging's machine

The owner's guide to staging: one arm64 machine at Oracle, in Bogotá, that runs Barras with Docker Compose ([ADR-0052](../docs/adr/0052-staging-on-one-machine.md); [BAR-105 spec](../docs/specs/BAR-105-staging-on-oracle.md)). It is not a model for production, whose hosting is not decided.

| File | What it is |
| --- | --- |
| `check.sh` | What `just infra-check` runs |
| `staging/compose.yaml` | The services: `caddy`, `api`, `ingest`, `postgres`, `valkey`, and `migrate`, which each deploy runs once |
| `staging/caddy/Caddyfile` | The proxy: the certificate, the client's address, the timeouts |
| `staging/sql/roles.sql` | The database's roles and their rights, which each deploy runs twice |
| `staging/setup.sh` | Prepares the machine; run again, it installs a new version of the scripts |
| `staging/secrets.sh` | Draws the secrets and asks for the owner's, once |
| `staging/deploy.sh` | Deploys or rolls back; the one command GitHub's key may run |
| `staging/backup.sh` | The nightly dump |
| `staging/system/` | What `setup.sh` installs for sshd, sudo, systemd, journald and apt |

No domain, account or address belongs in this repository. Below, `<host>` is the API's host, `api.staging.<domain>`, and `<owner>/<name>` the repository.

## Bring staging up

### 1. The machine

In Oracle's console, in the home region, Bogotá. Stay inside Always Free: **never more than 2 OCPU and 12 GB**, not even with the trial's credit, since Oracle disables a larger machine when the trial ends.

1. A virtual network, with the wizard that gives it internet access.
2. In the security list of its public subnet, ingress from `0.0.0.0/0` over TCP to 22, 80 and 443, and nothing else.
3. An instance `VM.Standard.A1.Flex`, 2 OCPU and 12 GB, with Canonical Ubuntu 24.04 for arm64, a boot volume of 100 GB, in that subnet, with your own SSH key and no public address yet. Among its advanced options, require an authorization header for the metadata service (IMDSv2 alone).
4. A **reserved** public IPv4 address, assigned to the instance's private one. An ephemeral address is lost with its machine.

"Out of capacity" is Oracle's answer when it has no free machine: try again on other days. After 7 days, see "Move to another provider".

### 2. The DNS record

An A record for `<host>` with the reserved address, set to **DNS only** at Cloudflare. Its proxy would add a hop, and `API_PROXY_HOPS` would be wrong. Do not change this host later: staging's passkeys are bound to it.

### 3. The deploy key

On your own computer, a key for this alone, without a passphrase:

```sh
ssh-keygen -t ed25519 -N '' -C barras-deploy -f barras-deploy
```

`barras-deploy.pub` goes to the machine, in the next step. `barras-deploy` goes to GitHub, in step 5; delete it from your computer after step 7.

### 4. The setup and the secrets

```sh
scp barras-deploy.pub ubuntu@<address>:
ssh ubuntu@<address>
git clone --branch develop https://github.com/<owner>/<name>.git barras
sudo barras/infra/staging/setup.sh <host> ghcr.io/<owner> barras-deploy.pub
sudo barras/infra/staging/secrets.sh
```

Before you close that session, open a second one, to be sure that you still can.

The secrets script asks for the email service's URL and sender, the app's ids at Apple and Google, and Expo's token, with which `barras-ingest` sends the notices of the price alerts and reads their receipts. RevenueCat's project, its two secret keys and its webhook secret may be left empty, all four, which leaves billing off. Make each key in RevenueCat for its binary, of its API v2: `barras-api`'s has the permission `customer_information:subscriptions:read` alone, and `barras-ingest`'s that one and `customer_information:customers:read_write`, with which it deletes the customers of accounts deleted. Any other value that does not exist yet takes a well-formed placeholder, as `.env.example` shows: the sign-in it belongs to then refuses everyone, and the email code still works. Keep a copy of `API_RETENTION_KEY` and of `API_DRAFT_KEY` in your password manager: `sudo grep -E 'API_(RETENTION|DRAFT)_KEY' /etc/barras/api.env`.

### 5. GitHub

In the repository's settings, an environment `staging` that only `develop` may use, with:

| Name | Kind | Value |
| --- | --- | --- |
| `API_HOST` | variable | `<host>` |
| `DEPLOY_HOST` | variable | The reserved address |
| `DEPLOY_HOST_KEY` | variable | The first two words of `/etc/ssh/ssh_host_ed25519_key.pub`, read on the machine |
| `DEPLOY_SSH_KEY` | secret | The whole file `barras-deploy` |

Then the repository's variable `STAGING_DEPLOY`, set to `on`.

### 6. The first deploy

Run again all the jobs of the last CI run of `develop`, or merge something. The first run may push the images and then fail when the machine pulls them, because GitHub makes a new package private. If so, make `barras-api` and `barras-ingest` public in their packages' settings, which cannot be undone, and run the failed job again.

From here, every merge to `develop` deploys.

### 7. Check it

The list of the spec's §7. Those that ask for a command:

```sh
curl -i https://<host>/api/v1/health                                    # 200, ok
sudo journalctl CONTAINER_NAME=barras-staging-ingest-1 | grep 'a run succeeded'
sudo journalctl CONTAINER_NAME=barras-staging-caddy-1 -n 5              # remote_ip is your own address
curl https://www.bitstamp.net/api/v2/ticker/btcusd/                     # from the machine
ssh -i barras-deploy deploy@<address> id                                # refused, exit 2
sudo docker run --rm --network barras-staging_egress busybox sh -c 'nc -w 3 169.254.169.254 80 </dev/null && echo OPEN; nc -w 3 169.254.0.2 3260 </dev/null && echo OPEN; nslookup www.bitstamp.net'   # never OPEN, and the name resolves
sudo reboot                                                             # then the health again, with no hands
```

**If `remote_ip` is not your own address**, but one that starts with 172 or 192.168, every client counts as one, and one limit on sign-ins and websockets holds for all of them. Turn `STAGING_DEPLOY` off until it is fixed: Caddy moves to the host's network (spec §3.5), which also needs a rule for 80 and 443 in the machine's own firewall, `/etc/iptables/rules.v4`, before the one that refuses.

## The rollback

In GitHub, Actions, "Deploy staging", "Run workflow", from `develop`, with the full SHA of an earlier commit of `develop`. It swaps both images. It neither builds nor migrates, so the database keeps the newer schema, which the older code can read because migrations expand before they contract (ADR-0030). The next merge deploys the newest commit again.

**Not past BAR-114 without a repair.** A commit from before transfers, credit cards and movements that name an account reads the newer schema wrong in two ways:

- It cannot read a credit card. A person who has one gets `CAPITAL_UNAVAILABLE` for their accounts and for Home until the newer code is back.
- It deletes a movement without giving its money back to the account that the movement names. The balance stays as it was, and is no longer the opening balance plus all that moved it.

**Nor past BAR-44.** A commit from before the income and expenses does that too, and:

- It refuses a balance below 0. A person with an overdrawn account, or a day of capital below 0, gets `CAPITAL_UNAVAILABLE` for their accounts and for Home until the newer code is back.
- It writes an account's `balance` alone. A person who corrects the balance of an account that something has moved leaves its `opening_balance` stale.

The newer code never notices a stale opening balance, so repair it by hand. Once the newer commit runs again, as root, stop both apps, set each opening balance from what the account holds, and start them. The lock alone would not do: a write that holds an account's row already would wait for the repair while the repair waits for it.

```sh
docker stop barras-staging-api-1 barras-staging-ingest-1
docker exec --interactive barras-staging-postgres-1 psql --username=postgres --dbname=barras --set=ON_ERROR_STOP=1 <<'SQL'
BEGIN;
LOCK TABLE barras.accounts, barras.transactions, barras.transfers, barras.investment_movements
    IN SHARE ROW EXCLUSIVE MODE;
CREATE TEMPORARY TABLE repair ON COMMIT DROP AS
WITH moved (account_id, net) AS (
    SELECT account_id, CASE kind WHEN 'income' THEN amount ELSE -amount END
    FROM barras.transactions
    UNION ALL
    SELECT from_account_id, -sent FROM barras.transfers
    UNION ALL
    SELECT to_account_id, received FROM barras.transfers
    UNION ALL
    SELECT account_id,
           CASE WHEN kind IN ('sell', 'withdrawal') THEN account_amount ELSE -account_amount END
    FROM barras.investment_movements
    WHERE account_id IS NOT NULL
), summed AS (
    SELECT account_id, sum(net) AS net FROM moved GROUP BY account_id
)
SELECT a.id,
       a.opening_balance + COALESCE(summed.net, 0) - a.balance AS drift,
       a.balance - COALESCE(summed.net, 0) AS opening
FROM barras.accounts AS a
LEFT JOIN summed ON summed.account_id = a.id
WHERE a.opening_balance IS NOT NULL;
-- What each account is away from its sum: keep this output.
SELECT id AS account, drift FROM repair WHERE drift <> 0 ORDER BY id;
-- The accounts left as they are, whose opening balance would pass the bounds of the column.
SELECT id AS skipped, opening FROM repair WHERE abs(opening) >= 1e18 ORDER BY id;
UPDATE barras.accounts AS a
SET opening_balance = repair.opening
FROM repair
WHERE repair.id = a.id AND repair.drift <> 0 AND abs(repair.opening) < 1e18;
COMMIT;
SQL
docker start barras-staging-api-1 barras-staging-ingest-1
```

**Keep what it prints.** The first list has each account that did not add up, with its `drift`: what its opening balance and its moves add up to, less its balance. It is the only trace of the money of a movement that the older code deleted: over 0, that money is missing from the account; below 0, the account has it still. After the repair every account adds up, and a second run lists nothing of it.

The repair keeps every balance as it is, and does not add the drift to it. The person may have written the right balance by hand since, and would get the money twice; and after a rollback past BAR-44 a balance corrected by hand leaves the same drift, with no money missing. So its person looks at the balance and corrects it by hand.

The second list has each account that the repair skipped, since its opening balance would reach 10^18 or -10^18, which no account holds. Its balance is most likely the wrong one: correct it with its person, and run the repair again.

A deploy has the same gap for the seconds in which the old `barras-api` still serves.

**Nor past BAR-116.** A commit from before the ids of the app deletes a transaction, a transfer or a movement and leaves its claim as if the record were there, with the digest of what was sent. A late repeat of it then answers that the record is not found, rather than `RECORD_DELETED`, and something derived from what the person deleted stays. Once the newer commit runs again, mark those claims as a deletion does. The apps may run meanwhile; should Postgres stop it for a deadlock with a purge, run it again.

```sh
docker exec --interactive barras-staging-postgres-1 psql --username=postgres --dbname=barras --set=ON_ERROR_STOP=1 <<'SQL'
UPDATE barras.record_claims AS c
SET digest = NULL, deleted_at = now()
WHERE c.digest IS NOT NULL
  AND ((c.kind = 'transaction'
        AND NOT EXISTS (SELECT FROM barras.transactions AS t WHERE t.id = c.id))
    OR (c.kind = 'transfer'
        AND NOT EXISTS (SELECT FROM barras.transfers AS t WHERE t.id = c.id))
    OR (c.kind = 'movement'
        AND NOT EXISTS (SELECT FROM barras.investment_movements AS m WHERE m.id = c.id)));
SQL
```

It prints how many it marked. A second run marks none.

## On the machine

- **What runs:** `sudo docker ps`. **Its logs:** `sudo journalctl CONTAINER_NAME=barras-staging-api-1 -f`. They are kept 14 days.
- **Deploy by hand**, any commit of `develop` whose images exist: `sudo barras-deploy "deploy <full SHA>"`.
- **A new version of the scripts.** A deploy never changes them. When one of them, or `staging/system/`, changes: `git -C barras pull`, read the change, and run `setup.sh` again.
- **Docker's own upgrades** restart every service, so they are yours: `sudo apt-get update && sudo apt-get upgrade`. Ubuntu's security updates apply by themselves, and restart the machine at 04:00 in Bogotá when they need it.

### Add or change a secret

Edit its file with `sudoedit`, in `/etc/barras`, then deploy by hand the commit that runs. After a rollback, use `sudo barras-deploy "rollback <full SHA>"` instead: an older commit refuses a database with newer migrations. That is enough for `api.env` and `ingest.env`; a change of `roles.env` or `migrate.env` needs a deploy of the newest commit. When a change brings a new variable, add it here before merging it.

| Secret | How |
| --- | --- |
| The mail server's, the app's ids | Edit `api.env` and `ingest.env` |
| Expo's, `INGEST_EXPO_ACCESS_TOKEN` | Edit `ingest.env`. The address of its service comes with the deploy, so an empty token stops `barras-ingest` from starting; when Expo answers 401 or 403, as to a wrong or revoked one, no alert is spent: each waits, and the jobs `check_price_alerts`, in every minute that reaches one, and `read_push_receipts` fail with `PUSH_REFUSED`, in the logs and in `ingest_runs`, until the token is right. An alert whose price came and went more than 1,000 minutes before that is not told |
| RevenueCat's, `API_REVENUECAT_…` and `INGEST_REVENUECAT_…` | Add or edit the three of `api.env` and the two of `ingest.env` at once, each file with its own key (section 4 says what each may do): with only some of a file's the binary does not start, and with none billing is off |
| `API_ACCESS_TOKEN_KEYS` | Add a second key, `staging-2:<key>`, and deploy; move it first, and deploy; 15 minutes later, remove the old one, and deploy. A key: `openssl genpkey -algorithm ed25519 -outform DER \| base64 -w0` |
| `API_HMAC_KEY` | Edit it: the email codes on their way stop working |
| `API_RETENTION_KEY` | **Never**: a new key makes every digest kept useless |
| `API_DRAFT_KEY` | **Never**: a new key lets every receipt read before in again. A machine set up before it existed adds it once, `openssl rand -base64 32`, before the deploy that brings it |
| The password of a role of Postgres | The same new value, of letters and digits, in `roles.env` and in the URL of `api.env`, `ingest.env` or `migrate.env`; the deploy sets it |
| A password of Valkey | The new value in the URL of `api.env` or `ingest.env`, and its SHA-256, in that user's line, in `valkey/users.acl`; then `sudo docker restart barras-staging-valkey-1`, and deploy |
| GitHub's deploy key | Step 3 again, then `setup.sh` with the new public half, then the secret `DEPLOY_SSH_KEY` |

### A dump, and its restore

A dump is written every night at 03:45 in Bogotá to `/var/lib/barras/backups`, and kept 7 days. It covers a mistake, not the loss of the machine: no real person's data belongs in staging. One now: `sudo barras-backup`.

A restore replaces the whole database. Turn `STAGING_DEPLOY` off first, then, as root:

```sh
pg=barras-staging-postgres-1
docker stop barras-staging-api-1 barras-staging-ingest-1
barras-backup                                            # what is there now, before it goes
docker exec $pg dropdb --username=postgres barras
docker exec $pg createdb --username=postgres --owner=barras_owner barras
docker exec --interactive $pg pg_restore --username=postgres --dbname=barras --exit-on-error < /var/lib/barras/backups/<file>
docker start barras-staging-api-1 barras-staging-ingest-1
```

To try a dump without touching anything, restore it into another database, and drop that one.

## A test notification

`barras-ingest notify` sends one person a fixed test notification, to the phones of their live sessions (BAR-31 plan S8). The kind is `price_alerts`, `trends`, `news` or `goals`:

```sh
sudo docker exec barras-staging-ingest-1 /usr/local/bin/barras-ingest notify <user id> goals
```

## When the machine stops

Oracle may stop a free machine that it calls idle. Start it again in the console: every service comes back by itself, with the same address, data and certificate. No artificial load keeps it busy, by decision.

## Move to another provider

When Oracle has no capacity for 7 days, stops the machine twice in 30 days, or deletes it, the fallback is an arm64 machine with Ubuntu at Hetzner, for about 6 to 11 € a month, which the owner decides. Steps 2 to 7 are the same: a firewall with 22, 80 and 443, the DNS record at the new address, and `DEPLOY_HOST` and `DEPLOY_HOST_KEY` changed. To keep the data, copy the folder `/etc/barras` and the last dump, in place of running `secrets.sh`, and restore the dump after the first deploy.
