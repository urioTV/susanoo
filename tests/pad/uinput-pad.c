/*
 * A virtual gamepad, for testing Susanoo's physical-pad support on the
 * emulator (or on a rooted device).
 *
 * It creates one input device through /dev/uinput, so the platform sees a real
 * gamepad: `dumpsys input` lists it with `Sources: KEYBOARD | GAMEPAD |
 * JOYSTICK`, its hot-plug arrives through the activity's input device listener,
 * its buttons arrive as key events and its stick as motion events — the whole
 * pipeline, not a shortcut into the application. Then it injects the script on
 * its command line and destroys the device.
 *
 *   uinput-pad sleep 500 btn south 1 sleep 200 btn south 0 \
 *              axis x 30000 sleep 300 axis x 0 sleep 1000 quit
 *
 * Commands:
 *   btn <name> <0|1>   south east north west tl tr select start mode
 *                      thumbl thumbr up down left right
 *   axis <name> <v>    x y (sticks, -32768..32767), z rz (triggers, 0..255),
 *                      hatx haty (D-pad as axes, -1..1)
 *   sleep <ms>
 *   wait <path>        block until <path> appears, then run its contents as
 *                      the rest of the script and stop (the wait file is
 *                      removed). This is the deterministic phase barrier: the
 *                      test writes the release/second press only once the game
 *                      is running again, instead of guessing a sleep.
 *   quit               stop injecting and remove the device
 *
 * The device is removed when the script ends, so a test that must keep the pad
 * attached ends with a long `sleep`.
 *
 * The vendor/product are deliberately not a console's (0x1209/0x0001): Android
 * picks a key layout file by vendor and product, and a well-known pad's layout
 * maps its own keys, not the generic `KEY_UP`/`KEY_DOWN` this device reports.
 * With no layout of its own the platform uses Generic.kl, which is what a real
 * pad's D-pad keys follow.
 */
#define _GNU_SOURCE
#include <fcntl.h>
#include <linux/input.h>
#include <linux/uinput.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static void die(const char *what) {
    perror(what);
    exit(1);
}

static void sleep_ms(long ms) {
    struct timespec ts = {ms / 1000, (ms % 1000) * 1000000L};
    nanosleep(&ts, NULL);
}

static void emit(int fd, int type, int code, int value) {
    struct input_event ev;
    memset(&ev, 0, sizeof ev);
    ev.type = type;
    ev.code = code;
    ev.value = value;
    if (write(fd, &ev, sizeof ev) != (ssize_t)sizeof ev) {
        die("write");
    }
    ev.type = EV_SYN;
    ev.code = SYN_REPORT;
    ev.value = 0;
    if (write(fd, &ev, sizeof ev) != (ssize_t)sizeof ev) {
        die("write syn");
    }
}

struct named {
    const char *name;
    int code;
};

static const struct named BUTTONS[] = {
    {"south", BTN_SOUTH}, {"east", BTN_EAST}, {"north", BTN_NORTH}, {"west", BTN_WEST},
    {"tl", BTN_TL},       {"tr", BTN_TR},     {"select", BTN_SELECT}, {"start", BTN_START},
    {"mode", BTN_MODE},   {"thumbl", BTN_THUMBL}, {"thumbr", BTN_THUMBR},
    {"up", KEY_UP},       {"down", KEY_DOWN}, {"left", KEY_LEFT},  {"right", KEY_RIGHT},
};

static const struct named AXES[] = {
    {"x", ABS_X}, {"y", ABS_Y}, {"z", ABS_Z}, {"rz", ABS_RZ},
    {"hatx", ABS_HAT0X}, {"haty", ABS_HAT0Y},
};

static int code_of(const struct named *table, size_t count, const char *name) {
    for (size_t i = 0; i < count; i++) {
        if (!strcmp(name, table[i].name)) {
            return table[i].code;
        }
    }
    fprintf(stderr, "unknown name: %s\n", name);
    exit(2);
}

static int run_script(int fd, char **tokens, int count) {
    for (int i = 0; i < count;) {
        if (!strcmp(tokens[i], "btn") && i + 2 < count) {
            emit(fd, EV_KEY, code_of(BUTTONS, sizeof BUTTONS / sizeof BUTTONS[0], tokens[i + 1]),
                 atoi(tokens[i + 2]));
            i += 3;
        } else if (!strcmp(tokens[i], "axis") && i + 2 < count) {
            emit(fd, EV_ABS, code_of(AXES, sizeof AXES / sizeof AXES[0], tokens[i + 1]),
                 atoi(tokens[i + 2]));
            i += 3;
        } else if (!strcmp(tokens[i], "sleep") && i + 1 < count) {
            sleep_ms(atol(tokens[i + 1]));
            i += 2;
        } else if (!strcmp(tokens[i], "wait") && i + 1 < count) {
            /* The phase barrier: wait for the test's file, then run it. */
            const char *path = tokens[i + 1];
            while (access(path, F_OK) != 0) {
                sleep_ms(50);
            }
            FILE *file = fopen(path, "r");
            if (file == NULL) {
                die("open wait file");
            }
            static char buffer[4096];
            size_t bytes = fread(buffer, 1, sizeof buffer - 1, file);
            fclose(file);
            unlink(path);
            buffer[bytes] = 0;
            static char *next[128];
            int next_count = 0;
            for (char *token = strtok(buffer, " \t\r\n"); token != NULL && next_count < 128;
                 token = strtok(NULL, " \t\r\n")) {
                next[next_count++] = token;
            }
            return run_script(fd, next, next_count);
        } else if (!strcmp(tokens[i], "quit")) {
            break;
        } else {
            fprintf(stderr, "bad command: %s\n", tokens[i]);
            return 2;
        }
    }
    return 0;
}

int main(int argc, char **argv) {
    int fd = open("/dev/uinput", O_WRONLY | O_NONBLOCK);
    if (fd < 0) {
        die("open /dev/uinput");
    }

    ioctl(fd, UI_SET_EVBIT, EV_KEY);
    ioctl(fd, UI_SET_EVBIT, EV_ABS);
    ioctl(fd, UI_SET_EVBIT, EV_SYN);
    for (size_t i = 0; i < sizeof BUTTONS / sizeof BUTTONS[0]; i++) {
        ioctl(fd, UI_SET_KEYBIT, BUTTONS[i].code);
    }

    for (size_t i = 0; i < sizeof AXES / sizeof AXES[0]; i++) {
        ioctl(fd, UI_SET_ABSBIT, AXES[i].code);
        struct uinput_abs_setup setup;
        memset(&setup, 0, sizeof setup);
        setup.code = AXES[i].code;
        if (AXES[i].code == ABS_X || AXES[i].code == ABS_Y) {
            // A stick: full travel, with the fuzz and flat a real one has.
            setup.absinfo.minimum = -32768;
            setup.absinfo.maximum = 32767;
            setup.absinfo.fuzz = 16;
            setup.absinfo.flat = 128;
        } else if (AXES[i].code == ABS_HAT0X || AXES[i].code == ABS_HAT0Y) {
            setup.absinfo.minimum = -1;
            setup.absinfo.maximum = 1;
        } else {
            setup.absinfo.minimum = 0;
            setup.absinfo.maximum = 255;
        }
        if (ioctl(fd, UI_ABS_SETUP, &setup) < 0) {
            die("UI_ABS_SETUP");
        }
    }

    struct uinput_setup setup;
    memset(&setup, 0, sizeof setup);
    setup.id.bustype = BUS_USB;
    setup.id.vendor = 0x1209;
    setup.id.product = 0x0001;
    setup.id.version = 0x0110;
    snprintf(setup.name, UINPUT_MAX_NAME_SIZE, "Susanoo test gamepad");
    if (ioctl(fd, UI_DEV_SETUP, &setup) < 0) {
        die("UI_DEV_SETUP");
    }
    if (ioctl(fd, UI_DEV_CREATE) < 0) {
        die("UI_DEV_CREATE");
    }
    /* The platform's InputReader needs a moment to notice a new device. */
    sleep_ms(300);

    int status = run_script(fd, argv + 1, argc - 1);
    if (status != 0) {
        ioctl(fd, UI_DEV_DESTROY);
        close(fd);
        return status;
    }

    /* Let the platform drain the last events before the device goes away:
     * InputReader can still be holding a key-up, and destroying the device
     * before it is read loses that release (the application then sees a
     * press without its up, which is exactly what a test must not do). */
    sleep_ms(800);
    ioctl(fd, UI_DEV_DESTROY);
    close(fd);
    return 0;
}
