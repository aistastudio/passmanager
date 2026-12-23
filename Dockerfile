FROM rust:1.94.0-bookworm AS rust
WORKDIR /build
ENV CARGO_BUILD_JOBS=4

FROM rust AS server
COPY sync-protocol/ sync-protocol/
COPY server/ server/
# Docker tracks content, Cargo checks mtimes. Refresh local crates when this layer
# changes so an older checkout cannot reuse newer binaries from the target cache.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/server/target \
    touch sync-protocol/src/lib.rs server/src/lib.rs server/src/main.rs && \
    cargo build --locked --release --manifest-path server/Cargo.toml && \
    cp server/target/release/passmanager-sync-server /passmanager-sync-server

FROM rust AS auth
RUN rustup target add wasm32-unknown-unknown
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo install wasm-bindgen-cli --version 0.2.114 --locked
COPY sync-protocol/ sync-protocol/
COPY web/auth/ web/auth/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/web/auth/target \
    touch sync-protocol/src/lib.rs web/auth/src/lib.rs && \
    cargo build --locked --release --target wasm32-unknown-unknown --manifest-path web/auth/Cargo.toml && \
    wasm-bindgen --target web --out-dir /generated --out-name auth \
    web/auth/target/wasm32-unknown-unknown/release/passmanager_web_auth.wasm

FROM node:24-bookworm-slim AS ui
WORKDIR /build
RUN npm install -g pnpm@12.30.1
COPY package.json pnpm-lock.yaml ./
COPY admin/package.json admin/pnpm-lock.yaml admin/pnpm-workspace.yaml admin/
RUN pnpm install --frozen-lockfile && pnpm --dir admin install --frozen-lockfile
COPY i18n/ i18n/
COPY admin/ admin/
RUN pnpm --dir admin build
COPY tsconfig*.json ./
COPY src-tauri/icons/64x64.png src-tauri/icons/
COPY design/ design/
COPY web/ web/
COPY --from=auth /generated/ web/generated/
RUN pnpm exec tsc --project web/tsconfig.json && pnpm exec vite build web

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && \
    rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=server /passmanager-sync-server /usr/local/bin/
COPY --from=ui /build/admin/dist/ admin/dist/
COPY --from=ui /build/web/dist/ web/dist/
USER 10001:10001
ENV BIND=0.0.0.0:8787
EXPOSE 8787
HEALTHCHECK --interval=10s --timeout=4s --start-period=10s --retries=6 \
    CMD ["curl", "-fsS", "http://127.0.0.1:8787/v1/health"]
ENTRYPOINT ["passmanager-sync-server"]
