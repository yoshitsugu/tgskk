// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "../common/candidates.h"
#include "broker_platform.h"
#include "tgskk-broker-session.h"
#include "tgskk.h"
#include <array>
#include <stdexcept>

namespace tgskk::windows {
inline constexpr uint64_t keyBudget = 50, helloBudget = 3000;
inline constexpr uint32_t reloadDeferred = 32;
inline constexpr uint8_t asciiMode = 4;
enum class Op : uint32_t {
  Hello,
  Key,
  Choose,
  Select,
  Reset,
  Mode,
  Flush,
  Status
};
inline uint8_t modeFromLabel(const char *label) {
  const std::string value = label ? label : "";
  return value == "ア"   ? 1
         : value == "ｱ"  ? 2
         : value == "Ａ" ? 3
         : value == "A"  ? asciiMode
                         : 0;
}
struct Request {
  Op op = Op::Hello;
  uint64_t sequence = 1, deadline = 0, fingerprint = 0, generation = 0;
  uint32_t argument = 0, modifiers = 0, permissions = 0;
  std::string context, right;
};
struct Candidate {
  std::string text, annotation;
};
struct Snapshot {
  uint64_t sequence = 0, epoch = 0, generation = 0, processedKeys = 0;
  uint32_t flags = 0, selected = 0, count = 0, start = 0, mode = 0;
  uint32_t ai = 3, persistence = 0;
  std::string committed, preedit, label, error;
  std::array<uint8_t, 32> eligibility{};
  std::vector<Candidate> candidates;
  bool failed = false;
  bool eligible(uint32_t symbol, uint32_t modifiers) const;
};
inline bool isAsciiPassthrough(uint32_t mode, uint32_t symbol,
                               uint32_t modifiers) {
  return tgskk_broker_is_ascii_passthrough(mode, symbol, modifiers);
}
inline bool Snapshot::eligible(uint32_t symbol, uint32_t modifiers) const {
  return tgskk_broker_is_eligible(mode, eligibility.data(), symbol, modifiers);
}
} // namespace tgskk::windows
