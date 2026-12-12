# Purpose: Build an unprivileged Jcode execution worker with a private workspace.
FROM ubuntu:24.04
COPY jcode /usr/local/bin/jcode
RUN chmod 0555 /usr/local/bin/jcode && mkdir /workspace && chown 65532:65532 /workspace && chmod 700 /workspace && /usr/local/bin/jcode --version
USER 65532:65532
WORKDIR /workspace
