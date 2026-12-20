# The relay's image. Build from the repo root (the relay depends on pms-core
# and pms-sources):
#   docker build -f crates/pms-relay/Dockerfile -t pms-relay .
# Needs BuildKit (the default in current Docker) for the cache mounts. Its
# built-in Dockerfile frontend is used: a `# syntax=` line would pull an
# unpinned frontend image at build time.

# rust:1.100.1-slim-trixie (Debian 13), multi-arch index digest read 2026-12-20.
FROM rust:1.100.1-slim-trixie@sha256:bdf548b9314415469f081d13981d641e7720fb716ca288af2006993cdf8fd819 AS build

# cmake and make for aws-lc-rs; the slim image already has gcc.
RUN apt-get update \
    && apt-get install -y --no-install-recommends cmake make \
    && rm -rf /var/lib/apt/lists/*

# The repo's rust-toolchain.toml also asks for the wasm target and two
# components; the relay needs none of them, so pin the image's own toolchain.
ENV RUSTUP_TOOLCHAIN=1.100.1 \
    CARGO_TARGET_DIR=/build/target
WORKDIR /src
COPY . .

# The cache mounts keep cargo's registry and the target dir between builds; the
# target dir is not part of the image, so the binary is copied out before this
# step ends.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --locked --profile relay -p pms-relay \
    && install -D /build/target/relay/pms-relay /out/pms-relay

# gcr.io/distroless/cc-debian13:nonroot, multi-arch index digest read 2026-12-20.
# It has CA certificates (/etc/ssl/certs/ca-certificates.crt) and the nonroot user.
FROM gcr.io/distroless/cc-debian13:nonroot@sha256:147226966a55b5d45e282d5c504872f2b0abcc2ef2a3a7eba44f8e175f872bdd

COPY --from=build /out/pms-relay /pms-relay
USER nonroot
EXPOSE 8080
ENTRYPOINT ["/pms-relay"]
CMD ["serve"]
