#ifndef ARDIA_CORE_AC_OAUTH_CALLBACK_POLICY_H_
#define ARDIA_CORE_AC_OAUTH_CALLBACK_POLICY_H_

#include <stddef.h>

#include <array>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

namespace ardiacore::oauth_callback {

inline constexpr std::string_view kHost = "127.0.0.1";
inline constexpr int kPort = 53682;
inline constexpr std::string_view kPath = "/ardia-oauth";
inline constexpr size_t kMaxCodeBytes = 4096;
inline constexpr size_t kMaxStateBytes = 256;
inline constexpr size_t kMaxErrorBytes = 128;

enum class Field { kCode, kState, kError };

inline bool Reserved(std::string_view scheme, std::string_view host, int port, std::string_view path) {
  return (scheme == "http" || scheme == "https") && host == kHost && port == kPort && path == kPath;
}

inline void Wipe(std::string& text) {
  volatile char* bytes = text.data();
  for (size_t i = 0; i < text.size(); ++i) bytes[i] = 0;
  text.clear();
}

inline std::optional<Field> FieldNamed(std::string_view key) {
  if (key == "code") return Field::kCode;
  if (key == "state") return Field::kState;
  if (key == "error") return Field::kError;
  return std::nullopt;
}

inline bool Alphanumeric(unsigned char c) {
  return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z');
}

inline bool Allowed(Field field, std::string_view value) {
  const size_t limit = field == Field::kCode ? kMaxCodeBytes : field == Field::kState ? kMaxStateBytes : kMaxErrorBytes;
  if (value.empty() || value.size() > limit) return false;
  for (const char raw : value) {
    const auto c = static_cast<unsigned char>(raw);
    const bool fits = field == Field::kCode    ? c >= 0x21 && c <= 0x7e
                      : field == Field::kState ? Alphanumeric(c) || c == '.' || c == '_' || c == '~' || c == '-'
                                               : Alphanumeric(c) || c == '.' || c == '_' || c == '-';
    if (!fits) return false;
  }
  return true;
}

class Callback {
 public:
  Callback() = default;
  Callback(Callback&& other) noexcept : slots_(std::move(other.slots_)) { other.Clear(); }
  Callback& operator=(Callback&& other) noexcept {
    if (this != &other) {
      Clear();
      slots_ = std::move(other.slots_);
      other.Clear();
    }
    return *this;
  }
  Callback(const Callback&) = delete;
  Callback& operator=(const Callback&) = delete;
  ~Callback() { Clear(); }

  void Add(std::string_view key, std::string value) {
    const auto field = FieldNamed(key);
    if (!field) return Wipe(value);
    Slot& slot = slots_[static_cast<size_t>(*field)];
    if (slot.seen) {
      if (slot.value) Wipe(*slot.value);
      slot.value.reset();
      return Wipe(value);
    }
    slot.seen = true;
    if (Allowed(*field, value)) slot.value = std::move(value);
    else Wipe(value);
  }

  const std::optional<std::string>& Get(Field field) const { return slots_[static_cast<size_t>(field)].value; }

 private:
  struct Slot {
    bool seen = false;
    std::optional<std::string> value;
  };

  void Clear() {
    for (Slot& slot : slots_) {
      if (slot.value) Wipe(*slot.value);
      slot.value.reset();
      slot.seen = false;
    }
  }

  std::array<Slot, 3> slots_;
};

}

#endif
