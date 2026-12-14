FROM golang:1.27 AS build
WORKDIR /src
COPY go.mod go.sum *.go ./
RUN CGO_ENABLED=0 go build -trimpath -o /relay .

FROM scratch
COPY --from=build /relay /relay
USER 65532:65532
EXPOSE 47400
HEALTHCHECK --interval=30s --timeout=5s CMD ["/relay", "-probe", "http://127.0.0.1:47401/healthz"]
ENTRYPOINT ["/relay"]
CMD ["-cert", "/config/relay.crt", "-key", "/config/relay.key", "-allow", "/config/allow.txt", "-health", "127.0.0.1:47401"]
