FROM golang:1.27 AS build
WORKDIR /src
COPY go.mod go.sum *.go ./
RUN CGO_ENABLED=0 go build -trimpath -o /server .
RUN install -d -o 65532 -g 65532 /out/data /out/shared

FROM scratch
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=build /server /server
COPY --from=build --chown=65532:65532 /out/ /
USER 65532:65532
EXPOSE 8443 47402
HEALTHCHECK --interval=30s --timeout=5s CMD ["/server", "-probe", "http://127.0.0.1:47403/healthz"]
ENTRYPOINT ["/server"]
