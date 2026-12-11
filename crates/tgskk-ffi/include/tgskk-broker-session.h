// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

uint8_t tgskk_broker_is_eligible(uint32_t mode, const uint8_t bits[32],
                                 uint32_t symbol, uint32_t modifiers);
/* Broker mode number for a view's NUL-terminated mode label; null and unknown
 * labels are 0. */
uint8_t tgskk_broker_mode_from_label(const char *label);
uint8_t tgskk_broker_is_ascii_passthrough(uint32_t mode, uint32_t symbol,
                                          uint32_t modifiers);

#ifdef __cplusplus
}
#endif
