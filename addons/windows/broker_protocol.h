// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "../common/candidates.h"
#include "broker_platform.h"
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
inline constexpr std::array<uint32_t, 10> specialKeys = {
    TGSKK_KEY_BACKSPACE, TGSKK_KEY_TAB,      TGSKK_KEY_RETURN, TGSKK_KEY_ESCAPE,
    TGSKK_KEY_LEFT,      TGSKK_KEY_UP,       TGSKK_KEY_RIGHT,  TGSKK_KEY_DOWN,
    TGSKK_KEY_PAGE_UP,   TGSKK_KEY_PAGE_DOWN};
inline int eligibilityIndex(uint32_t symbol, uint32_t modifiers) {
  if (modifiers & ~(TGSKK_MOD_SHIFT | TGSKK_MOD_CONTROL))
    return -1;
  if (symbol >= 0x20 && symbol <= 0x7e) {
    if (!(modifiers & TGSKK_MOD_CONTROL))
      return -2;
    return static_cast<int>((modifiers & TGSKK_MOD_SHIFT ? 95 : 0) + symbol -
                            0x20);
  }
  for (size_t i = 0; i < specialKeys.size(); ++i)
    if (symbol == specialKeys[i])
      return static_cast<int>(190 + i * 4 +
                              ((modifiers & TGSKK_MOD_CONTROL) ? 2 : 0) +
                              ((modifiers & TGSKK_MOD_SHIFT) ? 1 : 0));
  return -1;
}
inline bool isAsciiPassthrough(uint32_t mode, uint32_t symbol,
                               uint32_t modifiers) {
  return mode == asciiMode && eligibilityIndex(symbol, modifiers) == -2;
}
inline bool Snapshot::eligible(uint32_t symbol, uint32_t modifiers) const {
  if (isAsciiPassthrough(mode, symbol, modifiers))
    return false;
  const int i = eligibilityIndex(symbol, modifiers);
  return i == -2 ||
         (i >= 0 && (eligibility[static_cast<size_t>(i) / 8] & (1 << (i % 8))));
}
} // namespace tgskk::windows
