// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct TgskkBrokerReconnect TgskkBrokerReconnect;

typedef enum {
  TGSKK_BROKER_REPLY_ACCEPTED = 0,
  TGSKK_BROKER_REPLY_STALE = 1,
  TGSKK_BROKER_REPLY_RELOADING = 2,
  TGSKK_BROKER_REPLY_REJECTED = 3
} TgskkBrokerReply;

/* epoch is 0 until the first reply fixes the broker instance. */
uint32_t tgskk_broker_classify_reply(uint64_t sequence, uint64_t epoch,
                                     uint64_t reply_sequence,
                                     uint64_t reply_epoch, uint32_t flags,
                                     uint8_t failed);
/* Unknown op numbers return 0. */
uint8_t tgskk_broker_runs_locally_after_reload(uint32_t op, uint8_t idle);
uint32_t tgskk_broker_permissions(uint8_t ai, uint8_t network);

/* A reconnect handle belongs to the input that created it and is used only
 * on that input's thread. Times are that thread's monotonic milliseconds.
 * A null handle is ignored, and its queries return 0. */
TgskkBrokerReconnect *tgskk_broker_reconnect_new(void);
void tgskk_broker_reconnect_free(TgskkBrokerReconnect *reconnect);
void tgskk_broker_reconnect_clear_retry(TgskkBrokerReconnect *reconnect);
void tgskk_broker_reconnect_reset_backoff(TgskkBrokerReconnect *reconnect);
uint8_t tgskk_broker_reconnect_retry_due(TgskkBrokerReconnect *reconnect,
                                         uint64_t now);
uint8_t tgskk_broker_reconnect_refresh_due(TgskkBrokerReconnect *reconnect,
                                           uint64_t now);
uint8_t
tgskk_broker_reconnect_may_try_settings(const TgskkBrokerReconnect *reconnect,
                                        uint64_t fingerprint, uint64_t now);
void tgskk_broker_reconnect_reject_settings(TgskkBrokerReconnect *reconnect,
                                            uint64_t fingerprint, uint64_t now);

#ifdef __cplusplus
}
#endif
