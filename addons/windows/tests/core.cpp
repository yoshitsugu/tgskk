#include "../broker_codec.h"
#include "tgskk-broker-dictionaries.h"
#include "tgskk-broker-inputs.h"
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
static tgskk::windows::Snapshot brokerSnapshot(TgskkSession *session,
                                               tgskk::windows::Op operation) {
  TgskkBrokerSnapshot view{};
  std::array<TgskkBrokerCandidate, tgskk::candidatePageSize> slots{};
  const auto *error = tgskk_broker_snapshot_view(
      session, 9, 1, static_cast<uint32_t>(operation), 4, &view, slots.data(),
      slots.size());
  require(!error, error);
  return tgskk::windows::copyBrokerSnapshot(view);
}
static void verifyBrokerInputs(TgskkRuntime *runtime) {
  const std::unique_ptr<TgskkBrokerInputs, decltype(&tgskk_broker_inputs_free)>
      inputs(tgskk_broker_inputs_new(), tgskk_broker_inputs_free);
  std::unique_ptr<TgskkSession, decltype(&tgskk_session_free)> session(
      tgskk_session_new(runtime, nullptr), tgskk_session_free);
  require(session && tgskk_broker_inputs_adopt(inputs.get(), 1, session.get()),
          "could not adopt broker input");
  (void)session.release();
  std::unique_ptr<TgskkSession, decltype(&tgskk_session_free)> duplicate(
      tgskk_session_new(runtime, nullptr), tgskk_session_free);
  require(duplicate &&
              !tgskk_broker_inputs_adopt(inputs.get(), 1, duplicate.get()) &&
              tgskk_session_view(duplicate.get()),
          "rejected adoption took ownership of the duplicate input");
  auto *input = tgskk_broker_inputs_key(inputs.get(), 1);
  require(input != nullptr, "key did not activate the registered broker input");
  tgskk_session_key(input, 'K', TGSKK_MOD_SHIFT, 0);
  require(tgskk_broker_inputs_processed_keys(inputs.get()) == 1,
          "key did not update broker input counter");
  require(tgskk_broker_inputs_composing(inputs.get()),
          "broker reload gate did not see the active composition");
  tgskk_broker_inputs_remove(inputs.get(), 1);
  require(!tgskk_broker_inputs_composing(inputs.get()) &&
              !tgskk_broker_inputs_get(inputs.get(), 1),
          "removed broker input was retained");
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
  char *error = nullptr;
  auto *runtime = tgskk_runtime_new(argv[1], "utf-8", nullptr, &error);
  if (!runtime) {
    std::fprintf(stderr, "%s\n", error ? error : "runtime failed");
    return 1;
  }
  verifyBrokerInputs(runtime);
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
  const auto selecting = brokerSnapshot(session, tgskk::windows::Op::Status);
  require(selecting.sequence == 9 && selecting.epoch == 1 &&
              (selecting.flags & 4) && !selecting.candidates.empty() &&
              selecting.candidates.front().text == "漢字",
          "passive broker snapshot lost the current candidate page");
  view = tgskk_session_key(session, 0xff0d, 0, 0);
  require(view && std::string(view->committed) == "漢字", "wrong commit");
  const auto active = brokerSnapshot(session, tgskk::windows::Op::Key);
  require(active.committed == "漢字" && (active.flags & 1),
          "broker snapshot lost the current action");
  for (auto operation :
       {tgskk::windows::Op::Status, tgskk::windows::Op::Flush}) {
    const auto passive = brokerSnapshot(session, operation);
    require(passive.committed.empty() && !(passive.flags & 3),
            "passive broker snapshot replayed a prior action");
  }
  view = tgskk_session_reset(session);
  require(view && std::string(view->preedit).empty(),
          "reset retained composition");
  tgskk_session_free(session);
  tgskk_runtime_free(runtime);
  tgskk_string_free(error);
  std::puts("Windows C ABI kana, repeated eligibility, candidates, commit and "
            "reset passed.");
}
