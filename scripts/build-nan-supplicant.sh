#!/usr/bin/env bash
set -euo pipefail

# Builds upstream wpa_supplicant + wpa_cli with Wi-Fi Aware (CONFIG_NAN,
# CONFIG_NAN_USD, CONFIG_PASN) inside a Fedora 45 Podman container using a
# named cache volume so no compilers or dev headers touch the host.

VOL="beam-nan-build"
OUT_DIR="${HOME}/.local/lib/beam"
BASE_IMAGE="${BEAM_NAN_BASE_IMAGE:-registry.fedoraproject.org/fedora:45}"
HOSTAP_REF="${HOSTAP_REF:-main}"

podman volume exists "$VOL" || podman volume create "$VOL" >/dev/null
mkdir -p "$OUT_DIR"

echo "==> Building NAN-enabled wpa_supplicant (${HOSTAP_REF}) inside Podman..."
podman run --rm \
    -v "${VOL}:/work" \
    -v "${OUT_DIR}:/out:Z" \
    -e "HOSTAP_REF=${HOSTAP_REF}" \
    "$BASE_IMAGE" \
    bash -euo pipefail -c '
        dnf install -y --setopt=install_weak_deps=False \
            gcc make git pkgconf-pkg-config libnl3-devel openssl-devel dbus-devel readline-devel >/dev/null

        if [ ! -d /work/hostap/.git ]; then
            git clone --depth 1 --branch "$HOSTAP_REF" https://git.w1.fi/hostap.git/ /work/hostap
        else
            git -C /work/hostap fetch --depth 1 origin "$HOSTAP_REF"
            git -C /work/hostap checkout --force FETCH_HEAD
        fi

        cd /work/hostap/wpa_supplicant
        cp defconfig .config

        set_opt() {
            local key="$1"
            local val="$2"
            if grep -qE "^#?${key}=" .config; then
                sed -i "s|^#\?${key}=.*|${key}=${val}|" .config
            else
                echo "${key}=${val}" >> .config
            fi
        }

        set_opt CONFIG_DRIVER_NL80211 y
        set_opt CONFIG_CTRL_IFACE y
        set_opt CONFIG_CTRL_IFACE_UNIX y
        set_opt CONFIG_READLINE y
        set_opt CONFIG_IEEE80211AX y
        set_opt CONFIG_SAE y
        set_opt CONFIG_PASN y
        set_opt CONFIG_NAN y
        set_opt CONFIG_NAN_USD y
        set_opt CONFIG_TLS openssl
        set_opt CONFIG_LIBNL32 y

        make -j"$(nproc)" wpa_supplicant wpa_cli
        install -m 755 wpa_supplicant /out/beam-wpa-supplicant
        install -m 755 wpa_cli /out/beam-wpa-cli
    '

echo "==> Installed:"
ls -lh "${OUT_DIR}/beam-wpa-supplicant" "${OUT_DIR}/beam-wpa-cli"
echo "==> Verifying NAN/PASN symbols:"
strings "${OUT_DIR}/beam-wpa-supplicant" | grep -E '^(NAN_START|NAN_PUBLISH|NAN_SUBSCRIBE|PASN)$' | sort -u || true
