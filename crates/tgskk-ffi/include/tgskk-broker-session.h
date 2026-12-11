// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

uint8_t tgskk_broker_is_eligible(uint32_t mode, const uint8_t bits[32],
                                 uint32_t symbol, uint32_t modifiers);
uint8_t tgskk_broker_is_ascii_passthrough(uint32_t mode, uint32_t symbol,
                                          uint32_t modifiers);

#ifdef __cplusplus
}
#endif
