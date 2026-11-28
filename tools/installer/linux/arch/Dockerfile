# makepkg for the Arch Linux package (build-linux.sh). The official image is x86_64 only.
FROM --platform=linux/amd64 archlinux:latest
# pacman 7 downloads as a sandboxed user, which fails in containers (seccomp under Docker
# Desktop's emulation): "error restricting syscalls via seccomp". Not needed on a real system.
RUN sed -i '/^\[options\]/a DisableSandbox' /etc/pacman.conf \
    && pacman -Syu --noconfirm --needed fakeroot binutils && pacman -Scc --noconfirm \
    && useradd --create-home builder
