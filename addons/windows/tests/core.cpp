#include "../broker_codec.h"
#include "tgskk-broker-dictionaries.h"
#include "tgskk-broker-core.h"
#include "tgskk-broker-services.h"
#include "tgskk.h"
#include <memory>
#include <cstdio>
#include <cstdlib>
#include <string>

static void require(bool value, const char *message) {
  if (!value) {
    std::fprintf(stderr, "%s\n", message);
    std::exit(1);
  }
}
static void verifyBrokerCore(const char *path) {
  using namespace tgskk::windows;
  const std::unique_ptr<TgskkBrokerCore, decltype(&tgskk_broker_core_free)>
      core(tgskk_broker_core_new(91), tgskk_broker_core_free);
  const auto openStore = [&] {
    auto *store =
        tgskk_broker_dictionaries_new(path, "utf-8", nullptr, nullptr);
    require(store != nullptr, "could not open broker base dictionary");
    return tgskk_broker_core_add_store(core.get(), store);
  };
  const auto publish = [&](const auto *store, uint64_t fingerprint,
                           TgskkBrokerServices *services) {
    auto *settings = tgskk_broker_core_prepare_engine(
        core.get(), fingerprint, 4, store, nullptr, "utf-8", nullptr);
    require(settings &&
                tgskk_broker_core_publish(core.get(), settings,
                                          brokerBytes("disabled"), services),
            "could not publish broker settings");
  };
  const auto *first = openStore();
  auto *services = tgskk_broker_services_new(0, nullptr, nullptr);
  require(services != nullptr, "could not open disabled broker services");
  publish(first, 11, services);

  Request request{};
  request.fingerprint = 11;
  const auto hello = brokerRequestView(request);
  require(tgskk_broker_core_validate_hello(core.get(), 1, &hello) &&
              tgskk_broker_core_connect(core.get(), 1, 11, nullptr) &&
              !tgskk_broker_core_validate_hello(core.get(), 1, &hello),
          "broker rejected valid Hello or accepted a duplicate");

  const auto exchange = [&](Op op, uint32_t argument = 0,
                            uint64_t generation = 0) {
    request.op = op;
    request.argument = argument;
    request.generation = generation;
    const auto view = brokerRequestView(request);
    TgskkBrokerKeyResult key{};
    if (op == Op::Key) {
      const auto *error =
          tgskk_broker_core_begin_key(core.get(), 1, &view, 100);
      require(!error, error);
      key = tgskk_broker_core_key(core.get(), 1, &view, 101);
    }
    const BrokerFrame frame(
        tgskk_broker_core_reply(core.get(), 1, &view, key, 102));
    ++request.sequence;
    return decodeBrokerSnapshot(frame.bytes());
  };
  const auto ready = exchange(Op::Hello);
  require(!ready.failed && ready.sequence == 1 && ready.epoch == 91 &&
              ready.persistence == 3,
          "broker Hello lost framing or read-only status");
  for (const unsigned char key : std::string("Kanji"))
    require(!exchange(Op::Key, key).failed, "broker did not process kana");
  require(tgskk_broker_core_check_reload(core.get(), 12, 12, 1) ==
              TGSKK_BROKER_RELOAD_WAITING,
          "broker allowed a dictionary reload during composition");

  const auto selecting = exchange(Op::Key, ' ');
  const auto passive = exchange(Op::Status);
  require(!passive.failed && (passive.flags & TGSKK_BROKER_FLAG_SELECTING) &&
              passive.processedKeys == 6 && passive.committed.empty() &&
              !passive.candidates.empty() &&
              passive.candidates.front().text == "漢字",
          "passive broker snapshot lost the current page or key count");
  const auto stale = exchange(Op::Select, 0, selecting.generation - 1);
  require(stale.failed && stale.error == "Stale candidate selection",
          "broker accepted a stale selection");
  const auto committed = exchange(Op::Select, 0, selecting.generation);
  require(!committed.failed && (committed.flags & TGSKK_BROKER_FLAG_CONSUMED) &&
              committed.committed == "漢字",
          "broker lost the selected candidate or its consumed flag");
  for (const auto op : {Op::Status, Op::Flush}) {
    const auto afterCommit = exchange(op);
    require(!afterCommit.failed && afterCommit.committed.empty() &&
                !(afterCommit.flags & (TGSKK_BROKER_FLAG_CONSUMED |
                                       TGSKK_BROKER_FLAG_MODE_CHANGED)),
            "passive broker reply replayed a prior action");
  }

  require(tgskk_broker_core_check_reload(core.get(), 12, 13, 1) ==
                  TGSKK_BROKER_RELOAD_MISMATCH &&
              tgskk_broker_core_check_reload(core.get(), 12, 12, 1) ==
                  TGSKK_BROKER_RELOAD_PAUSE,
          "broker lost the fingerprint or reload pause policy");
  const auto *second = openStore();
  require(tgskk_broker_core_has_services(core.get(), brokerBytes("disabled")),
          "broker forgot the reusable services");
  publish(second, 12, nullptr);
  tgskk_broker_core_tick(core.get(), 1'000);
  require(tgskk_broker_core_has_store(core.get(), first) &&
              tgskk_broker_core_has_engine(core.get(), 11) &&
              !exchange(Op::Status).failed,
          "broker dropped resources still in use by an old session");
  tgskk_broker_core_remove(core.get(), 1);
  tgskk_broker_core_tick(core.get(), 1'001);
  require(!tgskk_broker_core_has_store(core.get(), first) &&
              !tgskk_broker_core_has_engine(core.get(), 11) &&
              tgskk_broker_core_has_store(core.get(), second) &&
              exchange(Op::Status).failed,
          "broker retained a disconnected session or lost the warm engine");
}

static void verifyBrokerDictionaries(const char *path) {
  char *error = nullptr;
  const std::unique_ptr<TgskkBrokerDictionaries,
                        decltype(&tgskk_broker_dictionaries_free)>
      store(tgskk_broker_dictionaries_new(path, "utf-8", nullptr, &error),
            tgskk_broker_dictionaries_free);
  require(store && !error, "could not open read-only broker dictionaries");
  require(tgskk_broker_dictionaries_runtime(store.get()) &&
              !tgskk_broker_dictionaries_saver(store.get()),
          "read-only dictionary store exposed a saver");
  tgskk_broker_dictionaries_readonly(store.get(), path);
  require(std::string_view(tgskk_broker_dictionaries_diagnostic(store.get()))
                  .find("read-only") != std::string_view::npos,
          "loading read-only learning cleared the lock diagnostic");

  const auto *bad = tgskk_broker_dictionaries_new(path, "bad", nullptr, &error);
  require(!bad && error &&
              std::string_view(error).starts_with(
                  "Cannot initialize broker dictionary:"),
          "dictionary open failure lost its broker diagnostic");
  tgskk_string_free(error);
}

static void verifyUnavailableServices() {
  const auto statusFor = [](bool ai, TgskkBrokerServerConfig config) {
    const std::unique_ptr<TgskkBrokerServices,
                          decltype(&tgskk_broker_services_free)>
        services(tgskk_broker_services_new(ai, nullptr, nullptr),
                 tgskk_broker_services_free);
    require(services &&
                tgskk_broker_services_open_server(services.get(), &config),
            "could not initialize broker services");
    const auto status = tgskk_broker_services_status(services.get());
    require(status.ai == 3,
            "missing broker AI was reported as a running worker");
    return std::string(status.diagnostic);
  };
  TgskkBrokerServerConfig config{};
  require(statusFor(false, config).empty(),
          "disabled services returned a diagnostic");
  require(statusFor(true, config).find("AI worker or model is unavailable") !=
              std::string::npos,
          "missing AI lost its diagnostic");
  config.server_kind = TGSKK_BROKER_SERVER_GOOGLE;
  require(statusFor(true, config) == "Google SKK helper is unavailable",
          "missing SKK helper did not take diagnostic priority");
}

int main(int argc, char **argv) {
  require(argc == 2, "Usage: core-test dictionary");
  verifyUnavailableServices();
  verifyBrokerDictionaries(argv[1]);
  verifyBrokerCore(argv[1]);
  char *error = nullptr;
  auto *runtime = tgskk_runtime_new(argv[1], "utf-8", nullptr, &error);
  if (!runtime) {
    std::fprintf(stderr, "%s\n", error ? error : "runtime failed");
    return 1;
  }
  auto *session = tgskk_session_new(runtime, &error);
  require(session != nullptr, "session failed");
  for (const unsigned char key : std::string("Kanji")) {
    for (unsigned i = 0; i < 3; ++i)
      require(tgskk_session_may_process(session, key, 0) == 1,
              "eligibility rejected kana");
    const auto *view = tgskk_session_key(session, key, 0, 0);
    require(view && view->consumed, "input was not consumed");
  }
  auto *view = tgskk_session_key(session, 0x20, 0, 0);
  require(view && view->candidate_count > 0, "no conversion candidates");
  require(std::string(tgskk_candidate_text(session, 0)) == "漢字",
          "wrong first candidate");
  view = tgskk_session_key(session, 0xff0d, 0, 0);
  require(view && std::string(view->committed) == "漢字", "wrong commit");
  view = tgskk_session_reset(session);
  require(view && std::string(view->preedit).empty(),
          "reset retained composition");
  tgskk_session_free(session);
  tgskk_runtime_free(runtime);
  tgskk_string_free(error);
  std::puts("Windows C ABI kana, repeated eligibility, candidates, commit and "
            "reset passed.");
}
