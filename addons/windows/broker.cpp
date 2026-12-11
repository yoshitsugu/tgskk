// SPDX-License-Identifier: GPL-3.0-or-later
#include "broker_queue.h"
#include "broker_rendezvous.h"
#include "tgskk-broker-core.h"
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdio>
#include <deque>
#include <map>
#include <mutex>
#include <optional>
#include <thread>
#include <utility>

using namespace tgskk::windows;
namespace {
Handle shutdownEvent;
BOOL WINAPI interrupt(DWORD) {
  if (shutdownEvent)
    SetEvent(shutdownEvent.value);
  return TRUE;
}
void serve(const std::shared_ptr<Client> &client,
           const std::shared_ptr<Queue> &queue, const Identity &identity) {
  try {
    if (!acceptPipe(client->channel.handle(), client->canceled.value, 1000))
      throw std::runtime_error("Client setup expired");
    verifyPeer(client->channel.handle(), true, identity);
    std::vector<uint8_t> bytes;
    while (!queue->stopped && client->channel.read(bytes, UINT64_MAX)) {
      auto q = decodeBrokerRequest(bytes);
      const auto now = monotonicMillis();
      if (q.sequence != client->next++ || q.deadline <= now)
        break;
      q.deadline = std::min<uint64_t>(
          q.deadline, now + (q.op == Op::Hello ? helloBudget : keyBudget));
      const auto deadline = q.deadline;
      {
        std::lock_guard lock(client->mutex);
        client->ready = false;
      }
      if (!queue->submit({client, std::move(q)}))
        break;
      std::unique_lock lock(client->mutex);
      const auto waiting = monotonicMillis();
      const auto remaining = deadline > waiting ? deadline - waiting : 0;
      if (!client->wake.wait_for(lock, std::chrono::milliseconds(remaining),
                                 [&] {
                                   return client->ready || !client->live ||
                                          queue->stopped;
                                 }) ||
          !client->ready)
        break;
      auto reply = std::move(client->reply);
      lock.unlock();
      if (!client->channel.write(reply, deadline))
        break;
    }
  } catch (
      ...) { /* A malformed or disconnected client loses only its session. */
  }
  client->live = false;
  --queue->connections;
  queue->wake.notify_one();
}
void acceptClients(Handle listener, PipeSecurity &security,
                   const Identity &identity, const std::wstring &name,
                   const std::shared_ptr<Queue> &queue) {
  while (!queue->stopped && acceptPipe(listener.value, shutdownEvent.value)) {
    std::shared_ptr<Client> client;
    try {
      verifyPeer(listener.value, true, identity);
      if (queue->connections >= 32)
        throw std::runtime_error("Connection limit");
      const auto nonce = randomId();
      const auto dedicated = name + L"-c-" + std::to_wstring(nonce);
      client = std::make_shared<Client>(makePipe(dedicated, security));
      ++queue->connections;
      {
        std::lock_guard lock(queue->mutex);
        std::erase_if(queue->clients,
                      [](const auto &c) { return c.expired(); });
        queue->clients.push_back(client);
      }
      try {
        std::thread(serve, client, queue, identity).detach();
      } catch (...) {
        --queue->connections;
        throw;
      }
      HANDLE copy = nullptr;
      if (!DuplicateHandle(GetCurrentProcess(), listener.value,
                           GetCurrentProcess(), &copy, 0, FALSE,
                           DUPLICATE_SAME_ACCESS))
        throw std::runtime_error("Rendezvous handle");
      Channel rendezvous{Handle(copy)};
      RendezvousWriter body;
      body.string(utf8(dedicated));
      const auto deadline = monotonicMillis() + 100;
      std::vector<uint8_t> ack;
      if (!rendezvous.write(body.data, deadline) ||
          !rendezvous.read(ack, deadline))
        throw std::runtime_error("Rendezvous expired");
      RendezvousReader confirmation(ack);
      if (confirmation.u64() != nonce)
        throw std::runtime_error("Invalid rendezvous acknowledgement");
      confirmation.end();
    } catch (...) {
      if (client) {
        client->live = false;
        SetEvent(client->canceled.value);
        CancelIoEx(client->channel.handle(), nullptr);
      }
    }
    DisconnectNamedPipe(listener.value);
  }
  // An unexpected listener failure must not leave an unreachable broker alive.
  if (!queue->stopped &&
      WaitForSingleObject(shutdownEvent.value, 0) != WAIT_OBJECT_0) {
    std::fputs("tgskk broker: listener stopped; shutting down\n", stderr);
    SetEvent(shutdownEvent.value);
  }
}
using DictionaryPtr =
    std::unique_ptr<TgskkBrokerDictionaries,
                    decltype(&tgskk_broker_dictionaries_free)>;
using ServicePtr =
    std::unique_ptr<TgskkBrokerServices, decltype(&tgskk_broker_services_free)>;

struct DictionaryLock {
  std::wstring userPath;
  std::wstring basePath;
  std::string encoding;
  Handle handle;
  const TgskkBrokerDictionaries *token = nullptr;
};

DictionaryPtr openDictionary(Config config, Handle &lock) {
  std::filesystem::create_directories(
      std::filesystem::path(config.userDictionary).parent_path());
  Handle user(
      CreateFileW(config.userDictionary.c_str(), GENERIC_READ | GENERIC_WRITE,
                  FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                  nullptr, OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr));
  if (user) {
    BY_HANDLE_FILE_INFORMATION information{};
    if (!GetFileInformationByHandle(user.value, &information) ||
        information.nNumberOfLinks != 1)
      throw std::runtime_error("User dictionary must not have hard links");
    std::wstring final(32768, L'\0');
    const auto n = GetFinalPathNameByHandleW(user.value, final.data(),
                                             static_cast<DWORD>(final.size()),
                                             FILE_NAME_NORMALIZED);
    if (!n || n >= final.size())
      throw std::runtime_error("User dictionary canonical path");
    final.resize(n);
    config.userDictionary = final;
    lock = Handle(CreateFileW((final + L".lock").c_str(),
                              GENERIC_READ | GENERIC_WRITE,
                              FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr,
                              OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr));
    OVERLAPPED overlap{};
    if (lock && !LockFileEx(lock.value,
                            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
                            0, 1, 0, &overlap))
      lock = Handle();
  }
  user = Handle();
  char *error = nullptr;
  const auto dictionary = utf8(config.dictionary),
             userDictionary = utf8(config.userDictionary);
  DictionaryPtr store(tgskk_broker_dictionaries_new(
                          dictionary.c_str(), config.encoding.c_str(),
                          lock ? userDictionary.c_str() : nullptr, &error),
                      tgskk_broker_dictionaries_free);
  const std::unique_ptr<char, decltype(&tgskk_string_free)> diagnostic(
      error, tgskk_string_free);
  if (!store)
    throw std::runtime_error(
        diagnostic ? diagnostic.get() : "Cannot initialize broker dictionary");
  if (!lock && std::filesystem::exists(config.userDictionary))
    tgskk_broker_dictionaries_readonly(store.get(), userDictionary.c_str());
  return store;
}
ServicePtr openServices(const Config &config) {
  const bool aiAvailable = config.ai &&
                           std::filesystem::exists(config.worker) &&
                           std::filesystem::exists(config.model);
  const auto worker = aiAvailable ? utf8(config.worker) : std::string{};
  const auto model = aiAvailable ? utf8(config.model) : std::string{};
  ServicePtr resources(tgskk_broker_services_new(
                           config.ai, aiAvailable ? worker.c_str() : nullptr,
                           aiAvailable ? model.c_str() : nullptr),
                       tgskk_broker_services_free);
  if (!resources)
    throw std::runtime_error("Cannot initialize broker services");
  const bool google = config.server == "Google";
  const bool helperAvailable = google && std::filesystem::exists(config.helper);
  const auto helper = helperAvailable ? utf8(config.helper) : std::string{};
  const auto server = google ? TGSKK_BROKER_SERVER_GOOGLE
                      : config.server == "Custom"
                          ? TGSKK_BROKER_SERVER_CUSTOM
                          : TGSKK_BROKER_SERVER_DISABLED;
  const TgskkBrokerServerConfig options{
      helperAvailable ? helper.c_str() : nullptr, config.host.c_str(),
      config.serverEncoding.c_str(), static_cast<uint32_t>(server),
      config.port};
  if (!tgskk_broker_services_open_server(resources.get(), &options))
    throw std::runtime_error("Invalid broker SKK server configuration");
  return resources;
}

// Lengths preserve the previous exact, field-by-field equality, including
// Windows UTF-16 path code units and separators embedded in settings values.
std::string serviceKey(const Config &config) {
  std::string key;
  const auto append = [&](auto field) {
    const size_t size = field.size() * sizeof(*field.data());
    key.append(reinterpret_cast<const char *>(&size), sizeof(size));
    key.append(reinterpret_cast<const char *>(field.data()), size);
  };
  key.push_back(config.ai ? '1' : '0');
  append(std::wstring_view(config.worker));
  append(std::wstring_view(config.model));
  append(std::string_view(config.server));
  append(std::wstring_view(config.helper));
  append(std::string_view(config.host));
  append(std::string_view(config.serverEncoding));
  append(std::to_string(config.port));
  return key;
}

class ReloadWaiting : public std::runtime_error {
public:
  ReloadWaiting()
      : std::runtime_error("Dictionary reload waits for pending input") {}
};

class BrokerHost {
  Config origin;
  std::shared_ptr<Queue> queue;
  std::map<uint64_t, std::shared_ptr<Client>> clients;
  // Dropping the Rust store and its saver precedes unlocking its file.
  std::vector<DictionaryLock> locks;
  std::unique_ptr<TgskkBrokerCore, decltype(&tgskk_broker_core_free)> core;

  void settings(uint64_t fingerprint) {
    if (tgskk_broker_core_has_engine(core.get(), fingerprint))
      return;
    if (const char *error = tgskk_broker_core_reload_error(
            core.get(), fingerprint, monotonicMillis()))
      throw std::runtime_error(error);
    try {
      const auto config = Config::load(origin.home, origin.broker);
      const auto existing = std::ranges::find_if(locks, [&](const auto &lock) {
        return CompareStringOrdinal(lock.userPath.c_str(), -1,
                                    config.userDictionary.c_str(), -1,
                                    TRUE) == CSTR_EQUAL;
      });
      const bool alternate =
          existing != locks.end() && (existing->basePath != config.dictionary ||
                                      existing->encoding != config.encoding);
      std::optional<ReloadPause> pause;
      switch (tgskk_broker_core_check_reload(
          core.get(), fingerprint, config.fingerprint,
          existing == locks.end() || alternate)) {
      case TGSKK_BROKER_RELOAD_MISMATCH:
        throw std::runtime_error("Settings changed during connection; retry");
      case TGSKK_BROKER_RELOAD_WAITING:
        throw ReloadWaiting();
      case TGSKK_BROKER_RELOAD_PAUSE:
        pause.emplace(*queue);
        break;
      }
      const TgskkBrokerDictionaries *token;
      if (existing == locks.end()) {
        DictionaryLock native{config.userDictionary, config.dictionary,
                              config.encoding, Handle(), nullptr};
        auto store = openDictionary(config, native.handle);
        locks.push_back(std::move(native));
        token = tgskk_broker_core_add_store(core.get(), store.release());
        locks.back().token = token;
      } else {
        token = existing->token;
      }
      char *error = nullptr;
      const auto base = alternate ? utf8(config.dictionary) : std::string{};
      std::unique_ptr<TgskkBrokerPreparedEngine,
                      decltype(&tgskk_broker_core_free_engine)>
          engine(tgskk_broker_core_prepare_engine(
                     core.get(), fingerprint, config.inlineCandidates, token,
                     alternate ? base.c_str() : nullptr,
                     config.encoding.c_str(), &error),
                 tgskk_broker_core_free_engine);
      const std::unique_ptr<char, decltype(&tgskk_string_free)> diagnostic(
          error, tgskk_string_free);
      if (!engine)
        throw std::runtime_error(diagnostic ? diagnostic.get()
                                            : "Cannot reload dictionary");
      const auto key = serviceKey(config);
      ServicePtr services(nullptr, tgskk_broker_services_free);
      if (!tgskk_broker_core_has_services(core.get(), brokerBytes(key)))
        services = openServices(config);
      if (!tgskk_broker_core_publish(core.get(), engine.release(),
                                     brokerBytes(key), services.release()))
        throw std::runtime_error("Cannot publish broker settings");
    } catch (const ReloadWaiting &) {
      throw;
    } catch (const std::exception &error) {
      tgskk_broker_core_reload_failed(core.get(), fingerprint,
                                      monotonicMillis(), error.what());
      throw;
    }
  }

public:
  BrokerHost(const Config &config, std::shared_ptr<Queue> transport)
      : origin(config), queue(std::move(transport)),
        core(tgskk_broker_core_new(queue->epoch), tgskk_broker_core_free) {
    settings(config.fingerprint);
  }

  void tick() {
    std::erase_if(clients, [&](const auto &item) {
      if (item.second->live)
        return false;
      tgskk_broker_core_remove(core.get(), item.first);
      return true;
    });
    tgskk_broker_core_tick(core.get(), monotonicMillis());
    std::erase_if(locks, [&](const auto &lock) {
      return !tgskk_broker_core_has_store(core.get(), lock.token);
    });
  }

  BrokerFrame process(const Job &job) {
    const auto &q = job.request;
    const auto id = job.client->id;
    const auto request = brokerRequestView(q);
    TgskkBrokerFrame reply{};
    try {
      if (q.op == Op::Hello) {
        if (!tgskk_broker_core_validate_hello(core.get(), id, &request))
          throw std::runtime_error("Invalid hello");
        settings(q.fingerprint);
        const auto entry = clients.emplace(id, job.client).first;
        char *error = nullptr;
        if (!tgskk_broker_core_connect(core.get(), id, q.fingerprint, &error)) {
          clients.erase(entry);
          const std::unique_ptr<char, decltype(&tgskk_string_free)> diagnostic(
              error, tgskk_string_free);
          throw std::runtime_error(diagnostic ? diagnostic.get()
                                              : "Cannot create broker session");
        }
      }
      TgskkBrokerKeyResult key{};
      uint64_t now = 0;
      if (q.op == Op::Key) {
        const auto started = monotonicMillis();
        if (const char *error =
                tgskk_broker_core_begin_key(core.get(), id, &request, started))
          throw std::runtime_error(error);
        const auto timeoutCheck =
            q.argument == ' ' && q.modifiers != TGSKK_MOD_SHIFT
                ? monotonicMillis()
                : started;
        key = tgskk_broker_core_key(core.get(), id, &request, timeoutCheck);
        if (key.succeeded && key.network)
          now = monotonicMillis();
      } else if (q.op == Op::Flush) {
        now = monotonicMillis();
      }
      reply = tgskk_broker_core_reply(core.get(), id, &request, key, now);
    } catch (const std::exception &error) {
      reply = tgskk_broker_core_failure(queue->epoch, q.sequence, error.what());
    }
    return BrokerFrame(reply);
  }

  bool flush() {
    const auto deadline = monotonicMillis() + 5000;
    do {
      if (tgskk_broker_core_flush(core.get(), monotonicMillis()))
        return true;
      Sleep(1);
    } while (monotonicMillis() < deadline);
    return false;
  }
};
} // namespace
int wmain(int argc, wchar_t **argv) {
  try {
    const auto identity = Identity::current();
    std::wstring home = homeDirectory();
    if (argc == 3 && std::wstring(argv[1]) == L"--home")
      home = canonicalPath(argv[2]);
    else if (argc != 1)
      throw std::runtime_error(
          "Usage: tgskk-broker [--home absolute-directory]");
    const auto config = Config::load(home, executablePath());
    PipeSecurity security(identity);
    const auto name = endpoint(identity, config.home, config.broker);
    Handle listener;
    try {
      listener = makePipe(name, security);
    } catch (const std::exception &error) {
      std::fprintf(stderr, "tgskk broker endpoint: %s\n", error.what());
      return 2;
    }
    Handle children(CreateJobObjectW(nullptr, nullptr));
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if (!children ||
        !SetInformationJobObject(children.value,
                                 JobObjectExtendedLimitInformation, &limits,
                                 sizeof(limits)) ||
        !AssignProcessToJobObject(children.value, GetCurrentProcess()))
      throw std::runtime_error("Cannot contain helper processes");
    // Keep the job until kernel process teardown; closing it also kills us.
    children.value = INVALID_HANDLE_VALUE;
    auto queue = std::make_shared<Queue>();
    BrokerHost broker(config, queue);
    // The single input owner must not compete at the scorer's CPU priority.
    if (!SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL))
      throw std::runtime_error("Cannot prioritize broker input thread");
    shutdownEvent = Handle(CreateEventW(nullptr, TRUE, FALSE, nullptr));
    if (!shutdownEvent)
      throw std::runtime_error("Cannot create shutdown event");
    SetConsoleCtrlHandler(interrupt, TRUE);
    std::thread acceptor(acceptClients, std::move(listener), std::ref(security),
                         identity, name, queue);
    while (WaitForSingleObject(shutdownEvent.value, 0) != WAIT_OBJECT_0) {
      broker.tick();
      Job job;
      {
        std::unique_lock lock(queue->mutex);
        if (!queue->wake.wait_for(lock, std::chrono::milliseconds(20),
                                  [&] { return !queue->jobs.empty(); }))
          continue;
        job = std::move(queue->jobs.front());
        queue->jobs.pop_front();
      }
      if (!job.client->live || monotonicMillis() >= job.request.deadline)
        continue;
      std::vector<uint8_t> result;
      try {
        const auto frame = broker.process(job);
        const auto bytes = frame.bytes();
        result.assign(bytes.begin(), bytes.end());
      } catch (...) {
        job.client->live = false;
        job.client->wake.notify_one();
        continue;
      }
      {
        std::lock_guard lock(job.client->mutex);
        if (job.client->live && monotonicMillis() < job.request.deadline) {
          job.client->reply = std::move(result);
          job.client->ready = true;
          job.client->wake.notify_one();
        }
      }
    }
    queue->stopped = true;
    {
      std::lock_guard lock(queue->mutex);
      for (const auto &weak : queue->clients)
        if (const auto client = weak.lock()) {
          client->live = false;
          SetEvent(client->canceled.value);
          CancelIoEx(client->channel.handle(), nullptr);
          client->wake.notify_one();
        }
    }
    queue->wake.notify_all();
    acceptor.join();
    if (!broker.flush())
      throw std::runtime_error(
          "Dictionary flush did not finish; unsaved learning remains");
    return 0;
  } catch (const std::exception &error) {
    std::fprintf(stderr, "tgskk broker: %s\n", error.what());
    return 1;
  }
}
