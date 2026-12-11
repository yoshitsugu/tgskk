// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
  uint32_t status;
  const char *error;
} TgskkBrokerSaveStatus;

/* Use the input thread's monotonic clock. A null saver is read-only.
 * The status diagnostic borrows the saver until its next update or release. */
void tgskk_broker_save_tick(TgskkSaver *saver, uint8_t force,
                            uint64_t last_input, uint64_t now);
TgskkBrokerSaveStatus tgskk_broker_save_status(const TgskkSaver *saver);
uint8_t tgskk_broker_save_can_release(const TgskkSaver *saver);

#ifdef __cplusplus
}
#endif
