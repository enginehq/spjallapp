# The program and the page, and nothing else: no shell, no other files.
# scripts/guests-for-host.sh puts both in this folder.
FROM scratch
ARG TARGETARCH
COPY spjalla-guests-${TARGETARCH} /spjalla-guests
COPY page /page
ENTRYPOINT ["/spjalla-guests"]
CMD ["/etc/guests.toml"]
