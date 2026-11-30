#ifndef ARDIA_LINUX_AC_LINUX_SYNC_H_
#define ARDIA_LINUX_AC_LINUX_SYNC_H_

#include <cstdint>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

#include "ardia/linux/ac_linux_sync_json.h"
#include "ardia/linux/ac_linux_sync_keys.h"
#include "ardia/linux/ac_linux_sync_keystore.h"

namespace ardia::linux_sync {

enum class Route {
  kCore,
  kLeased,
  kDisclose,
  kChooseFolder,
  kSaveKit,
  kReveal,
  kPasswords,
  kClaim,
  kRelease,
  kRelayPhrase,
  kTakeRelayedPhrase,
  kSettleRelayedPhrase,
  kNothing,
};

struct Method {
  const char* name;
  Route route;
};

inline constexpr Method kMethods[] = {
    {"ArdiaSync.folderInfo", Route::kCore},
    {"ArdiaSync.chooseFolder", Route::kChooseFolder},
    {"ArdiaSync.deviceName", Route::kCore},
    {"ArdiaSync.status", Route::kCore},
    {"ArdiaSync.createPhrase", Route::kLeased},
    {"ArdiaSync.enterPhrase", Route::kLeased},
    {"ArdiaSync.unlock", Route::kLeased},
    {"ArdiaSync.forget", Route::kLeased},
    {"ArdiaSync.chainStatus", Route::kCore},
    {"ArdiaSync.createChain", Route::kLeased},
    {"ArdiaSync.write", Route::kLeased},
    {"ArdiaSync.read", Route::kLeased},
    {"ArdiaSync.remove", Route::kLeased},
    {"ArdiaSync.deleteChain", Route::kLeased},
    {"ArdiaSync.sealLocal", Route::kLeased},
    {"ArdiaSync.openLocal", Route::kLeased},
    {"ArdiaSync.recoveryWords", Route::kDisclose},
    {"ArdiaSync.qrCode", Route::kDisclose},
    {"ArdiaSync.copyRecoveryPhrase", Route::kDisclose},
    {"ArdiaSync.saveRecoveryKit", Route::kSaveKit},
    {"ArdiaSync.recoveryKitPreview", Route::kNothing},
    {"ArdiaSync.copyRecoveryKit", Route::kNothing},
    {"ArdiaSync.shareRecoveryKit", Route::kNothing},
    {"ArdiaSync.revealFolder", Route::kReveal},
    {"ArdiaSync.readPasswords", Route::kPasswords},
    {"ArdiaSync.savePassword", Route::kPasswords},
    {"ArdiaSync.claimAuthority", Route::kClaim},
    {"ArdiaSync.releaseAuthority", Route::kRelease},
    {"ArdiaSync.relayPhrase", Route::kRelayPhrase},
    {"ArdiaSync.takeRelayedPhrase", Route::kTakeRelayedPhrase},
    {"ArdiaSync.settleRelayedPhrase", Route::kSettleRelayedPhrase},
    {"ArdiaSync.core", Route::kCore},
};

inline constexpr int64_t kAuthorityLeaseMs = 30000;
inline constexpr int64_t kDisclosureValidityMs = 60000;
inline constexpr size_t kMaxPayloadBytes = 32u * 1024 * 1024;
inline constexpr size_t kMaxPhraseBytes = 4096;
inline constexpr size_t kMaxScopeBytes = 512;
inline constexpr size_t kMaxKnownIds = 200000;
inline constexpr char kLocalScopeTag[] = "local";
inline constexpr char kLocalFileId[] = "state";
inline constexpr char kKitTextName[] = "Ardia Recovery Kit.txt";
inline constexpr size_t kMaxProfileBytes = 256;
inline constexpr size_t kMaxLoginOriginBytes = 2048;
inline constexpr size_t kMaxLoginUsernameBytes = 1024;
inline constexpr size_t kMaxLoginPasswordBytes = 65536;
inline constexpr size_t kMaxSealedPasswordBytes = 131072;
inline constexpr size_t kMaxSyncedFieldBytes = 65536;
inline constexpr size_t kMaxRelayedPhrases = 4;
inline constexpr size_t kRelayTicketChars = 32;
inline constexpr int64_t kRelayTakeMs = 10000;
inline constexpr int64_t kRelayRunMs = 900000;
inline constexpr char kPhraseRelayEvent[] = "phraseRelay";

std::optional<Route> RouteOf(std::string_view method);

struct Outcome {
  static Outcome Value(JsonValue value);
  static Outcome Error(std::string code, std::string message);

  bool ok = true;
  JsonValue value;
  std::string code;
  std::string message;
};

class StoredLogin {
 public:
  StoredLogin() = default;
  StoredLogin(std::string realm, std::string username, std::string&& password, double created_ms);
  StoredLogin(StoredLogin&& other) noexcept;
  StoredLogin& operator=(StoredLogin&& other) noexcept;
  StoredLogin(const StoredLogin&) = delete;
  StoredLogin& operator=(const StoredLogin&) = delete;
  ~StoredLogin();

  std::string realm;
  std::string username;
  std::string password;
  double created_ms = 0;
  double modified_ms = 0;
};

struct LoginRead {
  bool complete = false;
  std::vector<StoredLogin> logins;
};

struct PasswordSave {
  std::string profile;
  std::string origin;
  std::string username;
  std::string sealed;
  std::optional<std::string> replaced;
  bool holdable = true;
};

struct SyncedLogin {
  StoredLogin login;
  std::optional<StoredLogin> replaced;
};

std::optional<std::string> LoginOrigin(std::string_view realm);
std::optional<std::string> ReadPasswordsProfile(const std::vector<JsonValue>& args);
std::optional<PasswordSave> ParsePasswordSave(const std::vector<JsonValue>& args);

class AuthorityLease {
 public:
  bool Claim(std::string_view caller, int64_t now_ms);
  void Release(std::string_view caller);
  bool Holds(std::string_view caller, int64_t now_ms) const;
  const std::string& holder() const { return holder_; }

 private:
  std::string holder_;
  int64_t expires_ms_ = 0;
};

struct RelayedPhrase {
  RelayedPhrase() = default;
  RelayedPhrase(std::string folder, std::string&& phrase);
  RelayedPhrase(RelayedPhrase&& other) noexcept;
  RelayedPhrase& operator=(RelayedPhrase&& other) noexcept;
  RelayedPhrase(const RelayedPhrase&) = delete;
  RelayedPhrase& operator=(const RelayedPhrase&) = delete;
  ~RelayedPhrase();

  std::string folder;
  std::string phrase;
};

class PhraseRelays {
 public:
  enum class Opened { kOpened, kNoAuthority, kBusy, kArgument };

  Opened Open(std::string ticket, std::string caller, std::string target, RelayedPhrase phrase, int64_t now_ms,
              std::vector<std::string>& superseded);
  std::optional<RelayedPhrase> Take(std::string_view ticket, std::string_view caller, int64_t now_ms);
  bool Settle(std::string_view ticket, std::string_view caller);
  std::vector<std::string> DropCaller(std::string_view caller);
  std::vector<std::string> DropTarget(std::string_view target);
  std::vector<std::string> DropTargetsOtherThan(std::string_view holder);
  std::vector<std::string> Expire(int64_t now_ms);
  bool empty() const { return entries_.empty(); }
  size_t size() const { return entries_.size(); }

 private:
  struct Entry {
    std::string ticket;
    std::string caller;
    std::string target;
    RelayedPhrase phrase;
    int64_t opened_ms = 0;
    bool taken = false;
  };

  template <typename Ends>
  std::vector<std::string> DropWhere(Ends ends);

  std::vector<Entry> entries_;
};

bool ValidRelayTicket(std::string_view ticket);
bool ValidRelayedPhraseResult(const JsonValue& result);

class DisclosureWindow {
 public:
  bool Fresh(int64_t now_ms) const { return granted_ms_ && now_ms - *granted_ms_ < kDisclosureValidityMs; }
  void Grant(int64_t now_ms) { granted_ms_ = now_ms; }
  void Revoke() { granted_ms_.reset(); }

 private:
  std::optional<int64_t> granted_ms_;
};

struct OpenFailureCounts {
  void Note(OpenError error);
  bool empty() const { return format + authentication + too_large + other == 0; }
  JsonValue ToJson() const;

  double format = 0;
  double authentication = 0;
  double too_large = 0;
  double other = 0;
};

struct CoreOptions {
  std::string default_folder;
  std::string device_name;
};

class SyncCore {
 public:
  SyncCore(std::unique_ptr<KeyStore> store, CoreOptions options);
  ~SyncCore();
  SyncCore(const SyncCore&) = delete;
  SyncCore& operator=(const SyncCore&) = delete;

  Outcome Dispatch(std::string_view method, const std::vector<JsonValue>& args, int64_t now_seconds);
  Outcome SaveKit(const std::string& path, std::string_view created);
  Outcome SealLogins(LoginRead read);
  std::optional<SyncedLogin> OpenLogin(const PasswordSave& save);

  bool unlocked() const { return keys_ != nullptr; }
  bool unreadable() const { return unreadable_; }
  bool forgotten_since(uint64_t generation) const { return generation_ != generation; }
  uint64_t generation() const { return generation_; }
  const CoreOptions& options() const { return options_; }

 private:
  Outcome FolderInfo(const std::vector<JsonValue>& args);
  Outcome CreatePhrase(const std::vector<JsonValue>& args);
  Outcome EnterPhrase(const std::vector<JsonValue>& args);
  Outcome Unlock(const std::vector<JsonValue>& args);
  Outcome ResumeFromKeyring(const std::string& account, const std::string& folder);
  Outcome Forget(const std::vector<JsonValue>& args);
  Outcome ChainStatus(const std::vector<JsonValue>& args);
  Outcome CreateChain(const std::vector<JsonValue>& args);
  Outcome Write(const std::vector<JsonValue>& args);
  Outcome Read(const std::vector<JsonValue>& args, int64_t now_seconds);
  Outcome Remove(const std::vector<JsonValue>& args);
  Outcome DeleteChain(const std::vector<JsonValue>& args);
  Outcome SealLocal(const std::vector<JsonValue>& args);
  Outcome OpenLocal(const std::vector<JsonValue>& args);
  Outcome RecoveryWords();
  Outcome Status();

  void SetEntropy(std::optional<Bytes> entropy, std::string account = std::string());
  bool HoldsKeyFor(const std::string& account) const;
  void SaveHeldKey(int64_t now_seconds);

  std::unique_ptr<KeyStore> store_;
  CoreOptions options_;
  Bytes entropy_;
  std::unique_ptr<SyncKeys> keys_;
  bool unreadable_ = false;
  uint64_t generation_ = 0;
  KeyStatus last_key_status_ = KeyStatus::kNotFound;
  std::string key_account_;
  std::string unreadable_account_;
  std::string unsaved_account_;
  int64_t next_held_key_save_ = 0;
};

inline constexpr char kPasswordManagerHintFormat[] = "x-kde-passwordManagerHint";
inline constexpr char kPasswordManagerHintValue[] = "secret";

struct ClipboardWrite {
  std::string text;
  std::vector<std::pair<std::string, std::string>> raw;
  bool confidential = true;
};

ClipboardWrite PhraseClipboard(std::string words);

std::string KitText(const std::vector<std::string>& words, std::string_view created, std::string_view device);
std::string LossyUtf8(const Bytes& data);
std::string HostDeviceName();
std::string DefaultFolder(std::string_view home);

}

#endif
