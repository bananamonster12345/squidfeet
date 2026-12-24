FROM node:24.24.0-alpine@sha256:deb5d6677935319519001805859a80efb24b45a7e9e291f574809f3b938eba6f AS web
WORKDIR /src
COPY package.json package-lock.json .npmrc ./
COPY web/package.json web/
RUN npm ci
COPY . .
RUN npm run build && node scripts/check-licences.mjs --notices /notices-web

FROM rust:1.100.1-alpine@sha256:1906bb6dd3d6de828a5b0707f06fb35c1f1de4e79c3bceb0193df54e7caa6d32 AS server
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
# The cache mounts keep compiled dependencies between builds, so only changed code is compiled again.
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked \
 && cp target/release/squidfeet /squidfeet \
 && target/release/notices > /notices-server

# The final image holds one static program and the web files. There is no shell and no package manager.
FROM scratch
COPY LICENSE /
COPY --from=web /notices-web /THIRD_PARTY_NOTICES_WEB
COPY --from=server /notices-server /THIRD_PARTY_NOTICES_SERVER
COPY --from=web /src/web/dist /web
COPY --from=server /squidfeet /squidfeet
ENV HOST=0.0.0.0 WEB_DIR=/web
USER 1000:1000
EXPOSE 8600
HEALTHCHECK --interval=10s --timeout=5s --start-period=30s --start-interval=1s CMD ["/squidfeet", "healthcheck"]
ENTRYPOINT ["/squidfeet"]
