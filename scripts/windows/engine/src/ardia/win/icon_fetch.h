#ifndef ARDIA_WIN_ICON_FETCH_H_
#define ARDIA_WIN_ICON_FETCH_H_

#include "ardia/win/api.h"

class Profile;

namespace ardia_win {

void FetchIcon(Profile* profile, const base::DictValue& args, ValueReply reply);

}

#endif
