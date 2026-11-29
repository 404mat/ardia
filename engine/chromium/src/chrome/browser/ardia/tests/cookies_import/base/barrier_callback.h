#pragma once
#include <cstddef>
#include <memory>
#include <utility>
#include <vector>
#include "base/functional/callback.h"
namespace base {
template <typename T, typename Done>
RepeatingCallback<void(T)> BarrierCallback(size_t count, Done done) {
  struct State {
    size_t count;
    std::vector<T> results;
    OnceCallback<void(const std::vector<T>&)> done;
  };
  auto state = std::make_shared<State>(State{count, {}, std::move(done)});
  if (count == 0) {
    std::move(state->done).Run(state->results);
  }
  return [state](T result) {
    state->results.push_back(std::move(result));
    if (state->results.size() == state->count) {
      std::move(state->done).Run(state->results);
    }
  };
}
}
