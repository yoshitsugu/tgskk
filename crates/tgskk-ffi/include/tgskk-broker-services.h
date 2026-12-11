// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct TgskkBrokerServices TgskkBrokerServices;

typedef enum {
  TGSKK_BROKER_SERVER_DISABLED = 0,
  TGSKK_BROKER_SERVER_GOOGLE = 1,
  TGSKK_BROKER_SERVER_CUSTOM = 2
} TgskkBrokerServerKind;

typedef struct {
  const char *helper;
  const char *host;
  const char *encoding;
  uint32_t server_kind;
  uint16_t port;
} TgskkBrokerServerConfig;

typedef struct {
  uint32_t ai;
  const char *diagnostic;
} TgskkBrokerServiceStatus;

/* Paths borrow the caller's storage only for construction. Null paths for
 * requested helpers mean the Windows side found them unavailable. */
TgskkBrokerServices *tgskk_broker_services_new(uint8_t ai_enabled,
                                               const char *worker,
                                               const char *model);
uint8_t
tgskk_broker_services_open_server(TgskkBrokerServices *services,
                                  const TgskkBrokerServerConfig *config);
void tgskk_broker_services_free(TgskkBrokerServices *services);
void tgskk_broker_services_attach(const TgskkBrokerServices *services,
                                  TgskkSession *session);
/* The diagnostic borrows services until its next status poll, the next
 * tgskk_broker_services_open_server call, or release. */
TgskkBrokerServiceStatus
tgskk_broker_services_status(TgskkBrokerServices *services);

#ifdef __cplusplus
}
#endif
