// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk-broker-dictionaries.h"
#include "tgskk-broker-protocol.h"
#include "tgskk-broker-services.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct TgskkBrokerCore TgskkBrokerCore;
typedef struct TgskkBrokerPreparedEngine TgskkBrokerPreparedEngine;

typedef enum {
  TGSKK_BROKER_RELOAD_WITHOUT_PAUSE = 0,
  TGSKK_BROKER_RELOAD_MISMATCH = 1,
  TGSKK_BROKER_RELOAD_WAITING = 2,
  TGSKK_BROKER_RELOAD_PAUSE = 3,
} TgskkBrokerReloadAction;

typedef struct {
  uint8_t succeeded, network, continues_lookup;
} TgskkBrokerKeyResult;

/* Use a core only from its owning input thread. All core arguments are
 * nonnull. Diagnostic output uses tgskk_string_free unless noted. */
TgskkBrokerCore *tgskk_broker_core_new(uint64_t epoch);
void tgskk_broker_core_free(TgskkBrokerCore *core);

uint64_t tgskk_broker_settings_fingerprint(TgskkBrokerBytes configuration);
uint8_t tgskk_broker_core_has_engine(const TgskkBrokerCore *core,
                                     uint64_t fingerprint);
/* Borrows the current backoff diagnostic until the next reload failure. */
const char *tgskk_broker_core_reload_error(const TgskkBrokerCore *core,
                                           uint64_t fingerprint, uint64_t now);
void tgskk_broker_core_reload_failed(TgskkBrokerCore *core,
                                     uint64_t fingerprint, uint64_t now,
                                     const char *error);
uint32_t tgskk_broker_core_check_reload(const TgskkBrokerCore *core,
                                        uint64_t requested, uint64_t actual,
                                        uint8_t loads_dictionary);

/* Consumes store and returns an identity token. Values borrowed from store
 * before this call are invalid after it. The host keeps the OS writer lock
 * until has_store returns false or the core is destroyed. */
const TgskkBrokerDictionaries *
tgskk_broker_core_add_store(TgskkBrokerCore *core,
                            TgskkBrokerDictionaries *store);
uint8_t tgskk_broker_core_has_store(const TgskkBrokerCore *core,
                                    const TgskkBrokerDictionaries *token);

TgskkBrokerPreparedEngine *tgskk_broker_core_prepare_engine(
    const TgskkBrokerCore *core, uint64_t fingerprint,
    uint32_t inline_candidates, const TgskkBrokerDictionaries *token,
    const char *alternate_dictionary, const char *encoding, char **error);
void tgskk_broker_core_free_engine(TgskkBrokerPreparedEngine *engine);
uint8_t tgskk_broker_core_has_services(const TgskkBrokerCore *core,
                                       TgskkBrokerBytes key);
/* Consumes the prepared engine and services. Pass null services to reuse a
 * live service with the supplied key. */
uint8_t tgskk_broker_core_publish(TgskkBrokerCore *core,
                                  TgskkBrokerPreparedEngine *engine,
                                  TgskkBrokerBytes key,
                                  TgskkBrokerServices *services);

uint8_t tgskk_broker_core_validate_hello(const TgskkBrokerCore *core,
                                         uint64_t id,
                                         const TgskkBrokerRequest *request);
uint8_t tgskk_broker_core_connect(TgskkBrokerCore *core, uint64_t id,
                                  uint64_t fingerprint, char **error);
void tgskk_broker_core_remove(TgskkBrokerCore *core, uint64_t id);
void tgskk_broker_core_tick(TgskkBrokerCore *core, uint64_t now);
uint8_t tgskk_broker_core_flush(const TgskkBrokerCore *core, uint64_t now);

/* Begin, run and reply to a Key as one owner-thread operation. The host
 * supplies the clock at context setup, timeout evaluation and completion.
 * The begin diagnostic is static. For other operations call reply directly
 * with a zero-initialized key result. */
const char *tgskk_broker_core_begin_key(TgskkBrokerCore *core, uint64_t id,
                                        const TgskkBrokerRequest *request,
                                        uint64_t now);
TgskkBrokerKeyResult tgskk_broker_core_key(TgskkBrokerCore *core, uint64_t id,
                                           const TgskkBrokerRequest *request,
                                           uint64_t now);
TgskkBrokerFrame tgskk_broker_core_reply(TgskkBrokerCore *core, uint64_t id,
                                         const TgskkBrokerRequest *request,
                                         TgskkBrokerKeyResult key,
                                         uint64_t now);

/* Stateless replies may be encoded on the transport threads. */
TgskkBrokerFrame tgskk_broker_core_failure(uint64_t epoch, uint64_t sequence,
                                           const char *error);
TgskkBrokerFrame tgskk_broker_core_deferred(uint64_t epoch, uint64_t sequence);

#ifdef __cplusplus
}
#endif
