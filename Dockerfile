# syntax=docker/dockerfile:1
#
# A small image with the weavon program. The pandoc command in the image runs
# weavon in Pandoc 3.15 mode.
#
#   docker run --rm --user "$(id -u):$(id -g)" -v "$PWD:/data" ghcr.io/weavon/weavon notes.md -o notes.pdf
#   docker run --rm --user "$(id -u):$(id -g)" -v "$PWD:/data" --entrypoint pandoc ghcr.io/weavon/weavon notes.md -o notes.html
#
# weavon server listens on 127.0.0.1:3030 by default, which a published port
# cannot reach. Give --host 0.0.0.0 to serve outside the container.
#
#   docker run -p 3030:3030 ghcr.io/weavon/weavon server --host 0.0.0.0
#
# The default build copies the static musl binary of a GitHub Release. It runs
# no program of the target platform, so a multi-platform build needs no emulator.
#
#   docker buildx build --platform linux/amd64,linux/arm64 --build-arg WEAVON_VERSION=v0.3.2 .
#
# WEAVON_SOURCE=source compiles the binary from this checkout instead.
#
#   docker build --build-arg WEAVON_SOURCE=source -t weavon:dev .

ARG WEAVON_VERSION=v0.3.2
ARG WEAVON_SOURCE=release
# Keep this value equal to the channel in rust-toolchain.toml. Docker uses the
# digest of the binary-source image, not its tag, so change that digest with it.
ARG RUST_VERSION=1.99.1

FROM --platform=$BUILDPLATFORM debian:12-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS binary-release
ARG WEAVON_VERSION
ARG TARGETARCH
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /work
RUN set -eu; \
    case "$TARGETARCH" in \
      amd64) target=x86_64-unknown-linux-musl ;; \
      arm64) target=aarch64-unknown-linux-musl ;; \
      *) echo "weavon: no release archive for the platform linux/$TARGETARCH" >&2; exit 1 ;; \
    esac; \
    name="weavon-$WEAVON_VERSION-$target"; \
    base="https://github.com/weavon/weavon/releases/download/$WEAVON_VERSION"; \
    curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "$name.tar.gz" "$base/$name.tar.gz"; \
    curl -fsSL --proto '=https' --tlsv1.2 --retry 3 -o "$name.tar.gz.sha256" "$base/$name.tar.gz.sha256"; \
    sha256sum -c "$name.tar.gz.sha256"; \
    tar --no-same-owner -xzf "$name.tar.gz"; \
    mkdir -p /out/bin /out/doc /out/data /out/tmp; \
    chmod 1777 /out/tmp; \
    mv "$name/weavon" /out/bin/weavon; \
    ln -s weavon /out/bin/pandoc; \
    cp -R "$name"/. /out/doc/

FROM rust:${RUST_VERSION}-bookworm@sha256:e6f2cff35d0f309acf8433b4f05878ed77092602c5065cc81801177da0bb3a9c AS binary-source
ARG TARGETARCH
RUN apt-get update \
 && apt-get install -y --no-install-recommends musl-tools \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
# --no-dynamic-linker removes the PT_INTERP header that musl-gcc.specs adds,
# so FROM scratch can start the program.
# dist-lib keeps panic = "unwind" so the HTTP server isolates panics with catch_unwind.
RUN set -eu; \
    case "$TARGETARCH" in \
      amd64) target=x86_64-unknown-linux-musl ;; \
      arm64) target=aarch64-unknown-linux-musl ;; \
      *) echo "weavon: no musl target for the platform linux/$TARGETARCH" >&2; exit 1 ;; \
    esac; \
    rustup target add "$target"; \
    TARGET_CC=musl-gcc cargo build --locked --profile dist-lib --target "$target" -p weavon-cli --bin weavon \
      --config "target.$target.linker = 'musl-gcc'" \
      --config "target.$target.rustflags = ['-C', 'link-arg=-Wl,--no-dynamic-linker']"; \
    mkdir -p /out/bin /out/doc /out/data /out/tmp; \
    chmod 1777 /out/tmp; \
    cp "target/$target/dist-lib/weavon" /out/bin/weavon; \
    ln -s weavon /out/bin/pandoc; \
    cp -R LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES.md third_party/licences /out/doc/

FROM binary-${WEAVON_SOURCE} AS binary

FROM scratch
ARG WEAVON_VERSION
LABEL io.modelcontextprotocol.server.name="io.github.weavon/weavon" \
      org.opencontainers.image.title="Weavon" \
      org.opencontainers.image.description="Convert documents between formats. The pandoc command runs Weavon in Pandoc 3.15 mode." \
      org.opencontainers.image.source="https://github.com/weavon/weavon" \
      org.opencontainers.image.licenses="MIT OR Apache-2.0" \
      org.opencontainers.image.version="${WEAVON_VERSION}"
COPY --from=binary /out/bin/ /usr/local/bin/
COPY --from=binary /out/doc/ /usr/share/doc/weavon/
COPY --from=binary --chown=65532:65532 /out/data/ /data/
# COPY --parents keeps the mode 1777 of /out/tmp. A COPY into /tmp/ makes /tmp with mode 755.
COPY --from=binary --parents /out/./tmp /
WORKDIR /data
USER 65532:65532
EXPOSE 3030
ENTRYPOINT ["weavon"]
CMD ["--help"]
