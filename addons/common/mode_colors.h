// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk.h"
#include <cstdint>
#include <string_view>

// Mode colors are decided by tgskk-frontend; the label is compared as bytes.

namespace tgskk {
struct ModeColors {
  uint32_t background, foreground, border;
};

inline ModeColors modeColors(std::string_view label) {
  const auto colors = tgskk_mode_colors(label.data(), label.size());
  return {colors.background, colors.foreground, colors.border};
}
} // namespace tgskk
