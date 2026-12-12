// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk.h"
#include <memory>
#include <string>

namespace tgskk::ffi {
template <auto Free> struct Deleter {
  template <typename T> void operator()(T *handle) const noexcept {
    Free(handle);
  }
};
template <typename T, auto Free>
using Owned = std::unique_ptr<T, Deleter<Free>>;

using RuntimePtr = Owned<TgskkRuntime, tgskk_runtime_free>;
using SessionPtr = Owned<TgskkSession, tgskk_session_free>;
using ZenzPtr = Owned<TgskkZenz, tgskk_zenz_free>;
using SkkservPtr = Owned<TgskkSkkserv, tgskk_skkserv_free>;
using StringPtr = Owned<char, tgskk_string_free>;

// Owns the message that a tgskk call hands back through `char **error`.
class Error {
public:
  Error() = default;
  Error(const Error &) = delete;
  Error &operator=(const Error &) = delete;
  ~Error() { tgskk_string_free(message_); }

  // Frees the previous message, so one Error can serve several calls.
  char **out() noexcept {
    tgskk_string_free(message_);
    message_ = nullptr;
    return &message_;
  }
  std::string text(const char *fallback) const {
    return message_ ? message_ : fallback;
  }

private:
  char *message_ = nullptr;
};
} // namespace tgskk::ffi
