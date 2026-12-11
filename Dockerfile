FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/anneal /anneal
ENV ANNEAL_ADDR=0.0.0.0:8123
EXPOSE 8123
USER 65532:65532
ENTRYPOINT ["/anneal"]
