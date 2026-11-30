#pragma once
#include "base/functional/bind.h"
#include "base/functional/callback.h"
#include "base/memory/weak_ptr.h"
#include "components/password_manager/core/browser/password_store/conditional_login_write.h"
#include "components/password_manager/core/browser/password_store/stored_credential.h"
namespace password_manager {
class PasswordStoreInterface {
 public:
  virtual ~PasswordStoreInterface() = default;
  virtual void ConditionallyWriteLogin(ConditionalLoginWrite write,
                                       base::OnceCallback<void(ConditionalLoginWriteResult)> completion);
};
}
