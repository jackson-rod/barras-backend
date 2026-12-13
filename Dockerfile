# The images of barras-api and barras-ingest, one target each (BAR-12 spec §3.9):
#
#   docker build --target api --tag barras-api .
#   docker build --target ingest --tag barras-ingest .
#
# cargo-chef builds the dependencies in a layer of their own, which a change to the workspace's
# code leaves cached; then the workspace builds on it. The context is what .dockerignore lets in:
# the workspace, and from infra/ the RDS certificate bundle alone, which the runtime carries.

# The builder: the Rust of rust-toolchain.toml on Debian 13 (trixie), pinned by the digest of the
# tag's multi-platform index. To refresh it, or when rust-toolchain.toml moves to another
# version, set the tag to `rust:<that version>-trixie` and the digest to the one
# `docker buildx imagetools inspect rust:<that version>-trixie` prints first.
FROM rust:1.100.0-trixie@sha256:e84068000361bf3d4a5ba2b7647f62893528b1eb9f847d7a23b493f5ce8ea254 AS chef
# rust-toolchain.toml names the toolchain and components the developers' tools need. rustup
# would download those components, and would install a toolchain other than the image's when the
# file names another version. With this, it downloads nothing, and a file that names another
# version than the image's fails the build: the tag above must follow the file.
ENV RUSTUP_AUTO_INSTALL=0
# cargo-chef at a pinned version, built from its crates.io source with the lock file it was
# released with. To refresh it, take the newest version that `cargo search cargo-chef` lists.
RUN cargo install --locked cargo-chef@0.1.78
WORKDIR /app

# The recipe: the workspace's manifests and lock file, with every source left out.
FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY rust-toolchain.toml ./
COPY .cargo .cargo
COPY --from=planner /app/recipe.json recipe.json
# The dependencies, built from the recipe alone: this layer changes only when a manifest, the
# lock file, the toolchain or the cargo configuration does. Like the build below, it names no
# package, so cargo builds the workspace's default members, those of `just build`: never
# barras-testkit and xtask, whose dependencies' features would reach the binaries (ADR-0030).
RUN cargo chef cook --release --locked --recipe-path recipe.json
COPY . .
# The query macros compile from .sqlx/, as .cargo/config.toml sets SQLX_OFFLINE: no database.
RUN cargo build --release --locked

# The runtime: distroless `cc` for Debian 13, which holds glibc and the system's CA roots and no
# shell, as its user `nonroot`, pinned by the digest of the tag's multi-platform index. To
# refresh it, set the digest to the one
# `docker buildx imagetools inspect gcr.io/distroless/cc-debian13:nonroot` prints first.
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd AS runtime
# The root certificates of Amazon RDS, from AWS's trust store, at the path that the deployed
# database URLs name as their `sslrootcert`, so that each connection verifies RDS (BAR-12 spec
# §3.6, §3.9). Owned by root, with the mode git gives it, 0644, so nonroot reads it and cannot
# change it. No --chmod: BuildKit applies it to the folder it creates too, which then has no
# execute bit, and nonroot could not reach the file.
COPY infra/certs/rds-global-bundle.pem /etc/barras/rds-global-bundle.pem
# The user `nonroot` of the image, by number, stated here so that no base image can change it.
USER 65532:65532

# Exec form, so the binary is PID 1 and SIGTERM reaches it (ADR-0026).
FROM runtime AS ingest
COPY --from=builder /app/target/release/barras-ingest /usr/local/bin/barras-ingest
ENTRYPOINT ["/usr/local/bin/barras-ingest"]

FROM runtime AS api
COPY --from=builder /app/target/release/barras-api /usr/local/bin/barras-api
ENTRYPOINT ["/usr/local/bin/barras-api"]
