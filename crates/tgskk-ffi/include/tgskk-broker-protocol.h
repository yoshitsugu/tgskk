// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct {
  const uint8_t *data;
  size_t size;
} TgskkBrokerBytes;

typedef struct {
  uint64_t sequence, deadline, fingerprint, generation;
  uint32_t op, argument, modifiers, permissions;
  TgskkBrokerBytes context, right;
} TgskkBrokerRequest;

typedef struct {
  TgskkBrokerBytes text, annotation;
} TgskkBrokerCandidate;

typedef struct {
  uint64_t sequence, epoch, generation, processed_keys;
  uint32_t failed, flags, selected, count, start, mode, ai, persistence;
  TgskkBrokerBytes committed, preedit, label, error;
  uint8_t eligibility[32];
  const TgskkBrokerCandidate *candidates;
  size_t candidate_count;
} TgskkBrokerSnapshot;

typedef struct {
  const uint8_t *data;
  size_t size, capacity;
} TgskkBrokerFrame;

/* On success, context and right borrow frame until its storage changes. */
uint8_t tgskk_broker_decode_request(TgskkBrokerBytes frame,
                                    TgskkBrokerRequest *out);

/* Input buffers only need to live for the call. The returned frame has null
 * data on failure. Release a successful frame exactly once through Rust. */
TgskkBrokerFrame tgskk_broker_encode_snapshot(const TgskkBrokerSnapshot *view);
void tgskk_broker_free_frame(TgskkBrokerFrame frame);

#ifdef __cplusplus
}
#endif
