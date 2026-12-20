set shell := ["bash", "-euo", "pipefail", "-c"]

# The driver connects to the address in PGHOSTADDR whatever host its URL names. barras-api and
# barras-ingest refuse to run with it; sqlx-cli does not, so no recipe takes it from the shell that
# calls just, nor does a just that a recipe runs, as db-status does (BAR-109 spec §3.4).
unexport PGHOSTADDR

default:
    @just --list

# sqlx-cli takes its history table's name from sqlx.toml, and only with its sqlx-toml feature:
# without it, every sqlx-cli command refuses to run beside that file. Every sqlx-cli command here
# runs with --no-dotenv: sqlx-cli would otherwise read a .env on its own, from this folder or one
# above, and print any line of it that it cannot parse, a password included. The commands that
# connect take DATABASE_URL from their environment instead.
#
# The quality tools of just quality need uv, which setup cannot install: its absence stops setup
# before anything installs. The last line builds their pinned environment from tools/quality's
# lock and fetches the Rust grammar, checked against tools/quality/parsers.json, so that just
# quality needs no network afterwards (ADR-0034).

setup:
    @command -v uv >/dev/null || { echo 'install uv first, as README.md says: brew install uv' >&2; exit 1; }
    rustup toolchain install
    cargo install --locked cargo-nextest@0.9.152 cargo-deny@0.20.2 cargo-hakari@0.9.39 cargo-llvm-cov@0.9.1 watchexec-cli@2.8.0
    cargo install --locked sqlx-cli@0.9.1 --no-default-features --features postgres,sqlx-toml
    just _install-tofu
    lefthook install
    just _quality-tools python -I -c 'from tree_sitter_language_pack import download; download(["rust"])'

# OpenTofu, for infra-check, from its release archive for this machine, refused unless it has the
# SHA-256 written here, which the release's tofu_1.13.11_SHA256SUMS lists. It goes beside the tools
# cargo installs, in cargo's bin folder, which is on PATH already. CI installs the same version with
# its own action.
_install-tofu:
    #!/usr/bin/env bash
    set -euo pipefail
    version=1.13.11
    case "$(uname -s) $(uname -m)" in
        "Darwin arm64") platform=darwin_arm64 sha256=c8ee182ccaef2385133724d5267143aa209908f959abfa90be327348f21d9c4e ;;
        "Darwin x86_64") platform=darwin_amd64 sha256=d0710fc9792e7a5ff5b4d5e04a60c509c0bcb36cb85dbcb7c762e63a8c64597b ;;
        "Linux x86_64") platform=linux_amd64 sha256=a1a6709a90d0e83a8ad8108df9a1aeec7e9d33127670e5a4ccbe244125a79e44 ;;
        "Linux aarch64" | "Linux arm64") platform=linux_arm64 sha256=f161e2190a1b1c743748bc73acb2a0d9f139e01334d10fbf5213ced0cf7484aa ;;
        *)
            echo "no OpenTofu archive is pinned for $(uname -s) $(uname -m)" >&2
            exit 1
            ;;
    esac
    archive="tofu_${version}_${platform}.tar.gz"
    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
    curl --fail --silent --show-error --location --proto '=https' --output "$work/$archive" \
        "https://github.com/opentofu/opentofu/releases/download/v${version}/${archive}"
    if command -v sha256sum >/dev/null; then
        actual="$(sha256sum "$work/$archive")"
    else
        actual="$(shasum -a 256 "$work/$archive")"
    fi
    if [[ "${actual%% *}" != "$sha256" ]]; then
        echo "$archive does not have its pinned SHA-256: nothing was installed" >&2
        exit 1
    fi
    tar -xzf "$work/$archive" -C "$work" tofu
    bin="${CARGO_HOME:-$HOME/.cargo}/bin"
    mkdir -p "$bin"
    install -m 0755 "$work/tofu" "$bin/tofu"
    "$bin/tofu" version

# Runs barras-api with the variables of .env; restarts it when a Rust source or a Cargo.toml changes
dev: (_watch "barras-api")

# Runs barras-ingest with the variables of .env; restarts it when a Rust source or a Cargo.toml changes
dev-ingest: (_watch "barras-ingest")

# watchexec stops the binary with SIGTERM before each restart, so every reload goes through the
# clean shutdown.
_watch binary: (_with-env "watchexec" "--restart" "--filter" "*.rs" "--filter" "Cargo.toml" "--ignore" "target/**" "--" "cargo" "run" "-p" binary)

# Runs the given command in place of this script, with the variables of .env exported. A binary
# refuses to start without its variables, so a missing .env is named before anything builds.
#
# .env is read line by line and never run: run as a script, a value holding $, ; or a backtick
# would expand, run a command, or show pieces of itself in bash's errors. Each line is blank, a
# comment, or NAME=value with a value that holds only what the rule of .env.example allows
# (letters, digits and . _ : / @ % + , = [ ] -), exported as written. Any other line is refused by
# its number alone, since its text may hold a password, and nothing runs. The letters are listed
# one by one rather than as ranges, which a locale can widen. It runs on bash 3.2, macOS's, as on
# bash 5.
[positional-arguments]
_with-env +command:
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ ! -f .env ]]; then
        echo 'copy .env.example to .env' >&2
        exit 1
    fi
    # bash 3.2 ends a line it reads at a NUL byte, so whatever follows one on that line would never
    # be checked: a file that holds one is refused whole.
    if [[ "$(tr -d '\000' < .env | wc -c)" -ne "$(wc -c < .env)" ]]; then
        echo '.env holds a NUL byte' >&2
        exit 1
    fi
    upper=ABCDEFGHIJKLMNOPQRSTUVWXYZ
    lower=abcdefghijklmnopqrstuvwxyz
    digits=0123456789
    skipped='^[[:space:]]*(#|$)'
    name_rule="^[_$upper][_$upper$digits]*\$"
    # ] first and - last, so that each stands for itself inside the brackets.
    value_rule="^[][$upper$lower$digits._:/@%+,=-]*\$"
    number=0
    refused=0
    while IFS= read -r line || [[ -n $line ]]; do
        number=$((number + 1))
        if [[ $line =~ $skipped ]]; then
            continue
        fi
        name="${line%%=*}"
        value="${line#*=}"
        if [[ $name == "$line" || ! $name =~ $name_rule || ! $value =~ $value_rule ]]; then
            echo ".env, line $number: not a comment or NAME=value with a value of letters, digits and . _ : / @ % + , = [ ] -" >&2
            refused=1
            continue
        fi
        export "$name=$value"
    done < .env
    if [[ $refused -ne 0 ]]; then
        exit 1
    fi
    exec "$@"

# The local database is the postgres service of compose.yaml, on 127.0.0.1:5433 (ADR-0007), the
# local Valkey its valkey service, on 127.0.0.1:6380 (BAR-5 spec §3.1), and the local mail server
# its mailpit service, SMTP on 127.0.0.1:1027 and the web UI on 127.0.0.1:8027 (BAR-15 plan,
# R1). The commands below that connect read their database from .env, as just dev does, so they
# act on whatever database it names: barras-api seed and reset refuse one that is not on this
# machine.

# compose.yaml interpolates no variable, so these read neither a compose.override.yaml, a
# COMPOSE_FILE nor .env: compose would otherwise parse .env and print a line it cannot read,
# password included.

# Starts the local Postgres, Valkey and Mailpit of compose.yaml and waits until each answers
db-up:
    docker compose --file compose.yaml --env-file /dev/null up --detach --wait postgres valkey mailpit

# Stops the local Postgres, Valkey and Mailpit; only Postgres's data stays, in its volume
db-down:
    docker compose --file compose.yaml --env-file /dev/null stop postgres valkey mailpit

# Migrations are forward-only (spec §3.3), so the file is a simple one, with no script that
# undoes it, and its version is the moment in UTC. sqlx-cli takes any description and turns its
# blanks into underscores, so a name check-structure would refuse is refused first, before a file
# exists: snake_case as check-structure reads a module's name. `migrate add` refuses --no-dotenv,
# which sqlx-cli takes before the subcommand instead.

# Creates migrations/<UTC timestamp>_<name>.sql; the name is snake_case, such as create_users
db-migrate $name:
    #!/usr/bin/env bash
    set -euo pipefail
    snake_case='^[a-z][a-z0-9]*(_[a-z0-9]+)*$'
    if [[ ! $name =~ $snake_case ]]; then
        echo 'the name of a migration is snake_case, such as create_users: lower-case letters and digits, in words joined by single underscores' >&2
        exit 1
    fi
    exec sqlx --no-dotenv migrate add --source migrations --simple --timestamp "$name"

# Applies the pending migrations to the database of .env with barras-api migrate, the deploy step
db-deploy: (_with-env "cargo" "run" "--locked" "--quiet" "-p" "barras-api" "--" "migrate")

# Shows which migrations the database of .env has applied, which are pending, and which changed after they ran
db-status: (_with-env "just" "_migrate-info")

# sqlx-cli reads its database from DATABASE_URL, which .env does not set: it is mapped from
# API_DATABASE_URL into sqlx-cli's environment alone, never into an argument or the output, so
# that no process list or log shows it. The history table's name comes from sqlx.toml.
_migrate-info:
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ -z ${API_DATABASE_URL:-} ]]; then
        echo '.env sets no API_DATABASE_URL' >&2
        exit 1
    fi
    export DATABASE_URL="$API_DATABASE_URL"
    exec sqlx migrate info --source migrations --no-dotenv

# Loads the seed files of seeds/ into the database of .env, which must be on this machine
db-seed: (_with-env "cargo" "run" "--locked" "--quiet" "-p" "barras-api" "--" "seed" "seeds")

# Rebuilds the database of .env, which must be on this machine: drop, create, migrate, seed
db-reset: (_with-env "cargo" "run" "--locked" "--quiet" "-p" "barras-api" "--" "reset" "seeds")

lint:
    cargo clippy --workspace --all-targets --locked --config 'build.warnings="deny"' -- -D warnings

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all --check

deny:
    cargo deny --locked check

check-arch:
    cargo deny --locked check bans
    cargo xtask check-arch

check-structure:
    cargo xtask check-structure

# A new module starts from the anatomy check-structure requires and the layers check-arch allow,
# its example tested, so it passes `just verify` before its own code exists. hakari then gives the
# generated crate and the new member's line to it their place in the dependency tree (ADR-0024).

# Creates crates/modules/<name> and lists it in the root Cargo.toml; the name is snake_case
new-module $name:
    cargo xtask new-module "$name"
    just hakari

# crates/workspace-hack is generated from the dependency tree and .config/hakari.toml (ADR-0024).
# cargo hakari reads the tree with a plain cargo metadata, which runs no build script but would
# rewrite a stale Cargo.lock: hakari-check reads it with --locked first, so it fails on one
# instead.

# Regenerates crates/workspace-hack and every member's line to it, after any dependency change
hakari:
    cargo hakari generate
    cargo hakari manage-deps --yes

# Fails when crates/workspace-hack or a member's line to it is stale, or the hack changes a release build; writes nothing
hakari-check:
    cargo metadata --locked --format-version 1 >/dev/null
    cargo hakari generate --diff
    cargo hakari manage-deps --dry-run
    cargo hakari verify
    just _hack-release-graph

# OpenTofu keeps each root's working folder and the providers it downloads under target/tofu/,
# never in infra/. init reads each root's .terraform.lock.hcl and never rewrites it, so a provider
# the lock file does not pin, or whose hash it lacks, fails it; it leaves the backend out, so
# nothing reaches AWS. No file of infra/ names the setting by which the local-database guard knows
# the Postgres of compose.yaml: a deployed server that carried it would pass for the local one
# (BAR-12 spec §3.6; ADR-0030).

# Fails on OpenTofu code in infra/ that is unformatted or not valid, on a provider its lock files do not pin, or on infra/ naming the local Postgres's setting
infra-check:
    #!/usr/bin/env bash
    set -euo pipefail
    found=0
    # git grep reads the files git tracks or would track, so it skips what .gitignore keeps out: the
    # .terraform/ folders of an owner's init, whose provider binaries hold the word, and local state.
    git grep -n --untracked cluster_name -- infra || found=$?
    case "$found" in
        0)
            echo "infra/ names the setting that marks the local Postgres: a deployed server must never carry it" >&2
            exit 1
            ;;
        1) ;;
        *) exit "$found" ;;
    esac
    tofu fmt -check -recursive infra
    export TF_IN_AUTOMATION=1
    export TF_PLUGIN_CACHE_DIR="{{justfile_directory()}}/target/tofu/plugin-cache"
    mkdir -p "$TF_PLUGIN_CACHE_DIR"
    for root in bootstrap staging; do
        export TF_DATA_DIR="{{justfile_directory()}}/target/tofu/$root"
        tofu -chdir="infra/$root" init -backend=false -lockfile=readonly -input=false
        tofu -chdir="infra/$root" validate
    done

# Every member depends on crates/workspace-hack, so whatever it holds reaches each member's
# release build, while hakari unifies the features of test builds too. For each platform of
# .config/hakari.toml, this compares the crates and features of the release build of just build,
# the packages of release_packages, as cargo tree resolves them without dev units, with the same
# build in a copy of the workspace whose members do not depend on the hack, and fails on any
# difference, naming the crate and what the hack adds to it. The copy is the files git tracks or
# would track, in a temporary folder, so nothing is written in the repository.
_hack-release-graph:
    #!/usr/bin/env bash
    set -euo pipefail
    root="$(pwd -P)"
    platforms="$(awk '
        /^[[:space:]]*platforms[[:space:]]*=/ { listing = 1 }
        listing {
            line = $0
            sub(/#.*/, "", line)
            while (match(line, /"[^"]*"/)) {
                print substr(line, RSTART + 1, RLENGTH - 2)
                line = substr(line, RSTART + RLENGTH)
            }
            if (index(line, "]")) exit
        }' .config/hakari.toml)"
    if [[ -z "$platforms" ]]; then
        echo '.config/hakari.toml names no platform to compare the release build on' >&2
        exit 1
    fi
    copy="$(mktemp -d)"
    trap 'rm -rf "$copy"' EXIT
    copy="$(cd "$copy" && pwd -P)"
    git ls-files -z --cached --others --exclude-standard \
        | while IFS= read -r -d '' file; do if [[ -e $file ]]; then printf '%s\0' "$file"; fi; done \
        | tar --null -T - -cf - | tar -xf - -C "$copy"
    (cd "$copy" && cargo hakari remove-deps --yes --quiet)
    # One line per crate and set of features; the members, the hack among them, are left out.
    # --color never: CI sets CARGO_TERM_COLOR=always, under which cargo tree wraps the (*) of a
    # repeated crate in escape codes that the sed would not strip.
    graph() {
        (cd "$1" && cargo tree --locked --color never {{release_packages}} --exclude workspace-hack \
            -e normal,build --target "$2" --prefix none -f '{p} [{f}]') \
            | sed 's/ (\*)$//' | awk -v member="($1/" 'index($0, member) == 0' | sort -u
    }
    failed=0
    for target in $platforms; do
        with="$(graph "$root" "$target")"
        without="$(graph "$copy" "$target")"
        if [[ "$with" == "$without" ]]; then
            continue
        fi
        failed=1
        awk -v target="$target" '
            function crate(line) { sub(/ \[[^]]*\]$/, "", line); return line }
            function features(line) { sub(/^.* \[/, "", line); sub(/\]$/, "", line); return line }
            FNR == NR { before[crate($0)] = before[crate($0)] "," features($0) ","; next }
            {
                name = crate($0)
                if (!(name in before)) {
                    printf "%s: the workspace-hack brings %s into the release build, with [%s]\n", target, name, features($0)
                    next
                }
                count = split(features($0), list, ",")
                added = ""
                for (i = 1; i <= count; i++)
                    if (index(before[name], "," list[i] ",") == 0) added = added (added == "" ? "" : ", ") list[i]
                if (added != "") printf "%s: the workspace-hack adds %s to %s in the release build\n", target, added, name
            }' <(printf '%s\n' "$without") <(printf '%s\n' "$with") >&2
        diff <(printf '%s\n' "$without") <(printf '%s\n' "$with") | grep '^[<>]' | sed 's/^</  without:/; s/^>/  with:   /' >&2 || true
    done
    if [[ $failed -ne 0 ]]; then
        echo 'A release build must not change: if only tests ask for this, list the crate under third-party in [traversal-excludes] of .config/hakari.toml and run just hakari; only hakari writes crates/workspace-hack/Cargo.toml.' >&2
    fi
    exit "$failed"

# Rewrites openapi.json from the code; through a temporary file, so a failed build leaves it whole
openapi:
    mkdir -p target
    cargo run --locked --quiet -p barras-api -- openapi > target/openapi.json.new
    mv target/openapi.json.new openapi.json

openapi-check:
    cargo run --locked --quiet -p barras-api -- openapi --check openapi.json

# The offline query metadata in .sqlx/ is read against a throwaway database, never the local one
# nor API_DATABASE_URL, so that what it holds follows from the migrations and the queries alone.

# Rewrites .sqlx/ from the queries, against a throwaway database with every migration applied
# sqlx-cli's own --workspace only places .sqlx/ at the root: the cargo check it runs takes the
# arguments after --, and without --workspace it checks only the default members.
db-prepare: (_throwaway-db "cargo" "sqlx" "prepare" "--workspace" "--no-dotenv" "--" "--locked" "--workspace")

# Fails when a migration does not apply to an empty database, or when .sqlx/ is not what the queries and the migrations produce
db-check: (_throwaway-db "just" "_sqlx-check")

# cargo sqlx prepare --check fails on a query missing from .sqlx/ and on a file that differs,
# but only warns about a file that no query produces any more. sqlx-cli leaves what it
# regenerated in <target dir>/sqlx-prepare-check, so comparing the file names makes that fail
# too: it would otherwise stay committed after its query changed or went away.
_sqlx-check:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo sqlx prepare --workspace --check --no-dotenv -- --locked --workspace
    target="$(cargo metadata --locked --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
    extra="$(comm -23 <(cd .sqlx && ls query-*.json | sort) <(cd "$target/sqlx-prepare-check" && ls query-*.json | sort))"
    if [[ -n "$extra" ]]; then
        printf 'in .sqlx/ but produced by no query, so run just db-prepare:\n%s\n' "$extra" >&2
        exit 1
    fi

# A Postgres from the image of compose.yaml's postgres service, on a port of 127.0.0.1 that Docker
# picks, with fsync off since its data never outlives it, the cluster name every local Postgres
# starts with (LOCAL_CLUSTER_NAME in crates/adapters/postgres/src/guard.rs, whose tests read this
# file), and every migration applied: runs the given command with DATABASE_URL set to it, then
# removes the container, whatever happened. The label barras-throwaway=1 finds one that a killed
# run left behind.
[positional-arguments]
_throwaway-db +command:
    #!/usr/bin/env bash
    set -euo pipefail
    # Read by the service, as the testkit reads it, so that another service changes nothing; and
    # from compose.yaml alone, as the testkit does: --file leaves out a compose.override.yaml and
    # a COMPOSE_FILE variable, and --env-file /dev/null leaves out .env, which compose would read
    # too, printing a line it cannot parse, a password included.
    image="$(docker compose --file compose.yaml --env-file /dev/null config --images postgres)"
    # Pinned as the testkit requires: a digest, and a tag after the name's last slash.
    named="${image%@sha256:*}"
    if [[ $named == "$image" || ${named##*/} != *:* ]]; then
        echo 'the postgres service of compose.yaml must name its image pinned by tag and digest' >&2
        exit 1
    fi
    container="$(docker create --label barras-throwaway=1 --publish 127.0.0.1::5432 \
        --env POSTGRES_USER=barras --env POSTGRES_PASSWORD=barras --env POSTGRES_DB=barras \
        "$image" postgres -c fsync=off -c cluster_name=barras-local)"
    # Set before the container starts, so that nothing leaves it running; a signal ends the
    # script through it too, once the command it runs has been stopped.
    trap 'docker rm --force --volumes "$container" >/dev/null' EXIT
    command=''
    stop() {
        if [[ -n $command ]]; then
            kill -TERM -- "-$command" 2>/dev/null || true
        fi
        exit "$1"
    }
    trap 'stop 130' INT
    trap 'stop 143' TERM
    docker start "$container" >/dev/null
    # Over TCP: while the image creates the database, a temporary server answers on its Unix
    # socket alone, then stops.
    deadline=$((SECONDS + 60))
    until docker exec "$container" pg_isready --host=127.0.0.1 --username=barras --dbname=barras >/dev/null 2>&1; do
        if (( SECONDS >= deadline )); then
            echo 'the throwaway database did not accept connections within 60 seconds' >&2
            exit 1
        fi
        sleep 0.2
    done
    port="$(docker port "$container" 5432/tcp)"
    export DATABASE_URL="postgres://barras:barras@127.0.0.1:${port##*:}/barras"
    sqlx migrate run --source migrations --no-dotenv
    # bash runs a trap only after the command in the foreground ends, so the command runs in the
    # background while the script waits for it: a signal then reaches the trap at once. set -m
    # gives the command a process group of its own, which the trap stops whole, with the
    # compilers cargo started and not only the first process.
    set -m
    "$@" &
    command=$!
    set +m
    wait "$command"

# The tiers go by the test target's file name, so a new test has nothing to register.

# Unit tests and every test target not named e2e_ or int_, then the doctests; no Docker
test:
    cargo nextest run --workspace --locked -E 'not binary(/^(e2e|int)_/)'
    just test-doc

# Doctests run apart: nextest does not run them, and cargo-llvm-cov cannot measure them on stable
test-doc:
    cargo test --workspace --doc --locked

# The test targets named e2e_ or int_: a whole binary, in process or as a real process; from BAR-4 also adapters against real systems
test-int:
    cargo nextest run --workspace --locked -E 'binary(/^(e2e|int)_/)'

# The report is written afresh on every run and measures the whole workspace: -p, --exclude or
# an ignore regex would take code out of the measure. --no-cfg-coverage leaves cfg(coverage)
# unset, so no code can be compiled out of the instrumented build. cargo-llvm-cov does not
# create the folder of --output-path.

# Every test once under coverage, then the thresholds of ADR-0017
test-cov:
    mkdir -p target/coverage
    cargo llvm-cov nextest --workspace --locked --no-cfg-coverage --lcov --output-path target/coverage/lcov.info
    just _no-stray-profiles
    cargo xtask check-coverage target/coverage/lcov.info

# A process that lost LLVM_PROFILE_FILE writes its coverage profile into its working folder
# instead of target/, and its lines then count as never run, while the thresholds can still
# pass. Checked before them, so that a figure a lost profile lowered fails with its cause.
_no-stray-profiles:
    #!/usr/bin/env bash
    set -euo pipefail
    stray="$(find . \( -path ./target -o -path ./.git \) -prune -o -name '*.profraw' -print)"
    if [[ -n "$stray" ]]; then
        printf 'coverage profiles outside target/, from a process that lost LLVM_PROFILE_FILE; delete them once that is fixed:\n%s\n' "$stray" >&2
        exit 1
    fi

# The tools read the production sources that ADR-0027 measures, named one by one (plan,
# refinement 2): left to walk the tree, crapper and dryer skip every tests folder, but mutator
# skips one only at the top of the repository, so it would mutate the integration tests of every
# crate. git lists them, files not yet added included, so that a new file is measured. Each must
# exist: the tools take a path that does not as a filter, and would keep only the files whose
# path holds its text. A given path, from the repository's root or absolute, keeps the sources it
# names or holds, and one that names none stops the run before any test, as does a missing uv or
# a stale manifest. Then test-cov runs, so that no score comes from stale coverage: quality stops
# where test-cov stops.
#
# mutator runs each mutant in a worker under target/mutation-workers that links every entry of
# the repository but a few names, at any depth (SKIP_LINK in its workers.py). coverage, build,
# out and dist are among them: xtask, whose src/coverage/ a worker lacks, cannot compile there,
# so mutator reads the sources outside crates/xtask/ (plan, refinement 6), and a production folder
# given one of those names would fail the same way.
#
# A worker is a workspace of its own, but cargo names a member's build after its path inside the
# workspace and judges it fresh by file times. So in one target folder the workers' builds of a
# crate overwrite each other, and a mutant can be tested with another mutant's build; and the
# last mutant's build, left behind, can pass for the real one in a later build from that folder.
# So the mutants build in target/mutation, which nothing else uses, whatever CARGO_TARGET_DIR
# says; mutator runs crate by crate, one mutant at a time; and the crate's build is cleaned before
# its run, so that the baseline compiles its real sources, and after it, so that no mutant's build
# outlives the run. The dependencies, never mutated, stay compiled from one run to the next.
# mutator exits 3 when a mutant survived, with its report written: a survivor, like any score,
# fails nothing until the owner sets thresholds, and the next crate still runs.

# Robert C. Martin's crapper, dryer and mutator over the production sources, or those under the given paths: a report that gates nothing (ADR-0034)
[positional-arguments]
quality *paths:
    #!/usr/bin/env bash
    set -euo pipefail
    root="$(pwd -P)"
    production='^(apps/[^/]+|crates/(kernel|bootstrap|xtask)|crates/(adapters|modules)/[^/]+)/src/.+\.rs$'
    test_code='(^|/)tests(/|\.rs$)'
    listed="$(git ls-files --cached --others --exclude-standard | LC_ALL=C sort)"
    files=()
    while IFS= read -r file; do
        if [[ $file =~ $production && ! $file =~ $test_code && -f $file ]]; then
            files+=("$file")
        fi
    done <<< "$listed"
    if [[ ${#files[@]} -eq 0 ]]; then
        echo 'git lists no production source' >&2
        exit 1
    fi
    # Whether the source $2 is the path $1 or lies under it. A path is read from the repository's
    # root, or as an absolute path inside it, a trailing / and a leading ./ aside: ., ./ and the
    # root itself stand for the whole of it.
    covers() {
        local path="${1%/}"
        path="${path#"$root"/}"
        path="${path#./}"
        [[ $path == . || $path == "$root" || $2 == "$path" || $2 == "$path"/* ]]
    }
    if [[ $# -gt 0 ]]; then
        unmatched=0
        for given in "$@"; do
            found=0
            for file in "${files[@]}"; do
                if covers "$given" "$file"; then
                    found=1
                    break
                fi
            done
            if [[ $found -eq 0 ]]; then
                echo "$given: neither a production source nor a folder that holds one. just quality measures the .rs files under src/ in apps/*, crates/kernel, crates/bootstrap, crates/xtask, crates/adapters/* and crates/modules/*, outside any tests folder and tests.rs file, and reads a path from the repository's root, or as an absolute path inside it" >&2
                unmatched=1
            fi
        done
        if [[ $unmatched -ne 0 ]]; then
            exit 1
        fi
        selected=()
        for file in "${files[@]}"; do
            for given in "$@"; do
                if covers "$given" "$file"; then
                    selected+=("$file")
                    break
                fi
            done
        done
        files=("${selected[@]}")
    fi
    # Fails at once on a missing uv, a lock out of step with pyproject.toml or a stale manifest.
    just _quality-tools true
    just test-cov
    echo '==> crapper: the CRAP score of each function, worst first'
    just _quality-tools crapper --use-existing-coverage "${files[@]}"
    echo '==> dryer: the pairs of functions alike at 0.8 or above, closest first'
    just _quality-tools dryer --threshold 0.8 "${files[@]}"
    # The crates of the files outside crates/xtask/, each once: the files are sorted by path, so
    # those of one crate come together.
    crates=()
    last=''
    for file in "${files[@]}"; do
        if [[ $file =~ $production ]]; then
            crate="${BASH_REMATCH[1]}"
            if [[ $crate != crates/xtask && $crate != "$last" ]]; then
                crates+=("$crate")
                last="$crate"
            fi
        fi
    done
    if [[ ${#crates[@]} -eq 0 ]]; then
        echo '==> mutator: skipped. Mutation leaves crates/xtask/ out: its workers never link a folder named coverage, so xtask cannot compile in them'
        exit 0
    fi
    mutation_target="$root/target/mutation"
    for crate in "${crates[@]}"; do
        package="$(awk -F'"' '/^\[/ { in_package = ($0 == "[package]") } in_package && /^name[[:space:]]*=/ { print $2; exit }' "$crate/Cargo.toml")"
        if [[ -z $package ]]; then
            echo "$crate/Cargo.toml names no package" >&2
            exit 1
        fi
        batch=()
        for file in "${files[@]}"; do
            if [[ $file == "$crate"/src/* ]]; then
                batch+=("$file")
            fi
        done
        echo "==> mutator, $crate: the mutants of each function, one at a time, each run against the tests of $package"
        cargo clean --locked --quiet --target-dir "$mutation_target" -p "$package"
        status=0
        CARGO_TARGET_DIR="$mutation_target" just _quality-tools mutator --use-existing-coverage --max-workers 1 "${batch[@]}" || status=$?
        cargo clean --locked --quiet --target-dir "$mutation_target" -p "$package"
        # 3: a mutant survived, and the report is written.
        if [[ $status -ne 0 && $status -ne 3 ]]; then
            exit "$status"
        fi
    done

# Runs the given command from the repository's root in the pinned environment of tools/quality,
# tools/quality/.venv whatever UV_PROJECT_ENVIRONMENT says, which uv first makes exactly what the
# lock holds, failing when the lock no longer matches pyproject.toml (spec §7.2).
#
# uv fetches the three tools from GitHub with git, over HTTPS. Here git reads no system or global
# setting (GIT_CONFIG_NOSYSTEM, GIT_CONFIG_GLOBAL), so a credential helper or a url.*.insteadOf
# set there does not apply, nor a setting that an outer git -c passes down (GIT_CONFIG_PARAMETERS);
# the list of credential helpers is emptied; an empty GIT_ASKPASS skips core.askPass and
# SSH_ASKPASS; GIT_TERMINAL_PROMPT=0 stops the prompt on the terminal; and GIT_ALLOW_PROTOCOL
# refuses every transport but https and local paths, ssh included: uv clones each checkout from
# the copy it fetched into its cache. It does not cover a ~/.netrc or uv's own store of
# credentials.
#
# tree-sitter-language-pack downloads its compiled grammars once and checks each against the
# SHA-256 in tools/quality/parsers.json, a manifest the repository holds, into a cache folder that
# only these recipes write, so no manifest or library another program cached is ever read (plan,
# refinement 1). It loads a library from TREE_SITTER_LANGUAGE_PACK_LIBS_DIR before the cache, with
# no check, so that folder is the cache's own. The manifest belongs to one release of the package,
# so a version moved without it is refused before the command runs. The package reads a file://
# URL as the path after it, with no percent-decoding, so the path goes in as it is. PYTHONPATH and
# PYTHONHOME are cleared, and the check runs Python isolated, so that no module from elsewhere
# takes the place of the environment's own.
[positional-arguments]
[no-exit-message]
_quality-tools +command:
    #!/usr/bin/env bash
    set -euo pipefail
    root="$(pwd -P)"
    manifest="$root/tools/quality/parsers.json"
    cache="$root/tools/quality/.cache"
    unset GIT_CONFIG_PARAMETERS PYTHONPATH PYTHONHOME TREE_SITTER_LANGUAGE_PACK_LIBS_DIR
    export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=credential.helper GIT_CONFIG_VALUE_0=
    export GIT_ASKPASS= GIT_TERMINAL_PROMPT=0 GIT_ALLOW_PROTOCOL=https:file
    export UV_PROJECT_ENVIRONMENT="$root/tools/quality/.venv"
    export TREE_SITTER_LANGUAGE_PACK_MANIFEST_URL="file://$manifest"
    export TREE_SITTER_LANGUAGE_PACK_CACHE_DIR="$cache"
    versions="$(uv run --locked --exact --project tools/quality -- python -I -c \
        'import json, sys; from importlib.metadata import version; print(json.load(open(sys.argv[1]))["version"], version("tree-sitter-language-pack"))' \
        "$manifest")"
    manifest_version="${versions% *}"
    installed="${versions#* }"
    if [[ $manifest_version != "$installed" ]]; then
        echo "tools/quality/parsers.json is the manifest of tree-sitter-language-pack $manifest_version, but $installed is installed: replace it with the parsers.json that release v$installed publishes, https://github.com/xberg-io/tree-sitter-language-pack/releases/download/v$installed/parsers.json" >&2
        exit 1
    fi
    export TREE_SITTER_LANGUAGE_PACK_LIBS_DIR="$cache/tree-sitter-language-pack/v$installed/libs"
    exec uv run --locked --exact --project tools/quality -- "$@"

# The load smoke of the realtime gateway (BAR-5 spec §9), apps/api/examples/load_smoke.rs: run by
# hand and every night on CI, never by verify nor in a pull request's CI (spec §3.4). It starts a
# Valkey container from the testkit and a node of barras-api's app beside it, opens the
# websockets, checks that a sample of user events reaches their sockets, records the node's
# resident memory, stops the node with SIGTERM and prints a summary; it fails when any step did. A
# release build, so that the app's code is optimised as the binary's is. Its node is not the
# binary as deployed, though: an example builds against barras-api's dev-dependencies, so it
# carries their features, such as barras-kernel's testing and hyper-util's http2 and server-auto,
# which just build leaves out.

# Holds 10,000 websockets, or as many as given, on one node of barras-api's app with Valkey; needs Docker running
[positional-arguments]
load-smoke connections="10000":
    cargo run --locked --release -p barras-api --example load_smoke -- "$1"

# The load test of Home (BAR-22 spec §3.17), apps/api/examples/load_dashboard.rs: run by hand and
# every night on CI, never by verify nor in a pull request's CI. It starts a Postgres container from
# the testkit, fills it with 10,000 people, which takes about 6 GB of disk and most of the run, and
# starts a node of barras-api's app beside it; then it sends the dashboard 200 requests a second
# for a minute and holds what the node measured to the budget of ADR-0014. A release build of an
# example, as the load smoke's is, with the same features that just build leaves out.

# Holds GET /api/v1/dashboard to its budget, with 10,000 people in Postgres; needs Docker running
load-dashboard:
    cargo run --locked --release -p barras-api --example load_dashboard

# What a release build builds: the workspace without barras-testkit and xtask, which only the
# tests and the repository's checks use. cargo unifies the features of every package it builds,
# so with the testkit the binaries took testcontainers' features, such as hyper-util's http2 and
# server-auto, and barras-api's public port answered cleartext HTTP/2 (plan, refinement 13).
# _hack-release-graph compares the release build of this same selection, and the default-members
# of Cargo.toml are the same packages, for a cargo command that names none.
release_packages := "--workspace --exclude barras-testkit --exclude xtask"

build:
    cargo build {{release_packages}} --release --locked

# In CI's order. check-arch, check-structure, hakari-check, fmt-check and deny compile no
# member, so they read the workspace before any build script of the change runs: cargo xtask
# builds only xtask, and cargo metadata and cargo tree run no build script. infra-check comes
# after them, since validate starts the providers that infra/'s lock files pin, code the change
# chooses.

# What CI runs, apart from the branch, commit and pull request checks and the tree check
verify: check-arch check-structure hakari-check fmt-check deny infra-check lint openapi-check db-check test-cov test-doc build
