FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
    qemu-system-x86 qemu-utils ovmf cloud-image-utils genisoimage \
    && rm -rf /var/lib/apt/lists/*
ENTRYPOINT ["bash", "/fixtures/host-run.sh"]
