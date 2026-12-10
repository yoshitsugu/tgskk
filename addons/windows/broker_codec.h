// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "broker_protocol.h"
#include "tgskk-broker-protocol.h"
#include <algorithm>
#include <span>
#include <string_view>

namespace tgskk::windows {
class BrokerFrame {
public:
  explicit BrokerFrame(TgskkBrokerFrame value) : frame(value) {
    if (!frame.data)
      throw std::runtime_error("Cannot encode broker frame");
  }
  BrokerFrame(const BrokerFrame &) = delete;
  BrokerFrame &operator=(const BrokerFrame &) = delete;
  ~BrokerFrame() { tgskk_broker_free_frame(frame); }

  std::span<const uint8_t> bytes() const { return {frame.data, frame.size}; }

private:
  TgskkBrokerFrame frame;
};

inline TgskkBrokerBytes brokerBytes(std::string_view text) {
  return {reinterpret_cast<const uint8_t *>(text.data()), text.size()};
}

inline std::string brokerText(TgskkBrokerBytes text) {
  if (text.size == 0)
    return {};
  return std::string(reinterpret_cast<const char *>(text.data), text.size);
}

inline BrokerFrame encodeBrokerRequest(const Request &request) {
  const TgskkBrokerRequest view{request.sequence,
                                request.deadline,
                                request.fingerprint,
                                request.generation,
                                static_cast<uint32_t>(request.op),
                                request.argument,
                                request.modifiers,
                                request.permissions,
                                brokerBytes(request.context),
                                brokerBytes(request.right)};
  TgskkBrokerFrame frame{};
  if (const char *error = tgskk_broker_encode_request(&view, &frame))
    throw std::runtime_error(error);
  return BrokerFrame(frame);
}

inline Request decodeBrokerRequest(std::span<const uint8_t> bytes) {
  TgskkBrokerRequest view{};
  if (!tgskk_broker_decode_request({bytes.data(), bytes.size()}, &view))
    throw std::runtime_error("Invalid broker request");
  return {static_cast<Op>(view.op), view.sequence,    view.deadline,
          view.fingerprint,         view.generation,  view.argument,
          view.modifiers,           view.permissions, brokerText(view.context),
          brokerText(view.right)};
}

inline std::vector<uint8_t> encodeBrokerSnapshot(const Snapshot &snapshot) {
  std::array<TgskkBrokerCandidate, tgskk::candidatePageSize> candidates{};
  if (snapshot.candidates.size() > candidates.size())
    throw std::runtime_error("Candidate page limit");
  std::ranges::transform(
      snapshot.candidates, candidates.begin(), [&](const Candidate &candidate) {
        return TgskkBrokerCandidate{brokerBytes(candidate.text),
                                    brokerBytes(candidate.annotation)};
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
                           brokerBytes(snapshot.committed),
                           brokerBytes(snapshot.preedit),
                           brokerBytes(snapshot.label),
                           brokerBytes(snapshot.error),
                           {},
                           candidates.data(),
                           snapshot.candidates.size()};
  std::ranges::copy(snapshot.eligibility, view.eligibility);
  const BrokerFrame frame(tgskk_broker_encode_snapshot(&view));
  const auto body = frame.bytes();
  return {body.begin(), body.end()};
}

inline Snapshot copyBrokerSnapshot(const TgskkBrokerSnapshot &view) {
  Snapshot snapshot{view.sequence,
                    view.epoch,
                    view.generation,
                    view.processed_keys,
                    view.flags,
                    view.selected,
                    view.count,
                    view.start,
                    view.mode,
                    view.ai,
                    view.persistence,
                    brokerText(view.committed),
                    brokerText(view.preedit),
                    brokerText(view.label),
                    brokerText(view.error),
                    {},
                    {},
                    view.failed != 0};
  std::ranges::copy(view.eligibility, snapshot.eligibility.begin());
  snapshot.candidates.reserve(view.candidate_count);
  for (const auto &candidate : std::span(view.candidates, view.candidate_count))
    snapshot.candidates.push_back(
        {brokerText(candidate.text), brokerText(candidate.annotation)});
  return snapshot;
}
inline Snapshot decodeBrokerSnapshot(std::span<const uint8_t> body,
                                     uint32_t inlineCandidates = 4) {
  TgskkBrokerSnapshot view{};
  std::array<TgskkBrokerCandidate, tgskk::candidatePageSize> candidates{};
  if (const char *error = tgskk_broker_decode_snapshot(
          {body.data(), body.size()}, inlineCandidates, &view,
          candidates.data(), candidates.size()))
    throw std::runtime_error(error);
  return copyBrokerSnapshot(view);
}
} // namespace tgskk::windows
