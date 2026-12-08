# Shared Android ABI table, sourced by the Android build scripts.
#
# Input:  ABI (default arm64-v8a), API (default 28)
# Output: TRIPLE        target triple for --host / clang prefix
#
# arm64-v8a is what phones run; x86_64 is for the emulator, which runs it
# natively under KVM instead of translating ARM code.

ABI="${ABI:-arm64-v8a}"
API="${API:-28}"

case "$ABI" in
  arm64-v8a)
    TRIPLE=aarch64-linux-android
    ;;
  x86_64)
    TRIPLE=x86_64-linux-android
    ;;
  *)
    echo "unsupported ABI: $ABI (supported: arm64-v8a x86_64)" >&2
    exit 2
    ;;
esac
