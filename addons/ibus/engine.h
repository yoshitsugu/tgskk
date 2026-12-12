#pragma once
#include "tgskk.h"
#include "../common/ffi.h"
#include "config.h"
#include <ibus.h>
#include <memory>
#include <string>
namespace tgskk_ibus {
struct Resources {
  Config config;
  tgskk::ffi::RuntimePtr runtime;
  tgskk::ffi::ZenzPtr ai;
  tgskk::ffi::SkkservPtr server;
  guint saveTimer = 0;
  explicit Resources(Config config);
  ~Resources();
  void save();
  void scheduleSave();
};
extern std::unique_ptr<Resources> resources;
GType engineType();
} // namespace tgskk_ibus
