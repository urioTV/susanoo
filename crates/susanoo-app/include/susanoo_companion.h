/*
 * The PokeDaisy companion channel's host side (crates/susanoo-app/src/companion/abi.rs).
 *
 * The game's Ruby (a Magnus VM, in the same process) publishes its snapshot to Susanoo
 * and takes the companion's picks back on the game thread. A host reads the snapshot
 * with its context in one call, and submits picks through these functions. Neither
 * side evaluates the other's text: a pick is a typed value, and it names the menu
 * incarnation (token) it answers.
 *
 * Menu incarnations: every visible entry into a battle menu has its own token. The token
 * is the same for repeated snapshots of that menu and changes when the menu is left and
 * entered again, when another battler's menu opens, when a battle starts or ends, and
 * when a new run starts. A pick whose token is no longer current is refused.
 *
 * Threading: every function may be called from any thread. None calls Ruby, and none
 * unwinds into the caller (a panic returns SUSANOO_COMPANION_PANIC).
 * Memory: the caller owns every buffer. Susanoo keeps at most one snapshot (at most
 * SUSANOO_COMPANION_MAX_SNAPSHOT_BYTES of JSON) and one pending pick.
 *
 * Requests are the other direction: susanoo_companion_request queues one thing the
 * host asks the game to do (save itself, heal the party, fly to a destination, or any
 * action the host and its preload agree on), and susanoo_companion_request_result
 * reports the game's own answer code for it. One
 * request at a time; every accepted one has a fresh id; a request the game does not
 * take within ten seconds (wall clock) is answered SUSANOO_COMPANION_ANSWER_EXPIRED by
 * the core. Susanoo never runs the routine: the game's preload does, in Ruby, on the
 * game thread.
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
#define SUSANOO_COMPANION_READ_COPIED 0    /* copied: buf holds the JSON, *out is written */
#define SUSANOO_COMPANION_READ_UNCHANGED 1 /* no snapshot newer than after_seq; nothing written */
#define SUSANOO_COMPANION_READ_TOO_SMALL 2 /* buf too small: *out is written, out->len is needed */
#define SUSANOO_COMPANION_READ_NONE (-1)   /* the game has published no snapshot yet */

/* Argument errors, both functions. */
#define SUSANOO_COMPANION_BAD_ARGUMENT (-2) /* a required pointer is null, or a battler/menu code is out of range */
#define SUSANOO_COMPANION_BAD_CODE (-3)     /* a pick's kind or menu is not a protocol value, or a request code is outside 1..MAX */
#define SUSANOO_COMPANION_PANIC (-100)      /* an internal panic (never unwound) */

/* susanoo_companion_submit results: 0 accepted, or one of these refusals. */
#define SUSANOO_COMPANION_SUBMIT_ACCEPTED 0
#define SUSANOO_COMPANION_REFUSED_NO_SNAPSHOT (-20)       /* nothing published yet */
#define SUSANOO_COMPANION_REFUSED_STALE (-21)             /* newest snapshot older than 2 s */
#define SUSANOO_COMPANION_REFUSED_NO_BATTLE (-22)         /* the game is in no battle */
#define SUSANOO_COMPANION_REFUSED_BATTLE_CHANGED (-23)    /* the pick names another battle */
#define SUSANOO_COMPANION_REFUSED_MENU_CHANGED (-24)      /* the pick names another menu */
#define SUSANOO_COMPANION_REFUSED_WRONG_MENU (-25)        /* this menu does not take this kind */
#define SUSANOO_COMPANION_REFUSED_BAD_INDEX (-26)         /* index out of range, or no count known */
#define SUSANOO_COMPANION_REFUSED_PROTOCOL (-27)          /* a binding speaks another protocol */
#define SUSANOO_COMPANION_REFUSED_INCARNATION (-31)       /* token is not the current menu incarnation */
#define SUSANOO_COMPANION_REFUSED_BATTLER_CHANGED (-32)   /* the pick names another battler */

/* Pick kinds (SusanooCompanionPick.kind). */
#define SUSANOO_COMPANION_ACTION 0u /* command menu: 0 FIGHT, 1 BAG, 2 POKEMON, 3 RUN */
#define SUSANOO_COMPANION_FIGHT 1u  /* fight menu: move index 0..3 */
#define SUSANOO_COMPANION_SWITCH 2u /* party slot 0..5 (from the command menu or the party screen) */
#define SUSANOO_COMPANION_BACK 3u   /* fight menu: back to the command menu (index 0) */

/* Menus (SusanooCompanionSnapshot.menu, SusanooCompanionPick.menu). 0 = none. */
#define SUSANOO_COMPANION_MENU_NONE 0u
#define SUSANOO_COMPANION_MENU_COMMAND 1u
#define SUSANOO_COMPANION_MENU_FIGHT 2u
#define SUSANOO_COMPANION_MENU_PARTY 3u
#define SUSANOO_COMPANION_MENU_BAG 4u

/* The battler field when there is none. */
#define SUSANOO_COMPANION_NO_BATTLER (-1)

/*
 * Requests: the one thing the host asks the game to do. The game's own routine runs it
 * inside the preload (on the game thread); Susanoo only carries the request and the
 * number the game answered with. The meaning of a request is the host's business, not
 * this library's: the core checks that the code is in range and transports it, nothing
 * more. So a new field action needs no new Susanoo release: the host picks a code and
 * its preload implements it.
 *
 * Any code in 1..SUSANOO_COMPANION_REQUEST_MAX is accepted and carried unchanged,
 * together with its argument. 0 and anything above the maximum are refused with
 * SUSANOO_COMPANION_BAD_CODE. The codes below are the ones the well-known hosts use;
 * they are documentation for the core, which never interprets a code or an argument.
 */
#define SUSANOO_COMPANION_REQUEST_MAX 1023u /* the largest request code the protocol carries */
#define SUSANOO_COMPANION_REQUEST_SAVE 1u   /* the game saves through its own routine; arg unused, pass 0 */
#define SUSANOO_COMPANION_REQUEST_HEAL 2u   /* the game heals the party through its own routine (e.g. Essentials' pbHealAll / $player.heal_party); arg unused, pass 0 */
#define SUSANOO_COMPANION_REQUEST_PC 3u     /* the game opens its own Pokémon storage PC on the field (e.g. Essentials' pbPokeCenterPC); arg unused, pass 0 */
#define SUSANOO_COMPANION_REQUEST_FLY 4u    /* the game flies the player to the destination named by arg (the destination id is the host's convention) */
#define SUSANOO_COMPANION_REQUEST_FLASH 5u  /* the game lights the field up with Flash; arg unused, pass 0 */
#define SUSANOO_COMPANION_REQUEST_REPEL 6u  /* the game uses a Repel; arg unused, pass 0 */
#define SUSANOO_COMPANION_REQUEST_BIKE 7u   /* the game mounts or dismounts the bicycle; arg unused, pass 0 */
#define SUSANOO_COMPANION_REQUEST_ROD 8u    /* the game uses the fishing rod; arg unused, pass 0 */
#define SUSANOO_COMPANION_REQUEST_WILD 9u   /* the game turns wild encounters on (arg 1) or off (arg 0) */

/* susanoo_companion_request results: 0 queued (*out_id is written), or these. */
#define SUSANOO_COMPANION_REQUEST_ACCEPTED 0  /* queued: *out_id names it */
#define SUSANOO_COMPANION_REQUEST_BUSY (-40)  /* one is queued or taken and unanswered */
#define SUSANOO_COMPANION_REQUEST_NO_GAME (-42) /* the game never took a request this run */

/* susanoo_companion_request_result results. */
#define SUSANOO_COMPANION_REQUEST_ANSWERED 0   /* answered: *out_code is the game's code */
#define SUSANOO_COMPANION_REQUEST_PENDING 1    /* queued, or taken and not yet answered */
#define SUSANOO_COMPANION_REQUEST_UNKNOWN (-41) /* not the latest request */

/* The answer code (susanoo_companion_request_result's *out_code), once answered. */
#define SUSANOO_COMPANION_ANSWER_OK 0          /* the game ran its routine */
#define SUSANOO_COMPANION_ANSWER_NOT_NOW (-1)  /* not on the field / busy: may retry */
#define SUSANOO_COMPANION_ANSWER_UNSUPPORTED (-2) /* the game has no such routine */
#define SUSANOO_COMPANION_ANSWER_FAILED (-3)      /* the routine raised or returned false */
#define SUSANOO_COMPANION_ANSWER_EXPIRED (-4)     /* the core's own: not taken in time */

/*
 * The newest snapshot and its context, written together by susanoo_companion_read.
 * The context is the menu incarnation the game was in when it published the JSON.
 */
typedef struct SusanooCompanionSnapshot {
  uint64_t seq;        /* sequence number: pass it as after_seq for the next read */
  uint64_t token;      /* menu incarnation: a pick must name it */
  int64_t battle_id;   /* meaningful only when has_battle is 1 */
  size_t len;          /* the JSON's length in bytes */
  int32_t battler;     /* the battler whose menu this is, or SUSANOO_COMPANION_NO_BATTLER */
  uint32_t has_battle; /* 1 when the snapshot shows a battle */
  uint32_t menu;       /* SUSANOO_COMPANION_MENU_* */
} SusanooCompanionSnapshot;

/* A typed pick: what the panel chose, in the snapshot it chose from. */
typedef struct SusanooCompanionPick {
  uint32_t kind;     /* SUSANOO_COMPANION_ACTION .. SUSANOO_COMPANION_BACK */
  int32_t index;     /* the kind's index (0 for BACK) */
  int32_t battler;   /* as the snapshot said, or SUSANOO_COMPANION_NO_BATTLER */
  uint32_t menu;     /* as the snapshot said: SUSANOO_COMPANION_MENU_COMMAND..BAG (not NONE) */
  int64_t battle_id; /* as the snapshot said */
  uint64_t token;    /* as the snapshot said: the menu incarnation the panel answers */
} SusanooCompanionPick;

/* The protocol version this library speaks. */
uint32_t susanoo_companion_protocol(void);

/*
 * Reads the newest snapshot if it is newer than after_seq (pass the last out->seq, or 0).
 * out must not be NULL. buf may be NULL only when cap is 0, to ask for the size: the
 * result is SUSANOO_COMPANION_READ_TOO_SMALL with out->len set. On COPIED, buf holds
 * out->len bytes of JSON and out is the context of exactly those bytes.
 */
int32_t susanoo_companion_read(uint64_t after_seq, uint8_t *buf, size_t cap,
                               SusanooCompanionSnapshot *out);

/*
 * Submits a pick for the game's current menu incarnation. Accepted only when pick->token
 * is the current token and the battle, battler and menu are the current ones. A pick
 * replaces one still pending. Returns SUSANOO_COMPANION_SUBMIT_ACCEPTED or a code above.
 */
int32_t susanoo_companion_submit(const SusanooCompanionPick *pick);

/*
 * Queues one request for the game and writes its non-zero id to *out_id. Any code in
 * 1..SUSANOO_COMPANION_REQUEST_MAX is accepted and carried verbatim with its arg (FLY
 * carries a destination id, WILD 0 or 1, the rest ignore it); what a code means is the
 * host's and its preload's agreement, never this library's. The game's
 * preload takes it on its own thread (SusanooCompanionChannel.take_request) and answers
 * it with its own code (answer_request); read that with susanoo_companion_request_result.
 * Returns SUSANOO_COMPANION_REQUEST_ACCEPTED, SUSANOO_COMPANION_BAD_ARGUMENT (NULL
 * out_id), SUSANOO_COMPANION_BAD_CODE (a code outside 1..SUSANOO_COMPANION_REQUEST_MAX),
 * SUSANOO_COMPANION_REQUEST_BUSY, SUSANOO_COMPANION_REQUEST_NO_GAME or
 * SUSANOO_COMPANION_PANIC. A request not taken within ten seconds (wall clock, so a
 * frozen game expires too) is answered SUSANOO_COMPANION_ANSWER_EXPIRED by the core.
 */
int32_t susanoo_companion_request(uint32_t request, int32_t arg, uint64_t *out_id);

/*
 * How the request id stands. Returns SUSANOO_COMPANION_REQUEST_PENDING while the game
 * has not answered (queued, or taken and running); SUSANOO_COMPANION_REQUEST_ANSWERED
 * with *out_code written (SUSANOO_COMPANION_ANSWER_*, the game's own or the core's
 * EXPIRED); SUSANOO_COMPANION_REQUEST_UNKNOWN for an id that is not the latest (a newer
 * request replaced it, or a new run began); SUSANOO_COMPANION_BAD_ARGUMENT (NULL
 * out_code); or SUSANOO_COMPANION_PANIC. *out_code is written only on ANSWERED.
 */
int32_t susanoo_companion_request_result(uint64_t id, int32_t *out_code);

#ifdef __cplusplus
}
#endif

#endif /* SUSANOO_COMPANION_H */
