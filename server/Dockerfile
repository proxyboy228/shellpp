# The Shell++ sync server image: a static musl binary on Alpine, run as an
# unprivileged user. Build from the repository root (the server depends on
# crates/sync-api):
#
#   docker build -f server/Dockerfile -t shellpp-server .
FROM rust:1.93-alpine@sha256:4fec02de605563c297c78a31064c8335bc004fa2b0bf406b1b99441da64e2d2d AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
# The path dependencies inherit fields from the client workspace.
COPY Cargo.toml Cargo.toml
RUN sed -i '/^members = \[/,/^\]/c\members = ["crates/sync-api", "crates/core", "crates/private-file"]' Cargo.toml \
    && sed -i '/^\[patch\.crates-io\]/,/^$/d' Cargo.toml
# Cargo resolves dev-dependencies even for a release build. Supply only
# their manifests and fail if either client crate is ever compiled.
COPY crates/core/Cargo.toml crates/core/
COPY crates/private-file/Cargo.toml crates/private-file/
RUN for crate in core private-file; do \
        mkdir -p "crates/$crate/src" && \
        echo 'compile_error!("client crate in server image build");' > "crates/$crate/src/lib.rs" || exit 1; \
    done
COPY crates/sync-api crates/sync-api
COPY server server
# The parallel jobs of the build, when given (`--build-arg BUILD_JOBS=3` on a
# shared machine); cargo's default otherwise.
ARG BUILD_JOBS
RUN cargo build --manifest-path server/Cargo.toml --locked --release --bin shellpp-server ${BUILD_JOBS:+--jobs "$BUILD_JOBS"} \
    && strip server/target/release/shellpp-server

FROM alpine:3.22@sha256:49340b346798875b5592e5d420241f2f9cfba5f47e62ebb1446a1b34734e898f
RUN addgroup -S -g 10001 shellpp && adduser -S -D -H -u 10001 -G shellpp shellpp \
    && mkdir /data && chown shellpp:shellpp /data
COPY --from=build /src/server/target/release/shellpp-server /usr/local/bin/shellpp-server
# The server's license and the notices of what its binary links (D225, item 14).
COPY server/LICENSE server/THIRD_PARTY_NOTICES.md /usr/share/doc/shellpp-server/
USER shellpp
WORKDIR /data
ENV SHELLPP_BIND=0.0.0.0:8080
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s CMD wget -qO- http://127.0.0.1:8080/healthz || exit 1
ENTRYPOINT ["shellpp-server"]
CMD ["serve"]
