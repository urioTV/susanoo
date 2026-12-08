/*
 * The companion channel's C-ABI, from a C compiler: the header's constants and
 * struct layout, and the calls that need no game (no snapshot yet). The game's
 * side (a published snapshot, a pick taken in the battle) is covered by the Rust
 * tests (crates/susanoo-app/tests/companion_abi.rs, companion_channel_vm.rs).
 *
 * Built and run by run.sh; exits 0 when every check passes.
 */
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "susanoo_companion.h"

static int failures;

#define CHECK(cond)                                                        \
  do {                                                                     \
    if (!(cond)) {                                                         \
      fprintf(stderr, "%s:%d: FAILED: %s\n", __FILE__, __LINE__, #cond);   \
      failures++;                                                          \
    }                                                                      \
  } while (0)

/* The layout the Rust side pins (abi.rs, SusanooCompanionPick). */
_Static_assert(sizeof(SusanooCompanionPick) == 24, "pick is 24 bytes");
_Static_assert(offsetof(SusanooCompanionPick, kind) == 0, "kind at 0");
_Static_assert(offsetof(SusanooCompanionPick, index) == 4, "index at 4");
_Static_assert(offsetof(SusanooCompanionPick, battle_id) == 8, "battle_id at 8");
_Static_assert(offsetof(SusanooCompanionPick, menu) == 16, "menu at 16");
_Static_assert(sizeof(SusanooCompanionContext) == 24, "context is 24 bytes");
_Static_assert(sizeof(SusanooCompanionGameState) == 24, "game state is 24 bytes");

int main(void) {
  /* Constants the Rust side defines. */
  CHECK(susanoo_companion_protocol() == SUSANOO_COMPANION_PROTOCOL);
  CHECK(SUSANOO_COMPANION_PROTOCOL == 1u);
  CHECK(SUSANOO_COMPANION_MAX_SNAPSHOT_BYTES == 262144u);
  CHECK(SUSANOO_COMPANION_READ_UNCHANGED == 1);
  CHECK(SUSANOO_COMPANION_READ_NONE == -1);
  CHECK(SUSANOO_COMPANION_PANIC == -100);
  CHECK(SUSANOO_COMPANION_REFUSED_NO_SNAPSHOT == -20);
  CHECK(SUSANOO_COMPANION_REFUSED_BAD_INDEX == -26);
  CHECK(SUSANOO_COMPANION_REFUSED_PROTOCOL == -27);
  CHECK(SUSANOO_COMPANION_TAKE_PICK == 1 && SUSANOO_COMPANION_TAKE_NONE == 0);

  /* Nothing published yet: read says so and writes nothing. */
  uint8_t buf[16];
  memset(buf, 0xAB, sizeof buf);
  size_t len = 12345;
  uint64_t seq = 777;
  CHECK(susanoo_companion_read(0, buf, sizeof buf, &len, &seq) == SUSANOO_COMPANION_READ_NONE);
  CHECK(len == 12345 && seq == 777);
  CHECK(buf[0] == 0xAB && buf[15] == 0xAB);

  SusanooCompanionContext context;
  CHECK(susanoo_companion_context(&context) == SUSANOO_COMPANION_CONTEXT_NONE);
  CHECK(susanoo_companion_context(NULL) == SUSANOO_COMPANION_BAD_ARGUMENT);

  /* Bad arguments are reported, never dereferenced. */
  CHECK(susanoo_companion_read(0, buf, sizeof buf, NULL, NULL) == SUSANOO_COMPANION_BAD_ARGUMENT);
  CHECK(susanoo_companion_read(0, NULL, 8, &len, NULL) == SUSANOO_COMPANION_BAD_ARGUMENT);
  CHECK(susanoo_companion_submit(NULL) == SUSANOO_COMPANION_BAD_ARGUMENT);

  /* Codes outside the protocol. */
  SusanooCompanionPick pick = {.kind = 9, .index = 0, .battle_id = 1, .menu = SUSANOO_COMPANION_MENU_FIGHT};
  CHECK(susanoo_companion_submit(&pick) == SUSANOO_COMPANION_BAD_CODE);
  pick.kind = SUSANOO_COMPANION_FIGHT;
  pick.menu = 42;
  CHECK(susanoo_companion_submit(&pick) == SUSANOO_COMPANION_BAD_CODE);

  /* A well-formed pick with no snapshot is refused, not queued. */
  pick.menu = SUSANOO_COMPANION_MENU_FIGHT;
  pick.index = 0;
  CHECK(susanoo_companion_submit(&pick) == SUSANOO_COMPANION_REFUSED_NO_SNAPSHOT);

  /* The read-size query on an empty channel: a null buffer with capacity 0. */
  CHECK(susanoo_companion_read(0, NULL, 0, &len, NULL) == SUSANOO_COMPANION_READ_NONE);

  /*
   * The whole channel without Ruby: the game's binding publishes and takes (the
   * game side), the host reads, learns the context and picks (the host side).
   */
  static const char snapshot[] =
      "{\"v\":9,\"party\":[{}],\"battle\":{\"menuBattler\":0,\"menu\":\"fight\","
      "\"player\":[{\"index\":0,\"moves\":[{},{}]}]}}";
  size_t snapshot_len = strlen(snapshot);
  SusanooCompanionGameState game = {.frame = 100, .battle_id = 5, .has_battle = 1,
                                    .menu = SUSANOO_COMPANION_MENU_FIGHT};
  CHECK(susanoo_companion_game_publish((const uint8_t *)snapshot, snapshot_len, 2, &game) ==
        SUSANOO_COMPANION_REFUSED_PROTOCOL);
  CHECK(susanoo_companion_game_publish(NULL, 3, SUSANOO_COMPANION_PROTOCOL, &game) ==
        SUSANOO_COMPANION_BAD_ARGUMENT);
  game.menu = 77;
  CHECK(susanoo_companion_game_publish((const uint8_t *)snapshot, snapshot_len, 1, &game) ==
        SUSANOO_COMPANION_BAD_CODE);
  game.menu = SUSANOO_COMPANION_MENU_FIGHT;
  CHECK(susanoo_companion_game_publish((const uint8_t *)snapshot, snapshot_len, 1, &game) ==
        SUSANOO_COMPANION_SUBMIT_ACCEPTED);

  /* The host reads it, into its own buffer, with the sequence it was numbered. */
  uint8_t copy[1024];
  size_t copied = 0;
  uint64_t copied_seq = 0;
  CHECK(susanoo_companion_read(0, copy, sizeof copy, &copied, &copied_seq) ==
        SUSANOO_COMPANION_READ_COPIED);
  CHECK(copied == snapshot_len && memcmp(copy, snapshot, snapshot_len) == 0);
  CHECK(copied_seq == 1);
  CHECK(susanoo_companion_read(copied_seq, copy, sizeof copy, &copied, &copied_seq) ==
        SUSANOO_COMPANION_READ_UNCHANGED);

  SusanooCompanionContext ctx;
  CHECK(susanoo_companion_context(&ctx) == 0);
  CHECK(ctx.seq == 1 && ctx.has_battle == 1 && ctx.battle_id == 5 &&
        ctx.menu == SUSANOO_COMPANION_MENU_FIGHT);

  /* The host picks the move the panel showed (battle 5, fight menu). */
  SusanooCompanionPick host = {.kind = SUSANOO_COMPANION_FIGHT, .index = 1, .battle_id = ctx.battle_id,
                               .menu = ctx.menu};
  CHECK(susanoo_companion_submit(&host) == SUSANOO_COMPANION_SUBMIT_ACCEPTED);

  /* The game takes it on its own thread, once, in its menu. */
  SusanooCompanionPick taken = {0};
  CHECK(susanoo_companion_game_take(&game, NULL) == SUSANOO_COMPANION_BAD_ARGUMENT);
  game.frame = 101;
  game.menu = SUSANOO_COMPANION_MENU_NONE; /* between menus: it waits */
  CHECK(susanoo_companion_game_take(&game, &taken) == SUSANOO_COMPANION_TAKE_NONE);
  game.menu = SUSANOO_COMPANION_MENU_FIGHT;
  CHECK(susanoo_companion_game_take(&game, &taken) == SUSANOO_COMPANION_TAKE_PICK);
  CHECK(taken.kind == SUSANOO_COMPANION_FIGHT && taken.index == 1 && taken.battle_id == 5 &&
        taken.menu == SUSANOO_COMPANION_MENU_FIGHT);
  CHECK(susanoo_companion_game_take(&game, &taken) == SUSANOO_COMPANION_TAKE_NONE);

  /* A pick the game is not in the battle for is dropped, not kept. */
  CHECK(susanoo_companion_submit(&host) == SUSANOO_COMPANION_SUBMIT_ACCEPTED);
  game.battle_id = 6;
  CHECK(susanoo_companion_game_take(&game, &taken) == SUSANOO_COMPANION_TAKE_NONE);
  game.battle_id = 5;
  CHECK(susanoo_companion_game_take(&game, &taken) == SUSANOO_COMPANION_TAKE_NONE);

  /* A pick the game cannot write to is not consumed: it waits for a good call. */
  CHECK(susanoo_companion_submit(&host) == SUSANOO_COMPANION_SUBMIT_ACCEPTED);
  CHECK(susanoo_companion_game_take(&game, NULL) == SUSANOO_COMPANION_BAD_ARGUMENT);
  CHECK(susanoo_companion_game_take(&game, &taken) == SUSANOO_COMPANION_TAKE_PICK);

  if (failures) {
    fprintf(stderr, "%d check(s) failed\n", failures);
    return 1;
  }
  printf("companion_abi_test: all checks passed\n");
  return 0;
}
