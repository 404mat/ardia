#pragma once
#include <cstdio>
#include <cstdlib>
#include <memory>
#include <type_traits>
#include <utility>
namespace base {
template <typename Signature>
class OnceCallback;
template <typename R, typename... Args>
class OnceCallback<R(Args...)> {
 public:
  OnceCallback() = default;
  template <typename F, typename = std::enable_if_t<!std::is_same_v<std::decay_t<F>, OnceCallback> &&
                                                    std::is_invocable_r_v<R, std::decay_t<F>&, Args...>>>
  OnceCallback(F function) : call_(std::make_unique<Holder<std::decay_t<F>>>(std::move(function))) {}
  OnceCallback(OnceCallback&&) = default;
  OnceCallback& operator=(OnceCallback&&) = default;
  R Run(Args... args) && {
    if (!call_) {
      std::fputs("OnceCallback::Run on an empty or already run callback\n", stderr);
      std::abort();
    }
    auto call = std::move(call_);
    return call->Call(std::forward<Args>(args)...);
  }

 private:
  struct Callable {
    virtual ~Callable() = default;
    virtual R Call(Args... args) = 0;
  };
  template <typename F>
  struct Holder : Callable {
    explicit Holder(F function) : function(std::move(function)) {}
    R Call(Args... args) override { return function(std::forward<Args>(args)...); }
    F function;
  };
  std::unique_ptr<Callable> call_;
};
template <typename Signature>
class RepeatingCallback;
template <typename R, typename... Args>
class RepeatingCallback<R(Args...)> {
 public:
  RepeatingCallback() = default;
  template <typename F, typename = std::enable_if_t<!std::is_same_v<std::decay_t<F>, RepeatingCallback> &&
                                                    std::is_invocable_r_v<R, std::decay_t<F>&, Args...>>>
  RepeatingCallback(F function) : call_(std::make_shared<Holder<std::decay_t<F>>>(std::move(function))) {}
  R Run(Args... args) const { return call_->Call(std::forward<Args>(args)...); }

 private:
  struct Callable {
    virtual ~Callable() = default;
    virtual R Call(Args... args) = 0;
  };
  template <typename F>
  struct Holder : Callable {
    explicit Holder(F function) : function(std::move(function)) {}
    R Call(Args... args) override { return function(std::forward<Args>(args)...); }
    F function;
  };
  std::shared_ptr<Callable> call_;
};
}
