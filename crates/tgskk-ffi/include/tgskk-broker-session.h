// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk.h"
#include "tgskk-broker-protocol.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
  uint32_t modifiers;
  uint8_t network;
} TgskkBrokerKeyPolicy;

/* These operations use the same owner thread and borrowed views as tgskk.h.
 * Both timestamps come from the broker clock: policy before dispatch and
 * completion after dispatch. previous_reading is a copy from before dispatch.
 */
TgskkBrokerKeyPolicy tgskk_broker_key_policy(const TgskkSession *session,
                                             uint32_t permissions, uint32_t key,
                                             uint32_t modifiers, uint64_t now);
const TgskkView *tgskk_broker_finish_key(TgskkSession *session,
                                         const char *previous_reading,
                                         uint8_t key_succeeded, uint8_t network,
                                         uint64_t now);

/* False means stale or out of range. A valid action can still return a null
 * view if the input session failed. */
uint8_t tgskk_broker_select(TgskkSession *session, uint64_t generation,
                            size_t index, uint8_t confirm,
                            const TgskkView **out);
/* set_mode is false for a reset. The broker validates the mode before entry. */
const TgskkView *tgskk_broker_reset_or_set_mode(TgskkSession *session,
                                                uint8_t set_mode, uint8_t mode);
/* The text fields borrow the current view of session. Candidate records use
 * the caller's slots. The diagnostic is static on failure. */
const char *tgskk_broker_snapshot_view(const TgskkSession *session,
                                       uint64_t sequence, uint64_t epoch,
                                       uint32_t op, uint32_t inline_candidates,
                                       TgskkBrokerSnapshot *out,
                                       TgskkBrokerCandidate *slots,
                                       size_t capacity);

/* The broker initializes all 32 eligibility bytes to zero before filling. */
uint8_t tgskk_broker_fill_eligibility(TgskkSession *session, uint8_t bits[32]);
uint8_t tgskk_broker_is_eligible(uint32_t mode, const uint8_t bits[32],
                                 uint32_t symbol, uint32_t modifiers);
uint8_t tgskk_broker_is_ascii_passthrough(uint32_t mode, uint32_t symbol,
                                          uint32_t modifiers);

#ifdef __cplusplus
}
#endif
