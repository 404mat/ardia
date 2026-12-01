#pragma once
#include <utility>
#include <variant>
namespace base {
template <typename E>
struct unexpected {
  E error;
};
template <typename T, typename E>
class expected {
 public:
  expected(T value) : data_(std::move(value)) {}
  expected(unexpected<E> error) : data_(std::move(error)) {}
  bool has_value() const { return data_.index() == 0; }
  T value() && { return std::move(std::get<0>(data_)); }

 private:
  std::variant<T, unexpected<E>> data_;
};
}
