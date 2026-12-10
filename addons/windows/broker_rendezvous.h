// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "broker_platform.h"
#include <stdexcept>

namespace tgskk::windows {
class RendezvousWriter {
public:
  std::vector<uint8_t> data;
  void u32(uint32_t n) {
    for (unsigned i = 0; i < 4; ++i)
      data.push_back(static_cast<uint8_t>(n >> (i * 8)));
  }
  void u64(uint64_t n) {
    u32(static_cast<uint32_t>(n));
    u32(static_cast<uint32_t>(n >> 32));
  }
  void string(const std::string &s) {
    if (s.size() > 8192)
      throw std::runtime_error("Protocol string limit");
    wide(s);
    u32(static_cast<uint32_t>(s.size()));
    data.insert(data.end(), s.begin(), s.end());
    if (data.size() > 65536)
      throw std::runtime_error("Protocol frame limit");
  }
};
class RendezvousReader {
  const std::vector<uint8_t> &data;
  size_t offset = 0;

public:
  explicit RendezvousReader(const std::vector<uint8_t> &bytes) : data(bytes) {
    if (data.size() > 65536)
      throw std::runtime_error("Protocol frame limit");
  }
  uint32_t u32() {
    if (data.size() - offset < 4)
      throw std::runtime_error("Truncated protocol integer");
    uint32_t n = 0;
    for (unsigned i = 0; i < 4; ++i)
      n |= uint32_t(data[offset++]) << (i * 8);
    return n;
  }
  uint64_t u64() {
    const uint64_t low = u32();
    return low | (uint64_t(u32()) << 32);
  }
  std::string string() {
    const auto n = u32();
    if (n > 8192 || n > data.size() - offset)
      throw std::runtime_error("Protocol string limit");
    std::string s(data.begin() + offset, data.begin() + offset + n);
    offset += n;
    wide(s);
    return s;
  }
  void end() {
    if (offset != data.size())
      throw std::runtime_error("Trailing protocol data");
  }
};
} // namespace tgskk::windows
