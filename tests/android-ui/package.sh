# Which Susanoo package the device suites drive, and where its components are.
#
# Sourced by tests/android-ui/game.sh (so every suite gets it). Nothing here
# touches a device.
#
#   SUSANOO_TEST_PACKAGE     the application id to test. Default dev.susanoo.app
#                            (the production package, unchanged). The only other
#                            value allowed is dev.susanoo.app.parity, the
#                            emulator-only validation clone. Any other value is
#                            refused (exit 2) before adb is called.
#   SERIAL                   must be an emulator (emulator-<n>). Physical devices
#                            and network serials (host:port) are refused by every
#                            suite; this is the target guard, not a preference.
#
# Derived (exported):
#   TEST_APP                 the selected package (pm, run-as, am, appops, paths)
#   TEST_NAMESPACE           dev.susanoo.app: the Java/Kotlin namespace, which the
#                            clone keeps (only the application id has a suffix)
#   TEST_LAUNCHER_CLASS      $TEST_NAMESPACE.launcher.LauncherActivity
#   TEST_ENGINE_CLASS        $TEST_NAMESPACE.engine.GameActivity
#   TEST_LAUNCHER_COMPONENT  $TEST_APP/$TEST_LAUNCHER_CLASS  (always the full class:
#                            the ".launcher" shorthand would expand under the clone)
#   TEST_ENGINE_COMPONENT    $TEST_APP/$TEST_ENGINE_CLASS
#
# Nothing in the suites installs, uninstalls or clears a package, so selecting
# the clone never wipes dev.susanoo.app's data or its installation.

SUSANOO_PACKAGE_DEFAULT=dev.susanoo.app
SUSANOO_PACKAGE_ALLOWED="dev.susanoo.app dev.susanoo.app.parity"
SUSANOO_NAMESPACE=dev.susanoo.app

# susanoo_guard_target: the serial must name an emulator. Exits 2 otherwise.
susanoo_guard_target() {
  local serial="${SERIAL:-emulator-5554}"
  case "$serial" in
    emulator-[0-9]*) ;;
    *)
      printf 'refusing to run against %s: the suites run on an emulator (emulator-<n>) only\n' "$serial" >&2
      exit 2
      ;;
  esac
}

# susanoo_select_package: validate SUSANOO_TEST_PACKAGE and export the derived
# names. Exits 2 for a package outside the allowlist.
susanoo_select_package() {
  local pkg="${SUSANOO_TEST_PACKAGE:-$SUSANOO_PACKAGE_DEFAULT}" allowed
  for allowed in $SUSANOO_PACKAGE_ALLOWED; do
    if [ "$pkg" = "$allowed" ]; then
      TEST_APP="$pkg"
      TEST_NAMESPACE="$SUSANOO_NAMESPACE"
      TEST_LAUNCHER_CLASS="$TEST_NAMESPACE.launcher.LauncherActivity"
      TEST_ENGINE_CLASS="$TEST_NAMESPACE.engine.GameActivity"
      TEST_LAUNCHER_COMPONENT="$TEST_APP/$TEST_LAUNCHER_CLASS"
      TEST_ENGINE_COMPONENT="$TEST_APP/$TEST_ENGINE_CLASS"
      export TEST_APP TEST_NAMESPACE TEST_LAUNCHER_CLASS TEST_ENGINE_CLASS \
        TEST_LAUNCHER_COMPONENT TEST_ENGINE_COMPONENT
      return 0
    fi
  done
  printf 'refusing SUSANOO_TEST_PACKAGE=%s: not allowlisted (allowed: %s)\n' "$pkg" "$SUSANOO_PACKAGE_ALLOWED" >&2
  exit 2
}

# susanoo_expand_component <text>: a component as the platform prints it, as the
# full "<package>/<class>" form. The platform's own shorthand ("pkg/.x.Y") is
# the package followed by the rest; a full class is kept as it is.
susanoo_expand_component() {
  local text="$1" pkg cls
  pkg="${text%%/*}"
  cls="${text#*/}"
  case "$cls" in
    .*) printf '%s/%s%s\n' "$pkg" "$pkg" "$cls" ;;
    *) printf '%s/%s\n' "$pkg" "$cls" ;;
  esac
}

susanoo_guard_target
susanoo_select_package
