#include "../../../engine/ardiacore/src/ardia/core/ac_oauth_callback_policy.h"

#include <cstdio>
#include <string>

using namespace ardiacore::oauth_callback;

static int failures = 0;
static const char* current_case = "";
#define CHECK(cond)                                                                    \
  do {                                                                                 \
    if (!(cond)) {                                                                     \
      std::printf("FAIL %s: %s:%d: %s\n", current_case, __FILE__, __LINE__, #cond);   \
      failures++;                                                                      \
    }                                                                                  \
  } while (0)

static void Reserved() {
  current_case = "only the canonical loopback callback is reserved";
  CHECK(Reserved("http", "127.0.0.1", 53682, "/ardia-oauth"));
  CHECK(Reserved("https", "127.0.0.1", 53682, "/ardia-oauth"));
  CHECK(!Reserved("http", "127.0.0.1", 53682, "/ardia-oauth/"));
  CHECK(!Reserved("http", "127.0.0.1", 53682, "/"));
  CHECK(!Reserved("http", "127.0.0.1", 80, "/ardia-oauth"));
  CHECK(!Reserved("http", "localhost", 53682, "/ardia-oauth"));
  CHECK(!Reserved("http", "127.0.0.2", 53682, "/ardia-oauth"));
  CHECK(!Reserved("ws", "127.0.0.1", 53682, "/ardia-oauth"));
  CHECK(!Reserved("file", "", 53682, "/ardia-oauth"));
}

static void Fields() {
  current_case = "code, state and error pass only when shaped, and nothing else is kept";
  Callback callback;
  callback.Add("code", "4/0AcodeValue");
  callback.Add("state", "0123abcdef");
  callback.Add("error", "access_denied");
  callback.Add("scope", "https://www.googleapis.com/auth/drive");
  CHECK(callback.Get(Field::kCode) == std::string("4/0AcodeValue"));
  CHECK(callback.Get(Field::kState) == std::string("0123abcdef"));
  CHECK(callback.Get(Field::kError) == std::string("access_denied"));

  current_case = "a field that fails its shape is dropped";
  Callback bad;
  bad.Add("code", "has space");
  bad.Add("state", "<script>");
  bad.Add("error", std::string(kMaxErrorBytes + 1, 'e'));
  CHECK(!bad.Get(Field::kCode) && !bad.Get(Field::kState) && !bad.Get(Field::kError));
  Callback empty;
  empty.Add("code", "");
  empty.Add("state", std::string("a\0b", 3));
  CHECK(!empty.Get(Field::kCode) && !empty.Get(Field::kState));
  Callback limits;
  limits.Add("code", std::string(kMaxCodeBytes, 'c'));
  limits.Add("state", std::string(kMaxStateBytes + 1, 's'));
  CHECK(limits.Get(Field::kCode) && limits.Get(Field::kCode)->size() == kMaxCodeBytes);
  CHECK(!limits.Get(Field::kState));
  Callback high;
  high.Add("code", "caf\xc3\xa9");
  CHECK(!high.Get(Field::kCode));

  current_case = "a repeated field is ambiguous and dropped, however many times it repeats";
  Callback repeated;
  repeated.Add("state", "first");
  repeated.Add("state", "second");
  repeated.Add("state", "third");
  repeated.Add("code", "bad code");
  repeated.Add("code", "4/0Agood");
  CHECK(!repeated.Get(Field::kState));
  CHECK(!repeated.Get(Field::kCode));

  current_case = "a moved callback keeps its fields and leaves the source empty";
  Callback source;
  source.Add("code", "4/0Amoved");
  Callback moved(std::move(source));
  CHECK(moved.Get(Field::kCode) == std::string("4/0Amoved"));
  CHECK(!source.Get(Field::kCode));
  Callback assigned;
  assigned.Add("state", "old");
  assigned = std::move(moved);
  CHECK(assigned.Get(Field::kCode) == std::string("4/0Amoved") && !assigned.Get(Field::kState));

  current_case = "Wipe zeroes and clears";
  std::string text = "secret";
  Wipe(text);
  CHECK(text.empty());
}

int main() {
  Reserved();
  Fields();
  if (failures) return 1;
  std::printf("oauth callback policy: ok\n");
  return 0;
}
