# The program and the page, and nothing else: no shell, no other files.
# scripts/program-for-host.sh puts both in this folder.
FROM scratch
ARG TARGETARCH
COPY spjalla-host-${TARGETARCH} /spjalla-host
COPY page /page
ENTRYPOINT ["/spjalla-host"]
CMD ["/etc/spjalla.toml"]
