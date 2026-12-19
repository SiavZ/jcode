# Purpose: Build an unprivileged Jcode execution worker with a private workspace.
# Invariants: Verify the supplied executable and select UID and GID 65532 with a mode 0700 workspace.
# Outbound module/file tree:
# packaging/elastic-sandbox/Dockerfile
# ├── external: jcode binary [build]
# └── external: ubuntu:24.04 [build]
FROM ubuntu:24.04
COPY jcode /usr/local/bin/jcode
RUN chmod 0555 /usr/local/bin/jcode && mkdir /workspace && chown 65532:65532 /workspace && chmod 700 /workspace && /usr/local/bin/jcode --version
USER 65532:65532
WORKDIR /workspace
