# The program and the page, and nothing else: no shell, no other files.
# scripts/program-for-host.sh puts both in this folder.
FROM scratch
ARG TARGETARCH
COPY spjallapp-host-${TARGETARCH} /spjallapp-host
COPY page /page
ENTRYPOINT ["/spjallapp-host"]
CMD ["/etc/spjallapp.toml"]
