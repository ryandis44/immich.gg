# syntax=docker/dockerfile:1

FROM node:26.15.1-trixie-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json web/.npmrc ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM rust:1.100.1-slim-trixie AS server
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY .cargo .cargo
COPY src src
COPY migrations migrations
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked && cp target/release/immichgg /immichgg

FROM gcr.io/distroless/cc-debian13:nonroot
WORKDIR /app
COPY --from=server /immichgg /app/immichgg
COPY --from=web /web/build /app/web
ENV STATIC_DIR=/app/web
EXPOSE 8080 9090
HEALTHCHECK --interval=15s --timeout=5s --start-period=60s CMD ["/app/immichgg", "healthcheck"]
ENTRYPOINT ["/app/immichgg"]
