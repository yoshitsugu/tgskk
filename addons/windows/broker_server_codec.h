// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "broker_protocol.h"
#include "tgskk-broker-protocol.h"
#include <algorithm>
#include <memory>
#include <string_view>

namespace tgskk::windows {
inline Request decodeBrokerRequest(const std::vector<uint8_t> &bytes) {
  TgskkBrokerRequest view{};
  if (!tgskk_broker_decode_request({bytes.data(), bytes.size()}, &view))
    throw std::runtime_error("Invalid broker request");
  return {static_cast<Op>(view.op),
          view.sequence,
          view.deadline,
          view.fingerprint,
          view.generation,
          view.argument,
          view.modifiers,
          view.permissions,
          std::string(reinterpret_cast<const char *>(view.context.data),
                      view.context.size),
          std::string(reinterpret_cast<const char *>(view.right.data),
                      view.right.size)};
}

inline std::vector<uint8_t> encodeBrokerSnapshot(const Snapshot &snapshot) {
  const auto bytes = [](std::string_view text) -> TgskkBrokerBytes {
    return {reinterpret_cast<const uint8_t *>(text.data()), text.size()};
  };
  std::array<TgskkBrokerCandidate, tgskk::candidatePageSize> candidates{};
  if (snapshot.candidates.size() > candidates.size())
    throw std::runtime_error("Candidate page limit");
  std::ranges::transform(
      snapshot.candidates, candidates.begin(), [&](const Candidate &candidate) {
        return TgskkBrokerCandidate{bytes(candidate.text),
                                    bytes(candidate.annotation)};
      });
  TgskkBrokerSnapshot view{snapshot.sequence,
                           snapshot.epoch,
                           snapshot.generation,
                           snapshot.processedKeys,
                           snapshot.failed,
                           snapshot.flags,
                           snapshot.selected,
                           snapshot.count,
                           snapshot.start,
                           snapshot.mode,
                           snapshot.ai,
                           snapshot.persistence,
                           bytes(snapshot.committed),
                           bytes(snapshot.preedit),
                           bytes(snapshot.label),
                           bytes(snapshot.error),
                           {},
                           candidates.data(),
                           snapshot.candidates.size()};
  std::ranges::copy(snapshot.eligibility, view.eligibility);
  const auto frame = tgskk_broker_encode_snapshot(&view);
  if (!frame.data)
    throw std::runtime_error("Invalid broker snapshot");
  const auto release = [frame](const uint8_t *) {
    tgskk_broker_free_frame(frame);
  };
  const std::unique_ptr<const uint8_t, decltype(release)> owned(frame.data,
                                                                release);
  return {owned.get(), owned.get() + frame.size};
}
} // namespace tgskk::windows
