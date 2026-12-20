#!/usr/bin/env bash
set -euo pipefail

# Builds upstream wpa_supplicant + wpa_cli with Wi-Fi Aware (CONFIG_NAN,
# CONFIG_NAN_USD, CONFIG_PASN) and a small BEAM_NAN_WIPHY bootstrap patch
# inside a Fedora 45 Podman container using a cached builder image and named
# cache volume so no compilers or dev headers touch the host.

VOL="beam-nan-build"
OUT_DIR="${HOME}/.local/lib/beam"
BASE_IMAGE="${BEAM_NAN_BASE_IMAGE:-registry.fedoraproject.org/fedora:45}"
BUILDER_IMAGE="localhost/beam-nan-builder:f45"
HOSTAP_REF="${HOSTAP_REF:-main}"
HOSTAP_UPDATE="${HOSTAP_UPDATE:-0}"

podman volume exists "$VOL" || podman volume create "$VOL" >/dev/null
mkdir -p "$OUT_DIR"

if ! podman image exists "$BUILDER_IMAGE"; then
    echo "==> Building cached Podman builder image (${BUILDER_IMAGE})..."
    podman build -t "$BUILDER_IMAGE" -f - . <<EOF
FROM ${BASE_IMAGE}
RUN dnf install -y --setopt=install_weak_deps=False \
    gcc make git python3 pkgconf-pkg-config libnl3-devel openssl-devel dbus-devel readline-devel \
    && dnf clean all
EOF
fi

echo "==> Building NAN-enabled wpa_supplicant (${HOSTAP_REF}) inside Podman..."
podman run --rm \
    -v "${VOL}:/work" \
    -v "${OUT_DIR}:/out:Z" \
    -e "HOSTAP_REF=${HOSTAP_REF}" \
    -e "HOSTAP_UPDATE=${HOSTAP_UPDATE}" \
    "$BUILDER_IMAGE" \
    bash -euo pipefail -c '
        if [ ! -d /work/hostap/.git ]; then
            git clone --depth 1 --branch "$HOSTAP_REF" https://git.w1.fi/hostap.git/ /work/hostap
        elif [ "$HOSTAP_UPDATE" = "1" ]; then
            git -C /work/hostap fetch --depth 1 origin "$HOSTAP_REF"
            git -C /work/hostap checkout --force FETCH_HEAD
        fi

        # Only re-patch if BEAM_NAN_WIPHY is not already present (preserves incremental .o cache).
        if ! grep -q "BEAM_NAN_WIPHY" /work/hostap/src/drivers/driver_nl80211.c; then
            git -C /work/hostap checkout -- wpa_supplicant/main.c src/drivers/driver_nl80211.c
            python3 - <<PY
from pathlib import Path

# 1. wpa_supplicant/main.c: mark primary interface as nan_mgmt when BEAM_NAN_WIPHY is set.
main_path = Path("/work/hostap/wpa_supplicant/main.c")
main_src = main_path.read_text()
needle_main = "\tiface_count = 1;\n"
patch_main = """\tiface_count = 1;
#ifdef CONFIG_NAN
\tif (getenv("BEAM_NAN_WIPHY"))
\t\tifaces[0].nan_mgmt = true;
#endif /* CONFIG_NAN */
"""
assert needle_main in main_src, "main.c needle not found"
main_path.write_text(main_src.replace(needle_main, patch_main, 1))

# 2. src/drivers/driver_nl80211.c: create NL80211_IFTYPE_NAN wdev directly on BEAM_NAN_WIPHY
#    using a dedicated nl_nan socket with NL80211_ATTR_IFACE_SOCKET_OWNER.
drv_path = Path("/work/hostap/src/drivers/driver_nl80211.c")
drv_src = drv_path.read_text()
needle_drv = "\tbss->ifindex = if_nametoindex(bss->ifname);\n"
patch_drv = """#ifdef CONFIG_NAN
\tif (first && !drv->global->if_add_wdevid_set) {
\t\tconst char *beam_wiphy = getenv("BEAM_NAN_WIPHY");

\t\tif (beam_wiphy && beam_wiphy[0]) {
\t\t\tunsigned int wiphy_idx = (unsigned int) strtoul(beam_wiphy, NULL, 0);
\t\t\tstruct nl_msg *nan_msg;
\t\t\tstruct wiphy_idx_data wi;
\t\t\tint nan_ret;

\t\t\tunsetenv("BEAM_NAN_WIPHY");
\t\t\tos_memset(&wi, 0, sizeof(wi));
\t\t\tif (drv->global->nl_nan) {
\t\t\t\twpa_printf(MSG_ERROR, "nl80211: nl_nan socket already in use");
\t\t\t\treturn -1;
\t\t\t}
\t\t\tdrv->global->nl_nan = nl_create_handle(drv->global->nl_cb, "nan");
\t\t\tif (!drv->global->nl_nan)
\t\t\t\treturn -1;
\t\t\tnan_msg = nlmsg_alloc();
\t\t\tif (!nan_msg ||
\t\t\t    !nl80211_cmd(drv, nan_msg, 0, NL80211_CMD_NEW_INTERFACE) ||
\t\t\t    nla_put_u32(nan_msg, NL80211_ATTR_WIPHY, wiphy_idx) ||
\t\t\t    nla_put_string(nan_msg, NL80211_ATTR_IFNAME, bss->ifname) ||
\t\t\t    nla_put_u32(nan_msg, NL80211_ATTR_IFTYPE, NL80211_IFTYPE_NAN) ||
\t\t\t    nla_put_flag(nan_msg, NL80211_ATTR_IFACE_SOCKET_OWNER)) {
\t\t\t\tnlmsg_free(nan_msg);
\t\t\t\tnl_destroy_handles(&drv->global->nl_nan);
\t\t\t\treturn -1;
\t\t\t}
\t\t\tnan_ret = send_and_recv(drv, drv->global->nl_nan, nan_msg,
\t\t\t\t\t\tnetdev_info_handler, &wi, NULL, NULL, NULL);
\t\t\tif (nan_ret || !wi.wdev_id_set) {
\t\t\t\twpa_printf(MSG_ERROR,
\t\t\t\t\t   "nl80211: BEAM_NAN_WIPHY=%u failed to create NAN interface %s: %d (%s)",
\t\t\t\t\t   wiphy_idx, bss->ifname, nan_ret, strerror(-nan_ret));
\t\t\t\tnl_destroy_handles(&drv->global->nl_nan);
\t\t\t\treturn -1;
\t\t\t}
\t\t\tdrv->global->if_add_wdevid = wi.wdev_id;
\t\t\tdrv->global->if_add_wdevid_set = 1;
\t\t\tnl80211_register_eloop_read(&drv->global->nl_nan,
\t\t\t\t\t\t    wpa_driver_nl80211_event_receive,
\t\t\t\t\t\t    drv->global->nl_cb, 0);
\t\t\twpa_printf(MSG_INFO,
\t\t\t\t   "nl80211: BEAM_NAN_WIPHY=%u created NAN interface %s (wdev_id=0x%llx)",
\t\t\t\t   wiphy_idx, bss->ifname,
\t\t\t\t   (unsigned long long) wi.wdev_id);
\t\t}
\t}
#endif /* CONFIG_NAN */
\tbss->ifindex = if_nametoindex(bss->ifname);
"""
assert needle_drv in drv_src, "driver_nl80211.c needle not found"
drv_path.write_text(drv_src.replace(needle_drv, patch_drv, 1))
print("Applied BEAM_NAN_WIPHY patch cleanly.")
PY
        fi

        # Degrade gracefully when the kernel lacks NL80211_EXT_FEATURE_SECURE_NAN
        # and nl80211_key_allowed() rejects NEW_KEY on NL80211_IFTYPE_NAN.
        if ! grep -q "BEAM_NAN_IGTK_FALLBACK" /work/hostap/src/nan/nan.c; then
            git -C /work/hostap checkout -- src/nan/nan.c
            python3 - <<PY
from pathlib import Path

nan_path = Path("/work/hostap/src/nan/nan.c")
nan_src = nan_path.read_text()
needle_nan = """\tif (nan_gen_igtk(nan) < 0 || nan_gen_bigtk(nan) < 0) {
\t\tnan_stop(nan);
\t\treturn -1;
\t}"""
patch_nan = """\tif (nan_gen_igtk(nan) < 0 || nan_gen_bigtk(nan) < 0) {
\t\t/* BEAM_NAN_IGTK_FALLBACK: drivers without NL80211_EXT_FEATURE_SECURE_NAN
\t\t * reject NEW_KEY on NL80211_IFTYPE_NAN; continue without IGTK/BIGTK.
\t\t */
\t\twpa_printf(MSG_INFO,
\t\t\t   "NAN: Group key setup rejected by kernel; continuing without IGTK/BIGTK");
\t\tnan->cfg->security_capab &= ~NAN_CS_INFO_CAPA_GTK_SUPP_MASK;
\t\tnan->igtk.igtk_len = 0;
\t\tnan->igtk_id = 0;
\t\tnan->bigtk.bigtk_len = 0;
\t\tnan->bigtk_id = 0;
\t}"""
assert needle_nan in nan_src, "nan.c needle not found"
nan_path.write_text(nan_src.replace(needle_nan, patch_nan, 1))
print("Applied BEAM_NAN_IGTK_FALLBACK patch cleanly.")
PY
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
        install -m 755 wpa_supplicant /out/.beam-wpa-supplicant.new
        mv -f /out/.beam-wpa-supplicant.new /out/beam-wpa-supplicant
        install -m 755 wpa_cli /out/.beam-wpa-cli.new
        mv -f /out/.beam-wpa-cli.new /out/beam-wpa-cli
    '

echo "==> Installed:"
ls -lh "${OUT_DIR}/beam-wpa-supplicant" "${OUT_DIR}/beam-wpa-cli"
echo "==> Verifying BEAM_NAN_WIPHY, NAN, and IGTK fallback symbols:"
strings "${OUT_DIR}/beam-wpa-supplicant" | grep -E '^(BEAM_NAN_WIPHY|NAN_START|NAN_PUBLISH)$|continuing without IGTK/BIGTK' | sort -u || true
