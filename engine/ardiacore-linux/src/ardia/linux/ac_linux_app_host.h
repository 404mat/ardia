#ifndef ARDIA_LINUX_AC_LINUX_APP_HOST_H_
#define ARDIA_LINUX_AC_LINUX_APP_HOST_H_

#include <optional>
#include <string>

#include "base/values.h"

namespace ardiacore {

bool LinuxAppHostActive();
void PrepareLinuxAppHost();
bool StartLinuxAppHost();
void StopLinuxAppHost();
std::optional<std::string> AskLinuxAppQuestion(const base::DictValue& question);

}

#endif
