#include <cassert>
#include <cstdio>
#include <functional>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <utility>
#include <vector>

#include "base/task/sequenced_task_runner.h"
#include "base/timer/timer.h"
#include "chrome/browser/ardia/ac_engine.h"
#include "components/password_manager/core/browser/features/password_features.h"
#include "components/password_manager/core/browser/password_store/password_store_interface.h"

void ac_passwords_replace(ardia::Call& call);
extern const ardia::Sensitive ac_passwords_replace_sensitive;

namespace {

using password_manager::ConditionalLoginWrite;
using password_manager::ConditionalLoginWriteKind;
using password_manager::ConditionalLoginWriteResult;
using password_manager::PasswordForm;
using password_manager::PasswordString;
using password_manager::StoredCredential;

constexpr int64_t kCreatedUs = 1700000000123456;
constexpr double kCreatedMs = 1700000000123.456;

struct Row {
  std::string realm;
  std::u16string username;
  std::u16string password;
  bool blocked = false;
  bool federated = false;
  std::u16string username_element;
  std::string url;
  int64_t created_us = kCreatedUs;
};

StoredCredential Make(const Row& row) {
  StoredCredential credential;
  credential.signon_realm = row.realm;
  credential.url = GURL(row.url.empty() ? row.realm : row.url);
  credential.username_value = row.username;
  credential.password_value = PasswordString(std::u16string(row.password));
  credential.blocked_by_user = row.blocked;
  credential.federation_origin.valid = row.federated;
  credential.username_element = row.username_element;
  credential.in_store = PasswordForm::Store::kProfileStore;
  credential.date_created = base::Time::FromMicroseconds(row.created_us);
  credential.password_issues[1] = 1;
  return credential;
}

base::SequencedTaskRunner& Runner() { return *base::SequencedTaskRunner::GetCurrentDefault(); }

class FakeStore : public password_manager::PasswordStoreInterface {
 public:
  std::vector<StoredCredential> rows;
  int writes = 0;
  int committed = 0;
  bool answers = true;
  bool fails = false;
  bool unsupported = false;
  bool drops_commit = false;
  std::function<void(FakeStore&)> before_write;

  void Seed(const std::vector<Row>& seeded) {
    for (const Row& row : seeded) rows.push_back(Make(row));
  }

  void ConditionallyWriteLogin(ConditionalLoginWrite write,
                               base::OnceCallback<void(ConditionalLoginWriteResult)> completion) override {
    ++writes;
    if (!answers) return;
    Runner().PostTask(FROM_HERE, base::OnceClosure([this, write = std::move(write),
                                                    completion = std::move(completion)]() mutable {
      if (before_write) std::exchange(before_write, nullptr)(*this);
      std::move(completion).Run(Transact(std::move(write)));
    }));
  }

 private:
  ConditionalLoginWriteResult Transact(ConditionalLoginWrite write) {
    if (unsupported) return ConditionalLoginWriteResult::kUnsupported;
    if (fails) return ConditionalLoginWriteResult::kStorageError;
    const ConditionalLoginWriteResult result = password_manager::CheckConditionalLoginWrite(write, rows);
    if (result != ConditionalLoginWriteResult::kWritten) return result;
    if (drops_commit) return ConditionalLoginWriteResult::kStorageError;
    ++committed;
    if (write.kind == ConditionalLoginWriteKind::kInsert) {
      rows.push_back(std::move(write.added));
      return result;
    }
    for (auto row = rows.begin(); row != rows.end();) {
      if (!password_manager::HoldsConditionalLogin(*row, write)) {
        ++row;
      } else if (write.kind == ConditionalLoginWriteKind::kDelete) {
        row = rows.erase(row);
      } else {
        row->password_value = write.new_password;
        row->date_password_modified = base::Time::Now();
        row->password_issues.clear();
        ++row;
      }
    }
    return result;
  }
};

struct World {
  Profile profile;
  std::shared_ptr<FakeStore> profile_store = std::make_shared<FakeStore>();
  std::shared_ptr<FakeStore> account_store = std::make_shared<FakeStore>();
  World() {
    profile.profile_store = profile_store;
    profile.account_store = account_store;
  }
  ~World() {
    for (auto& [key, state] : profile.states) state->WillBeDestroyed();
    profile.states.clear();
    Runner().RunAll();
    base::OneShotTimer::running.clear();
  }
};

struct Ask {
  std::string op;
  std::string origin = "https://a.test";
  std::string username = "me";
  std::optional<std::string> password;
  std::optional<std::string> expected;
  double created = 0;
  bool malformed = false;
  bool run = true;
};

ardia::Outcome Write(World& world, const Ask& ask) {
  ardia::Outcome outcome;
  ardia::Call call(&world.profile, {{"op", ask.op}, {"origin", ask.origin}, {"username", ask.username}},
                   ask.password, &outcome, ask.expected, ask.created, ask.malformed);
  ac_passwords_replace(call);
  if (ask.run) Runner().RunAll();
  return outcome;
}

ardia::Outcome Insert(World& world, std::string origin, std::string username, std::string password) {
  return Write(world, {.op = "insert", .origin = std::move(origin), .username = std::move(username),
                       .password = std::move(password)});
}

ardia::Outcome Update(World& world, std::string password, std::string expected, double created = 0,
                      std::string origin = "https://a.test", std::string username = "me") {
  return Write(world, {.op = "update", .origin = std::move(origin), .username = std::move(username),
                       .password = std::move(password), .expected = std::move(expected), .created = created});
}

ardia::Outcome Delete(World& world, std::string expected, double created = 0, std::string origin = "https://a.test") {
  return Write(world, {.op = "delete", .origin = std::move(origin), .expected = std::move(expected), .created = created});
}

const StoredCredential* Find(const FakeStore& store, const std::string& realm, const std::u16string& username,
                             const std::u16string& element = u"") {
  const StoredCredential* found = nullptr;
  for (const StoredCredential& row : store.rows) {
    if (row.signon_realm == realm && row.username_value == username && row.username_element == element) {
      assert(!found);
      found = &row;
    }
  }
  return found;
}

std::u16string PasswordOf(const FakeStore& store, const std::string& realm, const std::u16string& username,
                          const std::u16string& element = u"") {
  const StoredCredential* row = Find(store, realm, username, element);
  assert(row);
  return row->password_value.value();
}

void Ok(const ardia::Outcome& outcome) {
  if (outcome.replies != 1 || !outcome.ok) {
    std::fprintf(stderr, "expected ok, got %d replies: %s\n", outcome.replies, outcome.error.c_str());
  }
  assert(outcome.replies == 1 && outcome.ok);
}

void Failed(const ardia::Outcome& outcome, const std::string& error) {
  if (outcome.replies != 1 || outcome.ok || outcome.error != error) {
    std::fprintf(stderr, "expected %s, got %d replies, ok=%d: %s\n", error.c_str(), outcome.replies, outcome.ok,
                 outcome.error.c_str());
  }
  assert(outcome.replies == 1 && !outcome.ok && outcome.error == error);
}

void UpdateChangesEveryFormOfTheLogin() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"old", false, false, u"", "https://a.test/login"},
                             {"https://a.test/", u"me", u"old", false, false, u"email", "https://a.test/signin"},
                             {"https://a.test/", u"you", u"other"},
                             {"https://b.test/", u"me", u"old"}});
  Ok(Update(world, "new", "old", kCreatedMs));
  assert(world.profile_store->rows.size() == 4 && world.profile_store->committed == 1);
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"new");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me", u"email") == u"new");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"you") == u"other");
  assert(PasswordOf(*world.profile_store, "https://b.test/", u"me") == u"old");
  const StoredCredential* changed = Find(*world.profile_store, "https://a.test/", u"me");
  assert(changed->password_issues.empty() && !changed->date_password_modified.is_null());
  assert(!Find(*world.profile_store, "https://b.test/", u"me")->password_issues.empty());
}

void InsertAddsAManualLoginToTheProfileStore() {
  World world;
  world.profile_store->Seed({{"https://b.test/", u"me", u"kept"}});
  Ok(Insert(world, "https://a.test", "me", "added"));
  assert(world.profile_store->rows.size() == 2 && world.account_store->writes == 0);
  const StoredCredential* added = Find(*world.profile_store, "https://a.test/", u"me");
  assert(added && added->password_value.value() == u"added");
  assert(added->url == GURL("https://a.test/"));
  assert(added->type == PasswordForm::Type::kManuallyAdded);
  assert(added->in_store == PasswordForm::Store::kProfileStore);
  assert(added->scheme == PasswordForm::Scheme::kHtml);
  assert(!added->date_created.is_null() && added->date_created == added->date_password_modified);
}

void InsertOverALoginAddedMeanwhileConflicts() {
  World world;
  world.profile_store->before_write = [](FakeStore& store) {
    store.Seed({{"https://a.test/", u"me", u"typed here", false, false, u"", "https://a.test/form"}});
  };
  Failed(Insert(world, "https://a.test", "me", "synced"), "conflict");
  assert(world.profile_store->rows.size() == 1 && world.profile_store->committed == 0);
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"typed here");
}

void InsertOverABlockedOrFederatedHolderConflicts() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"", u"", true}, {"https://a.test/", u"fed", u"", false, true}});
  Failed(Insert(world, "https://a.test", "", "pw"), "conflict");
  Failed(Insert(world, "https://a.test", "fed", "pw"), "conflict");
  Ok(Insert(world, "https://a.test", "me", "pw"));
  assert(world.profile_store->rows.size() == 3);
  assert(Find(*world.profile_store, "https://a.test/", u"")->blocked_by_user);
  assert(Find(*world.profile_store, "https://a.test/", u"fed")->federation_origin.IsValid());
}

void UsernamesCompareExactly() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"Me", u"upper"}, {"https://a.test/", u"me ", u"spaced"}});
  Ok(Insert(world, "https://a.test", "me", "lower"));
  assert(world.profile_store->rows.size() == 3);
  Ok(Update(world, "fresh", "upper", 0, "https://a.test", "Me"));
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"Me") == u"fresh");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"lower");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me ") == u"spaced");
}

void UpdateAfterALocalEditConflictsAndKeepsTheEdit() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"old"}});
  world.profile_store->before_write = [](FakeStore& store) {
    store.rows.front().password_value = PasswordString(std::u16string(u"edited here"));
  };
  Failed(Update(world, "synced", "old"), "conflict");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"edited here");
  assert(world.profile_store->committed == 0 && world.account_store->writes == 0);
}

void UpdateOfALoginDeletedMeanwhileConflictsAndAddsNothing() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"old"}});
  world.profile_store->before_write = [](FakeStore& store) { store.rows.clear(); };
  Failed(Update(world, "synced", "old"), "conflict");
  assert(world.profile_store->rows.empty() && world.account_store->rows.empty());
}

void UpdateOfAnAmbiguousLoginConflicts() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"one", false, false, u"", "https://a.test/a"},
                             {"https://a.test/", u"me", u"two", false, false, u"email", "https://a.test/b"}});
  Failed(Update(world, "synced", "one"), "conflict");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"one");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me", u"email") == u"two");
  assert(world.profile_store->committed == 0);
}

void UpdateOfALoginHeldByABlockedEntryConflicts() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"old"},
                             {"https://a.test/", u"me", u"old", true, false, u"user", "https://a.test/form"}});
  Failed(Update(world, "synced", "old"), "conflict");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"old");
}

void UpdateComparesTheCreationTime() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"old"}});
  Failed(Update(world, "synced", "old", kCreatedMs + 5), "conflict");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"old");
  Ok(Update(world, "synced", "old", kCreatedMs + 0.4));
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"synced");
  world.profile_store->before_write = [](FakeStore& store) {
    store.rows.clear();
    store.Seed({{"https://a.test/", u"me", u"synced", false, false, u"", "", kCreatedUs + 60000000}});
  };
  Failed(Update(world, "again", "synced", kCreatedMs), "conflict");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"synced");
}

void SamePasswordWritesNothing() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"same"}});
  Ok(Update(world, "same", "same"));
  assert(world.profile_store->committed == 0);
  assert(!Find(*world.profile_store, "https://a.test/", u"me")->password_issues.empty());
}

void AccountOnlyLoginChangesWhereItLives() {
  World world;
  world.account_store->Seed({{"https://a.test/", u"me", u"account"}});
  Ok(Update(world, "synced", "account"));
  assert(PasswordOf(*world.account_store, "https://a.test/", u"me") == u"synced");
  assert(world.account_store->rows.size() == 1 && world.account_store->committed == 1);
  assert(world.profile_store->rows.empty() && world.profile_store->committed == 0);
}

void SameLoginInBothStoresChangesInBoth() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"shared"}});
  world.account_store->Seed({{"https://a.test/", u"me", u"shared"},
                             {"https://a.test/", u"me", u"shared", false, false, u"email", "https://a.test/in"}});
  Ok(Update(world, "again", "shared"));
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"again");
  assert(PasswordOf(*world.account_store, "https://a.test/", u"me") == u"again");
  assert(PasswordOf(*world.account_store, "https://a.test/", u"me", u"email") == u"again");
}

void ProfileConflictLeavesTheAccountStoreUntouched() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"edited"}});
  world.account_store->Seed({{"https://a.test/", u"me", u"old"}});
  Failed(Update(world, "synced", "old"), "conflict");
  assert(world.account_store->writes == 0);
  assert(PasswordOf(*world.account_store, "https://a.test/", u"me") == u"old");
}

void DeleteRemovesTheLoginFromBothStores() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"old"}, {"https://a.test/", u"you", u"theirs"}});
  world.account_store->Seed({{"https://a.test/", u"me", u"old", false, false, u"email", "https://a.test/in"}});
  Ok(Delete(world, "old", kCreatedMs));
  assert(!Find(*world.profile_store, "https://a.test/", u"me"));
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"you") == u"theirs");
  assert(world.account_store->rows.empty());
}

void DeleteAfterALocalEditConflictsAndKeepsTheLogin() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"old"}});
  world.profile_store->before_write = [](FakeStore& store) {
    store.rows.front().password_value = PasswordString(std::u16string(u"edited here"));
  };
  Failed(Delete(world, "old"), "conflict");
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"edited here");
  Failed(Delete(world, "old"), "conflict");
  Failed(Delete(world, "edited here", kCreatedMs + 10), "conflict");
  assert(world.profile_store->rows.size() == 1);
}

void DeleteOfALoginAlreadyGoneLands() {
  World world;
  world.profile_store->Seed({{"https://b.test/", u"me", u"kept"}});
  Ok(Delete(world, "old"));
  assert(world.profile_store->rows.size() == 1 && world.profile_store->committed == 0);
}

void NonAsciiLoginsKeepTheirText() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"jöse", u"old"}});
  Ok(Update(world, "pässwörd 日本 🔑", "old", 0, "https://a.test", "jöse"));
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"jöse") == u"pässwörd 日本 🔑");
}

void MissingAccountStoreUsesTheProfileStore() {
  World world;
  world.profile.account_store = nullptr;
  world.profile_store->Seed({{"https://a.test/", u"me", u"old"}});
  Ok(Update(world, "new", "old"));
  assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"new");
  Ok(Insert(world, "https://b.test", "me", "added"));
  Ok(Delete(world, "added", 0, "https://b.test"));
  assert(!Find(*world.profile_store, "https://b.test/", u"me"));
}

void StorageFailuresAreNotConflicts() {
  {
    World world;
    world.profile_store->fails = true;
    Failed(Update(world, "new", "old"), "storage_error");
  }
  {
    World world;
    world.profile_store->Seed({{"https://a.test/", u"me", u"old"}});
    world.profile_store->drops_commit = true;
    Failed(Update(world, "new", "old"), "storage_error");
    assert(PasswordOf(*world.profile_store, "https://a.test/", u"me") == u"old");
  }
  {
    World world;
    world.account_store->unsupported = true;
    world.profile_store->Seed({{"https://a.test/", u"me", u"old"}});
    Failed(Delete(world, "old"), "storage_error");
  }
  {
    World world;
    world.profile_store->answers = false;
    ardia::Outcome outcome = Insert(world, "https://a.test", "me", "new");
    assert(outcome.replies == 0);
    assert(base::OneShotTimer::running.size() == 1);
    base::OneShotTimer::FireAll();
    Runner().RunAll();
    Failed(outcome, "storage_error");
  }
}

void ProfileTeardownAnswersOnce() {
  World world;
  world.profile_store->Seed({{"https://a.test/", u"me", u"old"}});
  ardia::Outcome outcome = Write(world, {.op = "update", .password = "new", .expected = "old", .run = false});
  assert(outcome.replies == 0);
  for (auto& [key, state] : world.profile.states) state->WillBeDestroyed();
  Failed(outcome, "closed");
  assert(base::OneShotTimer::running.empty());
  Runner().RunAll();
  assert(outcome.replies == 1);
  assert(world.profile_store->writes == 1 && world.account_store->writes == 0);
}

void BadRequestsAreRefused() {
  World world;
  Failed(Write(world, {.op = "", .password = "pw"}), "bad arguments");
  Failed(Write(world, {.op = "replace", .password = "pw", .expected = "old"}), "bad arguments");
  Failed(Write(world, {.op = "update", .password = "pw", .expected = "old", .malformed = true}), "bad arguments");
  Failed(Write(world, {.op = "update", .password = "pw", .expected = "old", .created = -1}), "bad arguments");
  Failed(Write(world, {.op = "update", .password = "pw", .expected = "old", .created = 1e16}), "bad arguments");
  Failed(Write(world, {.op = "insert"}), "origin and password required");
  Failed(Write(world, {.op = "insert", .password = ""}), "origin and password required");
  Failed(Write(world, {.op = "insert", .password = "pw", .expected = "old"}), "origin and password required");
  Failed(Write(world, {.op = "update", .password = "pw"}), "origin and password required");
  Failed(Write(world, {.op = "update", .password = "pw", .expected = ""}), "origin and password required");
  Failed(Write(world, {.op = "delete"}), "origin and password required");
  Failed(Write(world, {.op = "delete", .password = "pw", .expected = "old"}), "origin and password required");
  for (const char* origin : {"", "https://A.test", "https://a.test?x=1", "https://a.test/", "https://a.test/path",
                             "HTTPS://A.test"}) {
    Failed(Write(world, {.op = "insert", .origin = origin, .password = "pw"}), "origin and password required");
  }
  password_manager::features::kSkipUndecryptablePasswords.enabled = true;
  Failed(Insert(world, "https://a.test", "me", "pw"), "partial password reads");
  password_manager::features::kSkipUndecryptablePasswords.enabled = false;
  world.profile.profile_store = nullptr;
  Failed(Insert(world, "https://a.test", "me", "pw"), "no password store");
  assert(world.profile_store->writes == 0 && world.account_store->writes == 0);
}

}

int main() {
  assert(ac_passwords_replace_sensitive.max_bytes >= 2 * (4096 + 65536) + 2 * 2048 + 2 * 1024 + 256);
  UpdateChangesEveryFormOfTheLogin();
  InsertAddsAManualLoginToTheProfileStore();
  InsertOverALoginAddedMeanwhileConflicts();
  InsertOverABlockedOrFederatedHolderConflicts();
  UsernamesCompareExactly();
  UpdateAfterALocalEditConflictsAndKeepsTheEdit();
  UpdateOfALoginDeletedMeanwhileConflictsAndAddsNothing();
  UpdateOfAnAmbiguousLoginConflicts();
  UpdateOfALoginHeldByABlockedEntryConflicts();
  UpdateComparesTheCreationTime();
  SamePasswordWritesNothing();
  AccountOnlyLoginChangesWhereItLives();
  SameLoginInBothStoresChangesInBoth();
  ProfileConflictLeavesTheAccountStoreUntouched();
  DeleteRemovesTheLoginFromBothStores();
  DeleteAfterALocalEditConflictsAndKeepsTheLogin();
  DeleteOfALoginAlreadyGoneLands();
  NonAsciiLoginsKeepTheirText();
  MissingAccountStoreUsesTheProfileStore();
  StorageFailuresAreNotConflicts();
  ProfileTeardownAnswersOnce();
  BadRequestsAreRefused();
  std::puts("passwords replace scenarios passed");
}
