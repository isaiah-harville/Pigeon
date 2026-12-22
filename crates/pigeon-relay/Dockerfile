# Build the relay, then ship just the binary on distroless (glibc) — small,
# multi-arch (amd64/arm64), and runs as a non-root user with no shell.
FROM rust:1.100.0-slim-bookworm AS build
WORKDIR /src

# Optimize for speed: ML-DSA-65 verification is the relay's main CPU cost, and
# a size build ("z") runs it at about a third of the speed. These replace
# Cargo.toml profile settings so the relay can also live cleanly inside the
# repository workspace.
ENV CARGO_PROFILE_RELEASE_STRIP=true \
    CARGO_PROFILE_RELEASE_LTO=true \
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1 \
    CARGO_PROFILE_RELEASE_OPT_LEVEL=3 \
    CARGO_PROFILE_RELEASE_PANIC=abort

COPY Cargo.toml Cargo.lock ./

# Every workspace member's manifest must be present for `--locked` to resolve
# the workspace, even though only the relay is built.
RUN --mount=type=bind,source=crates/pigeon-cli,target=/src/crates/pigeon-cli,readonly \
    --mount=type=bind,source=crates/pigeon-client,target=/src/crates/pigeon-client,readonly \
    --mount=type=bind,source=crates/pigeon-core,target=/src/crates/pigeon-core,readonly \
    --mount=type=bind,source=crates/pigeon-e2e,target=/src/crates/pigeon-e2e,readonly \
    --mount=type=bind,source=crates/pigeon-ffi,target=/src/crates/pigeon-ffi,readonly \
    --mount=type=bind,source=crates/pigeon-mesh,target=/src/crates/pigeon-mesh,readonly \
    --mount=type=bind,source=crates/pigeon-relay,target=/src/crates/pigeon-relay,readonly \
    cargo build --locked --release -p pigeon-relay
RUN mkdir -p /relay-state

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/pigeon-relay /usr/local/bin/pigeon-relay
COPY --from=build --chown=nonroot:nonroot /relay-state /var/lib/pigeon-relay
EXPOSE 8080
USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/pigeon-relay"]
