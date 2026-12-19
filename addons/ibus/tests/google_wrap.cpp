// SPDX-License-Identifier: GPL-3.0-or-later
#include "tgskk.h"
#include <cstdlib>

// Starts the test's fake helper in place of the installed Google helper.
extern "C" TgskkSkkserv *__real_tgskk_skkserv_google_new(const char *,
                                                         uint32_t, char **);
extern "C" TgskkSkkserv *
__wrap_tgskk_skkserv_google_new(const char *, uint32_t wait_ms, char **error) {
  return __real_tgskk_skkserv_google_new(
      std::getenv("TGSKK_TEST_GOOGLE_HELPER"), wait_ms, error);
}
