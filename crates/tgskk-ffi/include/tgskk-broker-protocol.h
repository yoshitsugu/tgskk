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

/* Bits of TgskkBrokerSnapshot.flags; tgskk-frontend's broker protocol defines
 * the same values. */
enum TgskkBrokerSnapshotFlag {
  TGSKK_BROKER_FLAG_CONSUMED = 1,
  TGSKK_BROKER_FLAG_MODE_CHANGED = 2,
  TGSKK_BROKER_FLAG_SELECTING = 4,
  TGSKK_BROKER_FLAG_ZENZ_APPLIED = 8,
  TGSKK_BROKER_FLAG_LOOKUP_PENDING = 16,
  TGSKK_BROKER_FLAG_RELOAD_DEFERRED = 32
};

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
  uint32_t failed, flags /* enum TgskkBrokerSnapshotFlag */, selected, count,
      start, mode, ai, persistence;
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

/* A null result means success. Otherwise the diagnostic is static and out is
 * untouched. Release a successful output frame exactly once through Rust. */
const char *tgskk_broker_encode_request(const TgskkBrokerRequest *view,
                                        TgskkBrokerFrame *out);

/* A null result means success. On success the strings borrow frame, and
 * out->candidates points to the supplied slots. On failure the diagnostic
 * is static and out and slots are untouched. */
const char *tgskk_broker_decode_snapshot(TgskkBrokerBytes frame,
                                         uint32_t inline_candidates,
                                         TgskkBrokerSnapshot *out,
                                         TgskkBrokerCandidate *slots,
                                         size_t capacity);

#ifdef __cplusplus
}
#endif
