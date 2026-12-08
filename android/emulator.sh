#!/usr/bin/env bash
# Manages the Susanoo test emulator.
#
#   android/emulator.sh create              create the AVD (done by start)
#   android/emulator.sh start [--window]    boot it; headless by default
#   android/emulator.sh stop
#   android/emulator.sh push-game DIR       copy a game folder to the device
#
# `SUSANOO_EMULATOR_NO_VULKAN=1 android/emulator.sh start` boots the guest
# without its Vulkan driver (GLES only): that is the real, not simulated, way to
# see the renderer fall back to OpenGL ES (`docs/renderer.md`, *Backends*).
# `SUSANOO_EMULATOR_GPU=angle_indirect` (or `swiftshader_indirect`, the default)
# picks the guest's GLES renderer.
#
# Run inside `nix develop .#emulator`. The AVD mimics a Pixel 10 Pro XL screen
# (1080x2404 @ 390 dpi) so layouts match the real phone.
set -euo pipefail

: "${SUSANOO_EMULATOR_SDK:?run inside 'nix develop .#emulator'}"
: "${ANDROID_AVD_HOME:?run inside 'nix develop .#emulator'}"

SDK="$SUSANOO_EMULATOR_SDK"
API="${SUSANOO_EMULATOR_API:-35}"
NAME="susanoo"
AVD_DIR="$ANDROID_AVD_HOME/$NAME.avd"
PORT=5554
SERIAL="emulator-$PORT"
LOG="$ANDROID_EMULATOR_HOME/emulator.log"

# Where MainActivity currently looks for the game (shared storage).
DEVICE_GAMES="/sdcard/Gmaes/RPGMaker"

export ANDROID_SDK_ROOT="$SDK"
export ANDROID_HOME="$SDK"

create() {
  [ -f "$AVD_DIR/config.ini" ] && return 0
  local sysdir="system-images/android-$API/google_apis/x86_64/"
  [ -d "$SDK/$sysdir" ] || { echo "system image missing: $SDK/$sysdir" >&2; exit 1; }

  mkdir -p "$AVD_DIR"
  cat >"$ANDROID_AVD_HOME/$NAME.ini" <<EOF
avd.ini.encoding=UTF-8
path=$AVD_DIR
path.rel=avd/$NAME.avd
target=android-$API
EOF
  cat >"$AVD_DIR/config.ini" <<EOF
AvdId=$NAME
avd.ini.displayname=Susanoo
abi.type=x86_64
hw.cpu.arch=x86_64
hw.cpu.ncore=4
hw.ramSize=4096
vm.heapSize=512
image.sysdir.1=$sysdir
tag.id=google_apis
tag.display=Google APIs
PlayStore.enabled=false
disk.dataPartition.size=16G
hw.lcd.width=1080
hw.lcd.height=2404
hw.lcd.density=390
hw.keyboard=yes
hw.gpu.enabled=yes
hw.gpu.mode=auto
hw.audioOutput=yes
hw.sensors.orientation=yes
showDeviceFrame=no
fastboot.forceColdBoot=no
EOF
  echo "==> created AVD $NAME in $AVD_DIR"
}

wait_boot() {
  echo "==> waiting for $SERIAL to boot"
  adb -s "$SERIAL" wait-for-device
  for _ in $(seq 1 180); do
    if [ "$(adb -s "$SERIAL" shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ]; then
      echo "==> $SERIAL booted"
      return 0
    fi
    sleep 2
  done
  echo "boot timed out; see $LOG" >&2
  exit 1
}

start() {
  create
  if adb devices | grep -q "^$SERIAL"; then
    echo "==> $SERIAL already running"
    return 0
  fi
  local args=(-avd "$NAME" -port "$PORT" -no-snapshot-save -no-boot-anim -no-audio)
  if [ "${SUSANOO_EMULATOR_NO_VULKAN:-0}" = "1" ]; then
    # The guest's Vulkan ICD is left without a physical device, so a driver
    # probe finds no Vulkan adapter and OpenGL ES is what remains.
    args+=(-feature -Vulkan)
  fi
  if [ "${1:-}" = "--window" ]; then
    args+=(-gpu host)
  else
    # swiftshader renders Vulkan in software without needing a display.
    # `SUSANOO_EMULATOR_GPU=angle_indirect` switches the guest's GLES
    # implementation, which is how the OpenGL ES fallback is tried on more
    # than one emulator renderer.
    args+=(-no-window -gpu "${SUSANOO_EMULATOR_GPU:-swiftshader_indirect}")
  fi
  mkdir -p "$(dirname "$LOG")"
  echo "==> starting emulator (log: $LOG)"
  nohup "$SDK/emulator/emulator" "${args[@]}" >"$LOG" 2>&1 &
  wait_boot
}

stop() {
  adb -s "$SERIAL" emu kill 2>/dev/null || true
}

push_game() {
  local dir="${1:?usage: push-game DIR}"
  [ -f "$dir/Game.ini" ] || { echo "not a game folder (no Game.ini): $dir" >&2; exit 1; }
  local name
  name="$(basename "$dir")"
  adb -s "$SERIAL" shell mkdir -p "$DEVICE_GAMES"
  echo "==> pushing $dir -> $DEVICE_GAMES/$name"
  adb -s "$SERIAL" push --sync "$dir" "$DEVICE_GAMES/"
}

case "${1:-}" in
  create) create ;;
  start) start "${2:-}" ;;
  stop) stop ;;
  push-game) push_game "${2:-}" ;;
  *)
    echo "usage: $0 {create|start [--window]|stop|push-game DIR}" >&2
    exit 2
    ;;
esac
