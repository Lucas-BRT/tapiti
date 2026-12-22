# syntax=docker/dockerfile:1
#
# Multi-stage and cache friendly:
#   * tools are installed in their own stages, which rebuild only when a pinned version changes: cargo-chef and wasm-bindgen are the
#     binaries of their releases, checked against the SHA-256 written here; topcoat publishes none and is compiled;
#   * cargo-chef cooks the dependencies from a recipe of the manifests, so editing source code never recompiles them;
#   * the site (native, the `website` profile: size over speed, see Cargo.toml) and the lab's WebAssembly module build in parallel stages;
#   * every cargo call has --locked, and every tag and version is pinned (scripts/check-pins.sh looks for newer ones every week).

FROM rust:1.100.1-bookworm AS base
RUN rustup target add wasm32-unknown-unknown
WORKDIR /app

# ---- tools -------------------------------------------------------------------------------------------------
FROM base AS tool-chef
ARG CARGO_CHEF_VERSION=0.1.77
RUN set -eu; arch=$(uname -m); \
    case "$arch" in \
      x86_64) sum=a3733ab416c3ffddd37914cd13919ca05fee1a1cf654f3016dcfe7f399d89cd1 ;; \
      aarch64) sum=3bff2e7ff979db837c7e820dfd8d51d2d97b9c94283506c6e596ae4887ef178b ;; \
      *) echo "no cargo-chef binary for $arch" >&2; exit 1 ;; \
    esac; \
    curl -fsSL --retry 5 -o /tmp/chef.tar.xz "https://github.com/LukeMathWalker/cargo-chef/releases/download/v${CARGO_CHEF_VERSION}/cargo-chef-$arch-unknown-linux-musl.tar.xz"; \
    echo "$sum  /tmp/chef.tar.xz" | sha256sum -c -; \
    tar -xJf /tmp/chef.tar.xz -C /usr/local/cargo/bin --strip-components=1 --no-same-owner --wildcards '*/cargo-chef'; \
    rm /tmp/chef.tar.xz; cargo chef --version

FROM base AS tool-wasm-bindgen
ARG WASM_BINDGEN_VERSION=0.2.130
RUN set -eu; arch=$(uname -m); \
    case "$arch" in \
      x86_64) sum=9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f ;; \
      aarch64) sum=99ffc93ce80081b91632e2b539b782821a8f3439ab0fddc645287462b2f55d3d ;; \
      *) echo "no wasm-bindgen binary for $arch" >&2; exit 1 ;; \
    esac; \
    curl -fsSL --retry 5 -o /tmp/bindgen.tar.gz "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/${WASM_BINDGEN_VERSION}/wasm-bindgen-${WASM_BINDGEN_VERSION}-$arch-unknown-linux-musl.tar.gz"; \
    echo "$sum  /tmp/bindgen.tar.gz" | sha256sum -c -; \
    tar -xzf /tmp/bindgen.tar.gz -C /usr/local/cargo/bin --strip-components=1 --no-same-owner --wildcards '*/wasm-bindgen'; \
    rm /tmp/bindgen.tar.gz; wasm-bindgen --version

FROM base AS tool-topcoat
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked cargo install topcoat-cli --version 0.12.0 --locked

# ---- recipe: changes only when manifests or Cargo.lock change ------------------------------------------------
FROM tool-chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

# ---- the site: native binary + bundled assets --------------------------------------------------------------
FROM tool-chef AS site-build
COPY --from=planner /app/recipe.json recipe.json
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked cargo chef cook --profile website --locked --package tapiti-site --recipe-path recipe.json
COPY --from=tool-topcoat /usr/local/cargo/bin/topcoat /usr/local/cargo/bin/cargo-topcoat /usr/local/cargo/bin/
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    cargo build --profile website --locked -p tapiti-site \
 && topcoat asset bundle --profile website --package tapiti-site

# ---- the lab: WebAssembly modules (builds in parallel with the site) ---------------------------------------
FROM tool-chef AS wasm-build
COPY --from=planner /app/recipe.json recipe.json
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    cargo chef cook --release --locked --target wasm32-unknown-unknown --package tapiti-wasm --recipe-path recipe.json \
 && cargo chef cook --profile wasm-ui --locked --target wasm32-unknown-unknown --package tapiti-lab-web --recipe-path recipe.json
COPY --from=tool-wasm-bindgen /usr/local/cargo/bin/wasm-bindgen /usr/local/cargo/bin/
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked scripts/build-wasm.sh

# ---- runtime ---------------------------------------------------------------------------------------------
FROM debian:bookworm-20261218-slim AS runtime
WORKDIR /app
RUN useradd --system --no-create-home --uid 10001 tapiti
COPY --from=site-build /app/target/website/tapiti-site ./tapiti-site
COPY --from=site-build /app/target/website/assets ./assets
COPY --from=wasm-build /app/apps/site/pkg ./pkg
USER tapiti
# `topcoat::start` reads HOST and PORT; the lab's WebAssembly module is served from TAPITI_LAB_PKG.
ENV HOST=0.0.0.0 \
    PORT=8090 \
    TAPITI_LAB_PKG=/app/pkg
EXPOSE 8090
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["./tapiti-site", "--healthcheck"]
CMD ["./tapiti-site"]
