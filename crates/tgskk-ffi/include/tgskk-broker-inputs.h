// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct TgskkBrokerInputs TgskkBrokerInputs;

/* Use on the broker input thread. The store takes ownership on successful
 * adoption. Remove or free its inputs before releasing their resources. */
TgskkBrokerInputs *tgskk_broker_inputs_new(void);
void tgskk_broker_inputs_free(TgskkBrokerInputs *inputs);
uint8_t tgskk_broker_inputs_adopt(TgskkBrokerInputs *inputs, uint64_t client_id,
                                  TgskkSession *session);
void tgskk_broker_inputs_remove(TgskkBrokerInputs *inputs, uint64_t client_id);
uint8_t tgskk_broker_inputs_composing(const TgskkBrokerInputs *inputs);

/* Input pointers borrow the store. Do not retain them across changes to it. */
TgskkSession *tgskk_broker_inputs_get(TgskkBrokerInputs *inputs,
                                      uint64_t client_id);
TgskkSession *tgskk_broker_inputs_key(TgskkBrokerInputs *inputs,
                                      uint64_t client_id);
uint64_t tgskk_broker_inputs_processed_keys(const TgskkBrokerInputs *inputs);

#ifdef __cplusplus
}
#endif
