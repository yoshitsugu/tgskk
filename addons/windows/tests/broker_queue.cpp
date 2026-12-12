// SPDX-License-Identifier: GPL-3.0-or-later
#include "../broker_queue.h"
#include "../../common/candidates.h"
#include <algorithm>
#include <cstdio>
#include <stdexcept>
using namespace tgskk::windows;
static void require(bool value, const char *message) {
  if (!value)
    throw std::runtime_error(message);
}
static std::shared_ptr<Client> client() {
  return std::make_shared<Client>(
      Handle(CreateEventW(nullptr, TRUE, FALSE, nullptr)));
}
static void verifyBrokerCodec() {
  const Request request{Op::Key, 0x0102030405060708, 2, 3, 4, 'k', 5, 7, "駅",
                        "へ"};
  const auto frame = encodeBrokerRequest(request);
  const auto decoded = decodeBrokerRequest(frame.bytes());
  require(decoded.sequence == request.sequence && decoded.context == "駅" &&
              decoded.right == "へ" && decoded.permissions == 7,
          "Broker request fields were lost at the FFI boundary");

  auto oversized = request;
  oversized.context.assign(8193, 'a');
  bool rejected = false;
  try {
    (void)encodeBrokerRequest(oversized);
  } catch (const std::runtime_error &error) {
    rejected = std::string_view(error.what()) == "Protocol string limit";
  }
  require(rejected, "Rust request encoder lost the string-limit diagnostic");

  Snapshot view;
  view.sequence = request.sequence;
  view.epoch = 2;
  view.generation = 3;
  view.processedKeys = 4;
  view.flags = TGSKK_BROKER_FLAG_SELECTING;
  view.selected = view.start = 4;
  view.count = 5;
  view.mode = 1;
  view.ai = 2;
  view.persistence = 1;
  view.preedit = "▼汽車";
  view.label = "ア";
  view.eligibility.front() = 0x81;
  view.eligibility.back() = 0xf0;
  view.candidates.push_back({"汽車", "注"});
  const auto reply = decodeBrokerSnapshot(encodeBrokerSnapshot(view));
  require(reply.sequence == view.sequence &&
              reply.eligibility == view.eligibility &&
              reply.candidates.size() == 1 &&
              reply.candidates.front().annotation == "注",
          "Broker snapshot fields were lost at the FFI boundary");
}
int main() {
  try {
    verifyBrokerCodec();
    Queue queue;
    auto first = client(), second = client();
    Request key;
    key.op = Op::Key;
    key.argument = 'a';
    key.sequence = 12;
    require(queue.submit({first, key}), "queue initial key");
    {
      ReloadPause pause(queue);
      require(queue.jobs.empty() && first->ready,
              "queued key was left waiting for dictionary I/O");
      auto deferred = decodeBrokerSnapshot(first->reply);
      require(deferred.sequence == 12 && deferred.epoch == queue.epoch &&
                  deferred.failed &&
                  deferred.flags == TGSKK_BROKER_FLAG_RELOAD_DEFERRED,
              "queued key lacked an explicit not-executed response");
      key.sequence = 13;
      require(queue.submit({second, key}) && second->ready &&
                  queue.jobs.empty(),
              "key arriving during reload was queued for execution");
      require(decodeBrokerSnapshot(second->reply).sequence == 13,
              "deferred key reply was mismatched");
    }
    require(queue.submit({first, key}) && queue.jobs.size() == 1,
            "queue did not resume after dictionary reload");
    for (uint32_t inlineCount : {0U, 2U, 7U}) {
      Snapshot page;
      page.epoch = 1;
      page.flags = TGSKK_BROKER_FLAG_SELECTING;
      page.count = 16;
      page.selected = 8;
      page.start = static_cast<uint32_t>(
          tgskk::candidatePageStart(page.selected, inlineCount));
      page.candidates.resize(std::min<uint32_t>(7, page.count - page.start));
      require(
          decodeBrokerSnapshot(encodeBrokerSnapshot(page), inlineCount).start ==
              page.start,
          "non-default inline count rejected a valid candidate page");
      bool rejected = false;
      try {
        (void)decodeBrokerSnapshot(encodeBrokerSnapshot(page), 4);
      } catch (const std::exception &) {
        rejected = true;
      }
      require(rejected, "wrong candidate page boundary was accepted");
    }
    std::puts("Reload queue handoff and configured candidate pages passed");
    return 0;
  } catch (const std::exception &error) {
    std::fprintf(stderr, "%s\n", error.what());
    return 1;
  }
}
