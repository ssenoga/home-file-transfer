FROM rust:1.100-slim-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --locked --release --no-default-features \
    && mkdir -p /data/.home-file-transfer

FROM gcr.io/distroless/cc-debian13:nonroot
ENV HOME=/data
COPY --from=build --chown=65532:65532 /data /data
COPY --from=build /build/target/release/home-file-transfer /homedrop
COPY LICENSE /LICENSE
USER 65532:65532
ENTRYPOINT ["/homedrop"]
