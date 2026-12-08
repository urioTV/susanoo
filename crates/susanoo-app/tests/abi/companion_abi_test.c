/*
 * The companion channel's host C-ABI, compiled by a C compiler against the header and
 * linked to the cdylib: constants, struct layout, exported symbols, and the argument and
 * no-snapshot paths. The read/submit round trip with tokens is exercised through the same
 * extern "C" functions in crates/susanoo-app/tests/companion_abi.rs (the game side there
 * is the publish the Ruby glue calls); no game-side C export exists or is needed.
 *
 * Built and run by run.sh; exits 0 when every check passes.
 */
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "susanoo_companion.h"

static int failures;

#define CHECK(cond)                                                      \
  do {                                                                   \
    if (!(cond)) {                                                       \
      fprintf(stderr, "%s:%d: FAILED: %s\n", __FILE__, __LINE__, #cond); \
      failures++;                                                        \
    }                                                                    \
  } while (0)

/* The layouts the Rust side pins (abi.rs: size_of checks). */
_Static_assert(sizeof(SusanooCompanionPick) == 32, "pick is 32 bytes");
_Static_assert(offsetof(SusanooCompanionPick, kind) == 0, "kind at 0");
_Static_assert(offsetof(SusanooCompanionPick, index) == 4, "index at 4");
_Static_assert(offsetof(SusanooCompanionPick, battler) == 8, "battler at 8");
_Static_assert(offsetof(SusanooCompanionPick, menu) == 12, "menu at 12");
_Static_assert(offsetof(SusanooCompanionPick, battle_id) == 16, "battle_id at 16");
_Static_assert(offsetof(SusanooCompanionPick, token) == 24, "token at 24");
_Static_assert(sizeof(SusanooCompanionSnapshot) == 48, "snapshot header is 48 bytes");
_Static_assert(offsetof(SusanooCompanionSnapshot, len) == 24, "len at 24");

int main(void) {
  /* Constants the Rust side defines. */
  CHECK(susanoo_companion_protocol() == SUSANOO_COMPANION_PROTOCOL);
  CHECK(SUSANOO_COMPANION_PROTOCOL == 1u);
  CHECK(SUSANOO_COMPANION_MAX_SNAPSHOT_BYTES == 262144u);
  CHECK(SUSANOO_COMPANION_READ_UNCHANGED == 1);
  CHECK(SUSANOO_COMPANION_READ_NONE == -1);
  CHECK(SUSANOO_COMPANION_PANIC == -100);
  CHECK(SUSANOO_COMPANION_REFUSED_NO_SNAPSHOT == -20);
  CHECK(SUSANOO_COMPANION_REFUSED_PROTOCOL == -27);
  CHECK(SUSANOO_COMPANION_REFUSED_INCARNATION == -31);
  CHECK(SUSANOO_COMPANION_REFUSED_BATTLER_CHANGED == -32);
  CHECK(SUSANOO_COMPANION_NO_BATTLER == -1);
  CHECK(SUSANOO_COMPANION_MENU_BAG == 4u);

  /* The request side: the well-known codes, the range's end, one code per outcome,
   * and the answer codes. */
  CHECK(SUSANOO_COMPANION_REQUEST_MAX == 1023u);
  CHECK(SUSANOO_COMPANION_REQUEST_SAVE == 1u);
  CHECK(SUSANOO_COMPANION_REQUEST_HEAL == 2u);
  CHECK(SUSANOO_COMPANION_REQUEST_PC == 3u);
  CHECK(SUSANOO_COMPANION_REQUEST_FLY == 4u);
  CHECK(SUSANOO_COMPANION_REQUEST_FLASH == 5u);
  CHECK(SUSANOO_COMPANION_REQUEST_REPEL == 6u);
  CHECK(SUSANOO_COMPANION_REQUEST_BIKE == 7u);
  CHECK(SUSANOO_COMPANION_REQUEST_ROD == 8u);
  CHECK(SUSANOO_COMPANION_REQUEST_WILD == 9u);
  CHECK(SUSANOO_COMPANION_REQUEST_ACCEPTED == 0);
  CHECK(SUSANOO_COMPANION_REQUEST_PENDING == 1);
  CHECK(SUSANOO_COMPANION_REQUEST_BUSY == -40);
  CHECK(SUSANOO_COMPANION_REQUEST_UNKNOWN == -41);
  CHECK(SUSANOO_COMPANION_REQUEST_NO_GAME == -42);
  CHECK(SUSANOO_COMPANION_REQUEST_ANSWERED == 0);
  CHECK(SUSANOO_COMPANION_ANSWER_OK == 0);
  CHECK(SUSANOO_COMPANION_ANSWER_NOT_NOW == -1);
  CHECK(SUSANOO_COMPANION_ANSWER_UNSUPPORTED == -2);
  CHECK(SUSANOO_COMPANION_ANSWER_FAILED == -3);
  CHECK(SUSANOO_COMPANION_ANSWER_EXPIRED == -4);

  /* Nothing published yet: read says so and writes nothing. */
  uint8_t buf[1024];
  SusanooCompanionSnapshot header;
  memset(&header, 0xAB, sizeof header);
  SusanooCompanionSnapshot before = header;
  CHECK(susanoo_companion_read(0, buf, sizeof buf, &header) == SUSANOO_COMPANION_READ_NONE);
  CHECK(memcmp(&header, &before, sizeof header) == 0);

  /* Bad arguments are reported, never dereferenced. */
  CHECK(susanoo_companion_read(0, buf, sizeof buf, NULL) == SUSANOO_COMPANION_BAD_ARGUMENT);
  CHECK(susanoo_companion_read(0, NULL, 8, &header) == SUSANOO_COMPANION_BAD_ARGUMENT);
  CHECK(susanoo_companion_submit(NULL) == SUSANOO_COMPANION_BAD_ARGUMENT);

  /* A pick with no snapshot is refused, not queued. */
  SusanooCompanionPick pick = {.kind = SUSANOO_COMPANION_FIGHT, .index = 0,
                               .battler = 0, .menu = SUSANOO_COMPANION_MENU_FIGHT,
                               .battle_id = 5, .token = 1};
  CHECK(susanoo_companion_submit(&pick) == SUSANOO_COMPANION_REFUSED_NO_SNAPSHOT);
  pick.menu = 0;
  CHECK(susanoo_companion_submit(&pick) == SUSANOO_COMPANION_BAD_CODE);
  pick.menu = SUSANOO_COMPANION_MENU_FIGHT;
  pick.battler = -2;
  CHECK(susanoo_companion_submit(&pick) == SUSANOO_COMPANION_BAD_CODE);
  pick.battler = 0;

  /* Size query on an empty channel. */
  SusanooCompanionSnapshot size_only = {0};
  CHECK(susanoo_companion_read(0, NULL, 0, &size_only) == SUSANOO_COMPANION_READ_NONE);

  /* Requests: a null id is refused, a code outside 1..MAX is refused before a
   * write, and an in-range code with no taker (and so no game) queues nothing. The
   * whole round trip (queue, take, answer) is in companion_request_abi.rs: it needs
   * the game side. */
  uint64_t id = 1234;
  CHECK(susanoo_companion_request(SUSANOO_COMPANION_REQUEST_SAVE, 0, NULL) ==
        SUSANOO_COMPANION_BAD_ARGUMENT);
  CHECK(susanoo_companion_request(0, 0, &id) == SUSANOO_COMPANION_BAD_CODE);
  CHECK(susanoo_companion_request(SUSANOO_COMPANION_REQUEST_MAX + 1u, 0, &id) ==
        SUSANOO_COMPANION_BAD_CODE);
  CHECK(susanoo_companion_request(UINT32_MAX, 0, &id) == SUSANOO_COMPANION_BAD_CODE);
  CHECK(id == 1234);
  CHECK(susanoo_companion_request(SUSANOO_COMPANION_REQUEST_SAVE, 0, &id) ==
        SUSANOO_COMPANION_REQUEST_NO_GAME);
  CHECK(susanoo_companion_request(SUSANOO_COMPANION_REQUEST_HEAL, 0, &id) ==
        SUSANOO_COMPANION_REQUEST_NO_GAME);
  CHECK(susanoo_companion_request(SUSANOO_COMPANION_REQUEST_PC, 0, &id) ==
        SUSANOO_COMPANION_REQUEST_NO_GAME);
  /* Any code in range is carried with its argument: the core never interprets it. */
  CHECK(susanoo_companion_request(SUSANOO_COMPANION_REQUEST_FLY, 12, &id) ==
        SUSANOO_COMPANION_REQUEST_NO_GAME);
  CHECK(susanoo_companion_request(SUSANOO_COMPANION_REQUEST_WILD, 1, &id) ==
        SUSANOO_COMPANION_REQUEST_NO_GAME);
  CHECK(susanoo_companion_request(SUSANOO_COMPANION_REQUEST_MAX, 0, &id) ==
        SUSANOO_COMPANION_REQUEST_NO_GAME);
  CHECK(susanoo_companion_request(500, -7, &id) == SUSANOO_COMPANION_REQUEST_NO_GAME);
  CHECK(susanoo_companion_request_result(1234, NULL) == SUSANOO_COMPANION_BAD_ARGUMENT);
  int32_t answer = 99;
  CHECK(susanoo_companion_request_result(1234, &answer) ==
        SUSANOO_COMPANION_REQUEST_UNKNOWN);
  CHECK(answer == 99);

  if (failures) {
    fprintf(stderr, "%d check(s) failed\n", failures);
    return 1;
  }
  printf("companion_abi_test: all checks passed\n");
  return 0;
}
