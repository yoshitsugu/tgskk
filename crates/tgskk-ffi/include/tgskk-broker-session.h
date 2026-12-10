// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
  uint32_t modifiers;
  uint8_t network;
} TgskkBrokerKeyPolicy;

typedef struct {
  uint64_t generation;
  uint8_t pending;
} TgskkBrokerSessionStatus;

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
TgskkBrokerSessionStatus
tgskk_broker_session_status(const TgskkSession *session);

#ifdef __cplusplus
}
#endif
