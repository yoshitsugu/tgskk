// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct TgskkBrokerDictionaries TgskkBrokerDictionaries;

/* The owner thread must hold the Windows writer lock when writable_path is
 * nonnull and release it only after destroying the dictionary store. */
TgskkBrokerDictionaries *
tgskk_broker_dictionaries_new(const char *dictionary, const char *encoding,
                              const char *writable_path, char **error);
void tgskk_broker_dictionaries_free(TgskkBrokerDictionaries *store);
void tgskk_broker_dictionaries_readonly(TgskkBrokerDictionaries *store,
                                        const char *path);

/* These values borrow the store. The runtime is only for reading: pass it to
 * functions that do not modify it. A read-only store has a null saver. A
 * read-only load can also replace the borrowed diagnostic. */
TgskkRuntime *
tgskk_broker_dictionaries_runtime(const TgskkBrokerDictionaries *store);
TgskkSaver *
tgskk_broker_dictionaries_saver(const TgskkBrokerDictionaries *store);
const char *
tgskk_broker_dictionaries_diagnostic(const TgskkBrokerDictionaries *store);

#ifdef __cplusplus
}
#endif
