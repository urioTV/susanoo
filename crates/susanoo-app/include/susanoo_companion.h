/*
 * The PokeDaisy companion channel's host side (crates/susanoo-app/src/companion/abi.rs).
 *
 * The game's Ruby publishes its snapshot to Susanoo and takes the companion's picks
 * back on the game thread; a host (a libretro frontend, an Android host) reads the
 * snapshot and submits picks through these functions. Neither side evaluates the
 * other's text: a pick is a typed value, checked against the battle and menu the
 * panel was shown.
 *
 * Threading: every function may be called from any thread. None calls Ruby, and none
 * unwinds into the caller (a panic returns SUSANOO_COMPANION_PANIC).
 * Memory: the caller owns every buffer. Susanoo keeps at most one snapshot (at most
 * SUSANOO_COMPANION_MAX_SNAPSHOT_BYTES of JSON), and one pending pick.
 *
 * Copyright (C) the Susanoo authors. GPL-3.0-or-later.
 */
#ifndef SUSANOO_COMPANION_H
#define SUSANOO_COMPANION_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The protocol version: susanoo_companion_protocol() returns it. */
#define SUSANOO_COMPANION_PROTOCOL 1u
/* The largest snapshot JSON kept (bytes). */
#define SUSANOO_COMPANION_MAX_SNAPSHOT_BYTES (256u * 1024u)

/* susanoo_companion_read results. */
#define SUSANOO_COMPANION_READ_COPIED 0      /* copied; *out_len and *out_seq set */
#define SUSANOO_COMPANION_READ_UNCHANGED 1   /* no snapshot newer than after_seq; nothing written */
#define SUSANOO_COMPANION_READ_TOO_SMALL 2   /* buf too small; *out_len = size needed; nothing copied */
#define SUSANOO_COMPANION_READ_NONE (-1)     /* the game has published no snapshot yet */

/* susanoo_companion_context result when no snapshot exists (nothing written). */
#define SUSANOO_COMPANION_CONTEXT_NONE (-1)

/* Errors, both functions. */
#define SUSANOO_COMPANION_BAD_ARGUMENT (-2)  /* a required pointer is null */
#define SUSANOO_COMPANION_BAD_CODE (-3)      /* kind or menu is not a protocol value */
#define SUSANOO_COMPANION_PANIC (-100)       /* an internal panic (never unwound) */

/* susanoo_companion_submit results: 0 accepted, or one of these refusals. */
#define SUSANOO_COMPANION_SUBMIT_ACCEPTED 0
#define SUSANOO_COMPANION_REFUSED_NO_SNAPSHOT (-20)  /* nothing published yet */
#define SUSANOO_COMPANION_REFUSED_STALE (-21)        /* newest snapshot older than 2 s */
#define SUSANOO_COMPANION_REFUSED_NO_BATTLE (-22)    /* newest snapshot shows no battle */
#define SUSANOO_COMPANION_REFUSED_BATTLE_CHANGED (-23)
#define SUSANOO_COMPANION_REFUSED_MENU_CHANGED (-24)
#define SUSANOO_COMPANION_REFUSED_WRONG_MENU (-25)   /* this menu does not take this kind */
#define SUSANOO_COMPANION_REFUSED_BAD_INDEX (-26)    /* index out of range for the kind */
#define SUSANOO_COMPANION_REFUSED_PROTOCOL (-27)     /* the binding speaks another protocol */

/* Pick kinds (SusanooCompanionPick.kind). */
#define SUSANOO_COMPANION_ACTION 0u /* command menu: 0 FIGHT, 1 BAG, 2 POKEMON, 3 RUN */
#define SUSANOO_COMPANION_FIGHT 1u  /* fight menu: move index 0..3 */
#define SUSANOO_COMPANION_SWITCH 2u /* party slot 0..5 (from the command menu or the party screen) */
#define SUSANOO_COMPANION_BACK 3u   /* fight menu: back to the command menu (index 0) */

/* Menus (SusanooCompanionPick.menu): the menu the panel was shown. 0 = between menus. */
#define SUSANOO_COMPANION_MENU_NONE 0u
#define SUSANOO_COMPANION_MENU_COMMAND 1u
#define SUSANOO_COMPANION_MENU_FIGHT 2u
#define SUSANOO_COMPANION_MENU_PARTY 3u
#define SUSANOO_COMPANION_MENU_BAG 4u

/* A typed pick. battle_id and menu are the values the panel read in the snapshot it answers. */
typedef struct SusanooCompanionPick {
  uint32_t kind;     /* SUSANOO_COMPANION_ACTION .. SUSANOO_COMPANION_BACK */
  int32_t index;     /* the kind's index (0 for BACK) */
  int64_t battle_id; /* the battle's id from the snapshot */
  uint32_t menu;     /* SUSANOO_COMPANION_MENU_* from the snapshot */
} SusanooCompanionPick;

/* The newest snapshot's context: what a pick must name. */
typedef struct SusanooCompanionContext {
  uint64_t seq;       /* the snapshot's sequence number */
  int64_t battle_id;  /* meaningful only when has_battle is 1 */
  uint32_t has_battle; /* 1 when the snapshot shows a battle */
  uint32_t menu;      /* SUSANOO_COMPANION_MENU_* (0 for none or an unknown menu) */
} SusanooCompanionContext;

/* The game's state at a call, as the game's binding reads it on its own thread. */
typedef struct SusanooCompanionGameState {
  uint64_t frame;      /* the game's frame counter */
  int64_t battle_id;   /* meaningful only when has_battle is 1 */
  uint32_t has_battle; /* 1 when the game is in a battle */
  uint32_t menu;       /* SUSANOO_COMPANION_MENU_* (0 between menus) */
} SusanooCompanionGameState;

/* susanoo_companion_game_take results. */
#define SUSANOO_COMPANION_TAKE_PICK 1
#define SUSANOO_COMPANION_TAKE_NONE 0

/* The protocol version this library speaks. */
uint32_t susanoo_companion_protocol(void);

/*
 * Copies the newest snapshot if it is newer than after_seq (pass the last *out_seq you
 * read, or 0). buf may be NULL only when cap is 0, to ask for the size. out_len must not
 * be NULL; out_seq may be NULL. Returns a SUSANOO_COMPANION_READ_* value or an error.
 */
int32_t susanoo_companion_read(uint64_t after_seq, uint8_t *buf, size_t cap, size_t *out_len,
                               uint64_t *out_seq);

/*
 * Writes the newest snapshot's context to *out. Returns 0, SUSANOO_COMPANION_CONTEXT_NONE
 * (nothing written), SUSANOO_COMPANION_BAD_ARGUMENT or SUSANOO_COMPANION_PANIC.
 */
int32_t susanoo_companion_context(SusanooCompanionContext *out);

/*
 * Submits a pick for the game's next menu. A pick replaces one still pending. Returns
 * SUSANOO_COMPANION_SUBMIT_ACCEPTED or a refusal / error code above.
 */
int32_t susanoo_companion_submit(const SusanooCompanionPick *pick);

/*
 * Game side (called by the game's binding, on the game thread; calls no Ruby).
 * Stores the snapshot: json is len bytes (at most SUSANOO_COMPANION_MAX_SNAPSHOT_BYTES),
 * protocol is the binding's SUSANOO_COMPANION_PROTOCOL. Returns SUSANOO_COMPANION_SUBMIT_ACCEPTED
 * (0) or a refusal / error code.
 */
int32_t susanoo_companion_game_publish(const uint8_t *json, size_t len, uint32_t protocol,
                                       const SusanooCompanionGameState *state);

/*
 * Game side: takes the panel's pick if the game may use it now. On
 * SUSANOO_COMPANION_TAKE_PICK the pick is written to *out; SUSANOO_COMPANION_TAKE_NONE
 * writes nothing. Returns those or an error code.
 */
int32_t susanoo_companion_game_take(const SusanooCompanionGameState *state,
                                    SusanooCompanionPick *out);

#ifdef __cplusplus
}
#endif

#endif /* SUSANOO_COMPANION_H */
